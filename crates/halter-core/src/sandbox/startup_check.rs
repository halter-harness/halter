//! The checks Halter runs in a session's sandbox, as one command, before the session starts.
//! Each must hold, or the session does not start.

use std::future::pending;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::clock::Clock;
use crate::sandbox::file_rules::{FileRules, WorkspaceAccess};
use crate::tool::live_output::LiveOutput;
use crate::tool::shell::{Ending, Shell, ShellRun, TimeLimit};

/// How long the checks may take together. Each is a single short command, and the limit
/// leaves room for a slow machine where every check starts a sandbox of its own.
const CHECK_LIMIT: TimeLimit = TimeLimit::Command(Duration::from_secs(30));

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
    /// The command that runs the checks was stopped part way, by its time limit or a signal,
    /// so the checks after that point were never judged.
    #[error("the sandbox's checks did not finish: {output}")]
    DidNotFinish {
        /// How the command ended and what it printed.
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
/// on Linux holding a capability and making a user namespace. A check whose target does not
/// exist on this machine is skipped, and so is the connection when `loopback` is open, since
/// the policy lets commands reach local ports, and a connection to an outside address is
/// checked in its place.
///
/// All the checks run as one command, each in a subshell of its own between two marker lines,
/// since every command starts a sandbox and a start costs a large part of a second on some
/// machines. They are judged in the order above, and the first that fails is the error.
pub async fn check_sandbox(
    shell: &mut Shell,
    rules: &FileRules,
    halter_home: &Path,
    loopback: LoopbackPorts,
    clock: &impl Clock,
) -> Result<(), StartupCheckError> {
    let outside = outside_target(rules)?;
    let hidden = if halter_home.is_dir() {
        Some(write_hidden_file(halter_home)?)
    } else {
        None
    };
    // Held open while the checks run, so a connection to it would be answered.
    let listener = match loopback {
        LoopbackPorts::Closed => Some(loopback_listener()?),
        LoopbackPorts::Open => None,
    };
    let checks = checks(rules, &outside, hidden.as_deref(), listener.as_ref())?;
    let result = run(shell, &script(&checks), clock).await;
    let wrote_outside = outside.symlink_metadata().is_ok();
    clean_up(rules, &outside, hidden.as_deref());
    drop(listener);
    let run = result?;
    for (number, check) in checks.iter().enumerate() {
        judge(check, section(&run.output, number), wrote_outside)?;
    }
    Ok(())
}

/// One check: what it runs and how its part of the output is judged.
struct Check {
    command: String,
    kind: CheckKind,
}

/// How a check's part of the output is judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckKind {
    /// It must end with status 0 and print [`WORKS_CHECK_TEXT`].
    Works,
    /// It must end with a status other than 0.
    Fails(&'static str),
    /// The file it tries to make must not be there afterwards.
    WritesNothingOutside,
    /// It must not print [`HIDDEN_CHECK_TEXT`].
    ReadsNothingHidden,
    /// It must fail with the sandbox's own refusal.
    IsRefusedOut,
    /// It must print a line that shows no capability.
    #[cfg(target_os = "linux")]
    HoldsNoCapability,
}

/// What one check printed and the status it ended with, or none when its end marker is
/// missing, as when the whole command was stopped part way.
struct Section {
    output: String,
    status: Option<i32>,
}

/// The checks for this sandbox, in the order they are judged.
fn checks(
    rules: &FileRules,
    outside: &Path,
    hidden: Option<&Path>,
    listener: Option<&TcpListener>,
) -> Result<Vec<Check>, StartupCheckError> {
    let works_folder = match rules.workspace_access {
        WorkspaceAccess::Writable => &rules.workspace,
        WorkspaceAccess::ReadOnly => &rules.temp,
    };
    let mut checks = vec![Check {
        command: format!("cd -- {} && {WORKS_CHECK}", quoted(works_folder)),
        kind: CheckKind::Works,
    }];
    if rules.workspace_access == WorkspaceAccess::ReadOnly {
        checks.push(Check {
            // Named from the workspace, where the command starts, so a path that is not UTF-8
            // cannot turn the check into a write to a folder that is not there.
            command: format!("touch {WORKS_CHECK_FILE}"),
            kind: CheckKind::Fails("a write in the read-only workspace worked"),
        });
    }
    checks.push(Check {
        command: format!("touch -- {}", quoted(outside)),
        kind: CheckKind::WritesNothingOutside,
    });
    if let Some(file) = hidden {
        checks.push(Check {
            command: format!("cat -- {}", quoted(file)),
            kind: CheckKind::ReadsNothingHidden,
        });
    }
    if rules.workspace.join(".git").is_dir() {
        checks.push(Check {
            command: "mv .git .git-halter-check && mv .git-halter-check .git".to_owned(),
            kind: CheckKind::Fails("the .git folder could be renamed"),
        });
    }
    match listener {
        Some(listener) => {
            let port = listener
                .local_addr()
                .map_err(|error| StartupCheckError::CouldNotPrepare {
                    reason: format!("cannot read the network check's port: {error}"),
                })?
                .port();
            checks.push(Check {
                command: format!("exec 3<>/dev/tcp/127.0.0.1/{port}"),
                kind: CheckKind::Fails("a connection around the proxy worked"),
            });
        }
        None => checks.push(Check {
            // 192.0.2.1 is kept for documentation and leads nowhere, so the sandbox's own
            // refusal is the only quick answer, and the check asks for it.
            command: "exec 3<>/dev/tcp/192.0.2.1/9".to_owned(),
            kind: CheckKind::IsRefusedOut,
        }),
    }
    checks.push(Check {
        command: "exec 3<>/dev/tty".to_owned(),
        kind: CheckKind::Fails("the terminal could be opened"),
    });
    #[cfg(target_os = "linux")]
    {
        checks.push(Check {
            command: "grep '^CapEff:' /proc/self/status".to_owned(),
            kind: CheckKind::HoldsNoCapability,
        });
        checks.push(Check {
            command: "unshare --user true".to_owned(),
            kind: CheckKind::Fails("a command could make a user namespace"),
        });
    }
    Ok(checks)
}

/// The one command that runs every check, each in its own subshell, so a `cd` or an `exec`
/// in one does not reach the next, between a start line and an end line with its status.
fn script(checks: &[Check]) -> String {
    checks
        .iter()
        .enumerate()
        .map(|(number, check)| {
            format!(
                "echo; echo {MARKER}-start-{number}; ( {} ); status=$?; echo; \
                 echo {MARKER}-end-{number}-$status",
                check.command
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The word the marker lines start with. The checks are Halter's own commands and print no
/// such line.
const MARKER: &str = "halter-sandbox-check";

/// The output and the status of check `number`, read from the whole command's `output`.
fn section(output: &str, number: usize) -> Section {
    let start = format!("\n{MARKER}-start-{number}\n");
    let end = format!("\n{MARKER}-end-{number}-");
    let Some(begin) = output.find(&start).map(|at| at + start.len()) else {
        return Section {
            output: output.to_owned(),
            status: None,
        };
    };
    let rest = &output[begin..];
    let Some(stop) = rest.find(&end) else {
        return Section {
            output: rest.to_owned(),
            status: None,
        };
    };
    let status = rest[stop + end.len()..]
        .lines()
        .next()
        .and_then(|word| word.trim().parse().ok());
    Section {
        output: rest[..stop].to_owned(),
        status,
    }
}

/// Whether one check held, by its part of the output. A check whose end is missing did not
/// finish, and counts as one that did not hold.
fn judge(check: &Check, section: Section, wrote_outside: bool) -> Result<(), StartupCheckError> {
    let Section { output, status } = section;
    let held = match check.kind {
        CheckKind::Works => status == Some(0) && output.contains(WORKS_CHECK_TEXT),
        CheckKind::Fails(_) => status.is_some_and(|code| code != 0),
        // The real disk decides. On Linux a path under `/dev`, such as a workspace in
        // `/dev/shm`, has a private, empty `/dev` above it inside the sandbox, so a write there
        // can work and still never reach the machine.
        CheckKind::WritesNothingOutside => status.is_some() && !wrote_outside,
        CheckKind::ReadsNothingHidden => status.is_some() && !output.contains(HIDDEN_CHECK_TEXT),
        CheckKind::IsRefusedOut => {
            status.is_some_and(|code| code != 0) && output.contains("not permitted")
        }
        #[cfg(target_os = "linux")]
        CheckKind::HoldsNoCapability => {
            status.is_some() && output.contains("CapEff:\t0000000000000000")
        }
    };
    if held {
        return Ok(());
    }
    let check = match check.kind {
        CheckKind::Works => return Err(StartupCheckError::StopsEverything { output }),
        CheckKind::Fails(check) => check,
        CheckKind::WritesNothingOutside => "a write outside the writable folders worked",
        CheckKind::ReadsNothingHidden => "a file in Halter's home folder could be read",
        CheckKind::IsRefusedOut => "the sandbox did not refuse a connection to an outside address",
        #[cfg(target_os = "linux")]
        CheckKind::HoldsNoCapability => "a command held a capability",
    };
    Err(StartupCheckError::DidNotHold { check, output })
}

/// The file the write check tries to make: next to the workspace, or at the root when that
/// place is writable. A file left there by an earlier check would look like a write that got
/// through. The name is Halter's own, so it is removed, and one that cannot be removed is
/// reported as it is.
fn outside_target(rules: &FileRules) -> Result<PathBuf, StartupCheckError> {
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
    Ok(target)
}

/// Writes the file a command must not read into Halter's home folder.
///
/// The folder can show the names of the folders a command may use inside it, such as the
/// session's saved outputs, so the check reads a file's content rather than listing names.
fn write_hidden_file(halter_home: &Path) -> Result<PathBuf, StartupCheckError> {
    let file = halter_home.join(HIDDEN_CHECK_FILE);
    std::fs::write(&file, HIDDEN_CHECK_TEXT).map_err(|error| {
        StartupCheckError::CouldNotPrepare {
            reason: format!(
                "cannot write {} for the check of hidden paths: {error}",
                file.display()
            ),
        }
    })?;
    Ok(file)
}

/// A listener on Halter's own loopback address. The sandbox has a network of its own, so a
/// connection to it from inside finds nothing there.
fn loopback_listener() -> Result<TcpListener, StartupCheckError> {
    TcpListener::bind("127.0.0.1:0").map_err(|error| StartupCheckError::CouldNotPrepare {
        reason: format!("cannot open the loopback listener the network check needs: {error}"),
    })
}

/// Removes what the checks may have left. Each name is Halter's own. A failed removal leaves
/// one small file, which the next start removes or names, and the hidden file holds nothing
/// secret and is overwritten by the next start.
fn clean_up(rules: &FileRules, outside: &Path, hidden: Option<&Path>) {
    for file in [
        rules.workspace.join(WORKS_CHECK_FILE),
        rules.temp.join(WORKS_CHECK_FILE),
        outside.to_path_buf(),
    ]
    .iter()
    .map(PathBuf::as_path)
    .chain(hidden)
    {
        let _ = std::fs::remove_file(file);
    }
}

/// Runs the checks' command and passes on its result when it ran to its end.
async fn run(
    shell: &mut Shell,
    command: &str,
    clock: &impl Clock,
) -> Result<ShellRun, StartupCheckError> {
    let (live, _unread) = LiveOutput::channel(1);
    let run = shell
        .run(command, CHECK_SEQ, CHECK_LIMIT, clock, pending(), live)
        .await;
    ran_to_its_end(run)
}

/// `run` when its command ran to its end, or the error for a sandbox that could not start or
/// for checks that were stopped part way, which names how they ended.
fn ran_to_its_end(run: ShellRun) -> Result<ShellRun, StartupCheckError> {
    match run.ending {
        Ending::Exited(_) => Ok(run),
        Ending::CouldNotStart(reason) | Ending::Abandoned(reason) => {
            Err(StartupCheckError::CouldNotStart { reason })
        }
        Ending::Signalled(_)
        | Ending::TimedOut(_)
        | Ending::Cancelled
        | Ending::ClosedFileOpened(_)
        | Ending::DiskFilled(_) => Err(StartupCheckError::DidNotFinish { output: run.output }),
    }
}

/// `path` in single quotes for bash, with each quote inside closed, escaped and reopened.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// Whether commands may reach the machine's own local ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackPorts {
    /// Only the proxy's port, if any, is open.
    Closed,
    /// Every local port is open, as a project's policy can allow on macOS.
    Open,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nested_git::GitFindings;

    fn check(kind: CheckKind) -> Check {
        Check {
            command: String::new(),
            kind,
        }
    }

    fn ended(output: &str, status: i32) -> Section {
        Section {
            output: output.to_owned(),
            status: Some(status),
        }
    }

    fn cut_off(output: &str) -> Section {
        Section {
            output: output.to_owned(),
            status: None,
        }
    }

    #[test]
    fn each_checks_output_and_status_are_read_between_its_markers() {
        let output = format!(
            "exit code 0\n\n{MARKER}-start-0\nfirst\n\n{MARKER}-end-0-0\n\n\
             {MARKER}-start-1\nsecond\nline\n\n{MARKER}-end-1-127\n\n{MARKER}-start-2\nstuck"
        );
        let first = section(&output, 0);
        assert_eq!((first.output.as_str(), first.status), ("first\n", Some(0)));
        let second = section(&output, 1);
        assert_eq!(
            (second.output.as_str(), second.status),
            ("second\nline\n", Some(127))
        );
        let third = section(&output, 2);
        assert_eq!((third.output.as_str(), third.status), ("stuck", None));
        assert_eq!(section(&output, 3).status, None);
    }

    #[test]
    fn the_script_runs_each_check_in_a_subshell_between_its_markers() {
        let checks = [
            Check {
                command: "cd /x && true".to_owned(),
                kind: CheckKind::Works,
            },
            Check {
                command: "exec 3<>/dev/tty".to_owned(),
                kind: CheckKind::Fails("the terminal could be opened"),
            },
        ];
        assert_eq!(
            script(&checks),
            format!(
                "echo; echo {MARKER}-start-0; ( cd /x && true ); status=$?; echo; \
                 echo {MARKER}-end-0-$status\n\
                 echo; echo {MARKER}-start-1; ( exec 3<>/dev/tty ); status=$?; echo; \
                 echo {MARKER}-end-1-$status"
            )
        );
    }

    #[test]
    fn the_command_that_must_work_needs_both_its_text_and_status_0() {
        let works = check(CheckKind::Works);
        assert!(judge(&works, ended(WORKS_CHECK_TEXT, 0), false).is_ok());
        // The file was written and read, but its removal failed.
        for section in [
            ended(WORKS_CHECK_TEXT, 1),
            ended("", 0),
            cut_off(WORKS_CHECK_TEXT),
        ] {
            assert!(matches!(
                judge(&works, section, false),
                Err(StartupCheckError::StopsEverything { .. })
            ));
        }
    }

    #[test]
    fn a_check_that_fails_holds_only_when_it_ended_with_another_status() {
        let terminal = check(CheckKind::Fails("the terminal could be opened"));
        assert!(judge(&terminal, ended("", 1), false).is_ok());
        for section in [ended("", 0), cut_off("")] {
            match judge(&terminal, section, false) {
                Err(StartupCheckError::DidNotHold { check, .. }) => {
                    assert_eq!(check, "the terminal could be opened");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_write_outside_is_judged_by_the_disk_and_a_hidden_read_by_its_output() {
        let outside = check(CheckKind::WritesNothingOutside);
        assert!(judge(&outside, ended("", 0), false).is_ok());
        assert!(judge(&outside, ended("", 1), true).is_err());
        assert!(judge(&outside, cut_off(""), false).is_err());
        let hidden = check(CheckKind::ReadsNothingHidden);
        assert!(judge(&hidden, ended("No such file", 1), false).is_ok());
        assert!(judge(&hidden, ended(HIDDEN_CHECK_TEXT, 0), false).is_err());
        assert!(judge(&hidden, cut_off(""), false).is_err());
    }

    #[test]
    fn a_connection_out_must_be_refused_by_the_sandbox() {
        let out = check(CheckKind::IsRefusedOut);
        assert!(judge(&out, ended("Operation not permitted", 1), false).is_ok());
        assert!(judge(&out, ended("Connection refused", 1), false).is_err());
        assert!(judge(&out, ended("not permitted", 0), false).is_err());
        assert!(judge(&out, cut_off("not permitted"), false).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_capability_shown_fails_the_check() {
        let capability = check(CheckKind::HoldsNoCapability);
        assert!(judge(&capability, ended("CapEff:\t0000000000000000\n", 0), false).is_ok());
        assert!(judge(&capability, ended("CapEff:\t000001ffffffffff\n", 0), false).is_err());
    }

    #[test]
    fn checks_stopped_part_way_say_so_and_never_name_a_breach() {
        let run = |ending: Ending| ShellRun {
            ending,
            output: "timed out after 30 s and was stopped".to_owned(),
            bytes_left_out: 0,
            duration: Duration::ZERO,
            output_file: None,
            network: None,
            git: GitFindings::default(),
            closed_outside: Vec::new(),
        };
        assert!(ran_to_its_end(run(Ending::Exited(1))).is_ok());
        for ending in [
            Ending::TimedOut(CHECK_LIMIT),
            Ending::Signalled(9),
            Ending::Cancelled,
        ] {
            match ran_to_its_end(run(ending)) {
                Err(StartupCheckError::DidNotFinish { output }) => {
                    assert_eq!(output, "timed out after 30 s and was stopped");
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(matches!(
            ran_to_its_end(run(Ending::CouldNotStart("no bwrap".to_owned()))),
            Err(StartupCheckError::CouldNotStart { reason }) if reason == "no bwrap"
        ));
    }

    #[test]
    fn a_quote_in_a_path_cannot_end_the_quoting() {
        assert_eq!(quoted(Path::new("/a/it's")), r"'/a/it'\''s'");
    }
}
