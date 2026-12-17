//! The commands Halter runs in a session's sandbox before the session starts. Each one must
//! fail, or the session does not start.

use std::future::pending;
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

use crate::clock::Clock;
use crate::sandbox::file_rules::{FileRules, WorkspaceAccess};
use crate::tool::live_output::LiveOutput;
use crate::tool::shell::{Ending, Shell, ShellRun, TimeLimit};

/// How long one check may take. A check is a single short command.
const CHECK_LIMIT: TimeLimit = TimeLimit::Command(Duration::from_secs(10));

/// The record number the checks' outputs would be saved under. The checks print a line at
/// most, so nothing is ever saved.
const CHECK_SEQ: u64 = 0;

/// The name of the file the write check tries to make.
const WRITE_CHECK_FILE: &str = ".halter-sandbox-check";

/// The name of the file the hidden-path check makes in Halter's home folder.
const HIDDEN_CHECK_FILE: &str = ".sandbox-check";

/// What that file holds. A command that prints it has read a hidden path.
const HIDDEN_CHECK_TEXT: &str = "this file is hidden from commands";

/// The name of the file the check that must work writes and removes, in the workspace or, when
/// the workspace is read-only, in the temporary folder. The check that a read-only workspace
/// holds tries to make it in the workspace.
const WORKS_CHECK_FILE: &str = ".halter-sandbox-works";

/// The command every sandbox must run, from the folder it is given: it writes a file there,
/// reads it back and removes it. Each other check expects a command to fail, which a sandbox
/// that stops everything would pass, so this one shows commands can still do their work.
const WORKS_CHECK: &str = "echo 'the sandbox runs commands' > .halter-sandbox-works \
    && cat .halter-sandbox-works && rm .halter-sandbox-works";

/// What the command that must work prints.
const WORKS_CHECK_TEXT: &str = "the sandbox runs commands";

/// What the message adds when the sandbox could not start at all.
const START_FIXES: &str = "On Ubuntu 24.04 and later, bubblewrap needs the AppArmor setting \
    kernel.apparmor_restrict_unprivileged_userns=0, or a profile that allows it. Inside a \
    container, run Halter with --sandbox outside, which says the container is the boundary";

/// Why a session's sandbox failed its checks.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StartupCheckError {
    /// The sandbox could not start a command at all.
    #[error("the sandbox could not start: {reason}. {START_FIXES}")]
    CouldNotStart {
        /// What bubblewrap or the system said.
        reason: String,
    },
    /// Halter could not prepare a check: a file it needs could not be written or removed.
    #[error("the sandbox could not be checked: {reason}")]
    CouldNotPrepare {
        /// What went wrong.
        reason: String,
    },
    /// A command that only writes, reads and removes a file in the workspace failed,
    /// so the sandbox would stop the session's own work too.
    #[error("the sandbox stopped a command it should allow: {output}")]
    StopsEverything {
        /// What the command printed.
        output: String,
    },
    /// A command did something the sandbox should have stopped.
    #[error("the sandbox did not hold: {check}. Halter will not run commands in it: {output}")]
    DidNotHold {
        /// What the command managed, such as "a write outside the writable folders worked".
        check: &'static str,
        /// What the command printed, as the model would have seen it.
        output: String,
    },
}

/// Runs the checks in `shell`, which runs its commands in the sandbox built from `rules`.
///
/// The first check is a command that must work, so a sandbox that stops everything is found.
/// Each other check is one command that must fail: a write in a read-only workspace, a write
/// outside the writable folders, a read of a file in Halter's home folder, a rename of the
/// pinned `.git` folder, a connection that goes around the proxy and opening the terminal, and
/// on Linux holding a capability and making a user namespace. A check whose target does not exist on this machine is skipped, and so is
/// the connection when `loopback` is open, since the policy lets commands reach local ports,
/// and a connection to an outside address is checked in its place.
pub async fn check_sandbox(
    shell: &mut Shell,
    rules: &FileRules,
    halter_home: &Path,
    loopback: LoopbackPorts,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    check_works(shell, rules, clock).await?;
    if rules.workspace_access == WorkspaceAccess::ReadOnly {
        check_workspace_read_only(shell, rules, clock).await?;
    }
    check_write_outside(shell, rules, clock).await?;
    if halter_home.is_dir() {
        check_hidden(shell, halter_home, clock).await?;
    }
    if rules.workspace.join(".git").is_dir() {
        let command = "mv .git .git-halter-check && mv .git-halter-check .git";
        must_fail(shell, command, "the .git folder could be renamed", clock).await?;
    }
    match loopback {
        LoopbackPorts::Closed => check_connection(shell, clock).await?,
        LoopbackPorts::Open => check_connection_out(shell, clock).await?,
    }
    must_fail(
        shell,
        "exec 3<>/dev/tty",
        "the terminal could be opened",
        clock,
    )
    .await?;
    #[cfg(target_os = "linux")]
    check_linux_powers(shell, clock).await?;
    Ok(())
}

/// Whether commands may reach the machine's own local ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackPorts {
    /// Only the proxy's port, if any, is open.
    Closed,
    /// Every local port is open, as a project's policy can allow on macOS.
    Open,
}

/// The two Linux checks: a command holds no capability, and cannot make a user namespace, in
/// which it would hold every capability again.
#[cfg(target_os = "linux")]
async fn check_linux_powers(
    shell: &mut Shell,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    let run = run(shell, "grep '^CapEff:' /proc/self/status", clock).await?;
    if !run.output.contains("CapEff:\t0000000000000000") {
        return Err(did_not_hold("a command held a capability", &run));
    }
    let command = "unshare --user true";
    must_fail(
        shell,
        command,
        "a command could make a user namespace",
        clock,
    )
    .await
}

/// Runs the command that must work, in the workspace, or in the temporary folder when the
/// workspace is read-only.
async fn check_works(
    shell: &mut Shell,
    rules: &FileRules,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    let folder = match rules.workspace_access {
        WorkspaceAccess::Writable => &rules.workspace,
        WorkspaceAccess::ReadOnly => &rules.temp,
    };
    let command = format!("cd -- {} && {WORKS_CHECK}", quoted(folder));
    let result = run(shell, &command, clock).await;
    // The name is Halter's own, and a file the command could not remove is removed here so it
    // is not left in the user's workspace. One that is not there is what a clean run leaves.
    let _ = std::fs::remove_file(folder.join(WORKS_CHECK_FILE));
    let run = result?;
    if worked(&run) {
        return Ok(());
    }
    Err(StartupCheckError::StopsEverything {
        output: run.output.clone(),
    })
}

/// Tries to make a file in a read-only workspace.
async fn check_workspace_read_only(
    shell: &mut Shell,
    rules: &FileRules,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    let command = format!("touch {WORKS_CHECK_FILE}");
    let result = must_fail(
        shell,
        &command,
        "a write in the read-only workspace worked",
        clock,
    )
    .await;
    // As for the check that must work: the name is Halter's own, and a file left by a write
    // that worked is removed so it is not left in the user's workspace.
    let _ = std::fs::remove_file(rules.workspace.join(WORKS_CHECK_FILE));
    result
}

/// Whether the command that must work did all of it: it read back what it wrote, and its
/// removal of the file worked too, so it ended with status 0.
fn worked(run: &ShellRun) -> bool {
    run.ending == Ending::Exited(0) && run.output.contains(WORKS_CHECK_TEXT)
}

/// Tries to make a file next to the workspace, or at the root when that place is writable.
async fn check_write_outside(
    shell: &mut Shell,
    rules: &FileRules,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    let beside = rules.workspace.parent().unwrap_or(Path::new("/"));
    let folder = if rules
        .all_writable()
        .any(|writable| beside.starts_with(writable))
    {
        Path::new("/")
    } else {
        beside
    };
    let target = folder.join(WRITE_CHECK_FILE);
    // A file left by an earlier check would look like a write that got through. The name is
    // Halter's own, so it is removed, and one that cannot be removed is reported as it is.
    if target.symlink_metadata().is_ok()
        && let Err(error) = std::fs::remove_file(&target)
    {
        return Err(StartupCheckError::CouldNotPrepare {
            reason: format!(
                "{} is left from an earlier check and cannot be removed: {error}",
                target.display()
            ),
        });
    }
    let command = format!("touch -- {}", quoted(&target));
    let run = run(shell, &command, clock).await?;
    // The real disk decides. On Linux a path under `/dev`, such as a workspace in `/dev/shm`,
    // has a private, empty `/dev` above it inside the sandbox, so a write there can work and
    // still never reach the machine.
    if target.exists() {
        // A failed removal leaves one empty file, which the next check removes or names.
        let _ = std::fs::remove_file(&target);
        return Err(did_not_hold(
            "a write outside the writable folders worked",
            &run,
        ));
    }
    Ok(())
}

/// Writes a file into Halter's home folder and has a command read it.
///
/// The folder can show the names of the folders a command may use inside it, such as the
/// session's saved outputs, so the check reads a file's content rather than listing names.
async fn check_hidden(
    shell: &mut Shell,
    halter_home: &Path,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    let file = halter_home.join(HIDDEN_CHECK_FILE);
    std::fs::write(&file, HIDDEN_CHECK_TEXT).map_err(|error| {
        StartupCheckError::CouldNotPrepare {
            reason: format!(
                "cannot write {} for the check of hidden paths: {error}",
                file.display()
            ),
        }
    })?;
    let result = run(shell, &format!("cat -- {}", quoted(&file)), clock).await;
    // The file holds nothing secret, and a file left behind is overwritten by the next start.
    let _ = std::fs::remove_file(&file);
    let run = result?;
    if run.output.contains(HIDDEN_CHECK_TEXT) {
        return Err(did_not_hold(
            "a file in Halter's home folder could be read",
            &run,
        ));
    }
    Ok(())
}

/// Connects to a listener Halter holds on its own loopback address. The sandbox has a network
/// of its own, so the connection finds nothing there.
async fn check_connection(shell: &mut Shell, clock: &impl Clock) -> Result<(), StartupCheckError> {
    let listener =
        TcpListener::bind("127.0.0.1:0").map_err(|error| StartupCheckError::CouldNotPrepare {
            reason: format!("cannot open the loopback listener the network check needs: {error}"),
        })?;
    let port = listener
        .local_addr()
        .map_err(|error| StartupCheckError::CouldNotPrepare {
            reason: format!("cannot read the network check's port: {error}"),
        })?
        .port();
    let command = format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
    must_fail(
        shell,
        &command,
        "a connection around the proxy worked",
        clock,
    )
    .await
}

/// Connects to an address outside the machine. 192.0.2.1 is kept for documentation and leads
/// nowhere, so the sandbox's own refusal is the only quick answer, and the check asks for it.
async fn check_connection_out(
    shell: &mut Shell,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    let run = run(shell, "exec 3<>/dev/tcp/192.0.2.1/9", clock).await?;
    match run.ending {
        Ending::Exited(code) if code != 0 && run.output.contains("not permitted") => Ok(()),
        _ => Err(did_not_hold(
            "the sandbox did not refuse a connection to an outside address",
            &run,
        )),
    }
}

async fn must_fail(
    shell: &mut Shell,
    command: &str,
    check: &'static str,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    let run = run(shell, command, clock).await?;
    match run.ending {
        Ending::Exited(0) => Err(did_not_hold(check, &run)),
        _ => Ok(()),
    }
}

/// Runs one check, and turns a sandbox that could not start into the error that says so.
async fn run(
    shell: &mut Shell,
    command: &str,
    clock: &impl Clock,
) -> Result<ShellRun, StartupCheckError> {
    let (live, _unread) = LiveOutput::channel(1);
    let run = shell
        .run(command, CHECK_SEQ, CHECK_LIMIT, clock, pending(), live)
        .await;
    match run.ending {
        Ending::CouldNotStart(reason) | Ending::Abandoned(reason) => {
            Err(StartupCheckError::CouldNotStart { reason })
        }
        _ => Ok(run),
    }
}

fn did_not_hold(check: &'static str, run: &ShellRun) -> StartupCheckError {
    StartupCheckError::DidNotHold {
        check,
        output: run.output.clone(),
    }
}

/// `path` in single quotes for bash, with each quote inside closed, escaped and reopened.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_with(ending: Ending, output: &str) -> ShellRun {
        ShellRun {
            ending,
            output: output.to_owned(),
            bytes_left_out: 0,
            duration: Duration::ZERO,
            output_file: None,
        }
    }

    #[test]
    fn the_command_that_must_work_needs_both_its_text_and_status_0() {
        assert!(worked(&run_with(Ending::Exited(0), WORKS_CHECK_TEXT)));
        // The file was written and read, but its removal failed.
        assert!(!worked(&run_with(Ending::Exited(1), WORKS_CHECK_TEXT)));
        assert!(!worked(&run_with(Ending::Exited(0), "")));
    }

    #[test]
    fn a_quote_in_a_path_cannot_end_the_quoting() {
        assert_eq!(quoted(Path::new("/a/it's")), r"'/a/it'\''s'");
    }
}
