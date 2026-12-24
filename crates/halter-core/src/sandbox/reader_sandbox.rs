//! The sandbox of the process that decodes a stranger's file: no files but the system's
//! libraries, no network, and no process beside it.

use std::ffi::OsString;
use std::fs;
use std::io::{self, PipeReader, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;

use command_fds::CommandFdExt;
use tokio::process::Command;

use crate::file_reader::READER_MODE;
use crate::sandbox::bubblewrap::{ENTRY_INSIDE, isolation, shown_folder};
use crate::sandbox::process_filter::process_filter;
use crate::sandbox::seatbelt::SANDBOX_EXEC;

/// Where Linux systems keep their libraries. Only an administrator changes them, and nothing in
/// them is private. The halter binary cannot start without the few it is linked to.
pub(super) const LIBRARY_FOLDERS: [&str; 5] =
    ["/usr/lib", "/usr/lib64", "/lib", "/lib64", "/nix/store"];

/// The profile on macOS. The binary may start and load the system's libraries. It may start no
/// process, since nothing allows a fork. Denying everything leaves process information open, so
/// it is denied by name, and so are the system values that would show the same, or the
/// machine's connections.
const SEATBELT_PROFILE: &str = r#"(version 1)
(deny default)
(deny process-info*)
(allow process-exec (literal (param "ENTRY")))
(allow file-read*
  (literal (param "ENTRY"))
  (literal "/")
  (subpath "/usr/lib")
  (subpath "/System/Library")
  (subpath "/System/Volumes/Preboot/Cryptexes")
  (literal "/dev/null")
  (literal "/dev/urandom"))
(allow sysctl-read)
(deny sysctl-read (sysctl-name-prefix "kern.proc") (sysctl-name-prefix "net."))
"#;

/// The command that starts the reader mode of the halter binary at `entry` in a bubblewrap
/// sandbox. The file system inside holds the binary and the system's libraries, to read only.
/// Fails when the pipe with the filter for processes cannot be made.
pub(crate) fn in_bubblewrap(program: &Path, entry: &Path) -> io::Result<Command> {
    let filter = filter_pipe()?;
    let mut arguments = isolation(nix::unistd::geteuid().is_root());
    let folders = LIBRARY_FOLDERS.iter().map(Path::new);
    arguments.extend(
        folders
            .filter(|folder| fs::symlink_metadata(folder).is_ok())
            .flat_map(shown_folder),
    );
    arguments.extend(["--ro-bind".into(), entry.into(), ENTRY_INSIDE.into()]);
    arguments.extend(["--remount-ro", "/", "--chdir", "/"].map(OsString::from));
    if let Some(filter) = &filter {
        arguments.extend(["--seccomp".into(), filter.as_raw_fd().to_string().into()]);
    }
    arguments.extend(["--", ENTRY_INSIDE, READER_MODE].map(OsString::from));
    let mut command = Command::new(program);
    command
        .args(arguments)
        .preserved_fds(filter.map(OwnedFd::from).into_iter().collect());
    Ok(command)
}

/// A pipe that holds the filter for bubblewrap to read, or none where Halter has no filter for
/// the processor.
fn filter_pipe() -> io::Result<Option<PipeReader>> {
    let Some(filter) = process_filter() else {
        return Ok(None);
    };
    let (reader, mut writer) = io::pipe()?;
    // Far less than a pipe holds, so this never waits for a reader.
    writer.write_all(&filter)?;
    Ok(Some(reader))
}

/// The command that starts the reader mode of the halter binary at `entry` under a Seatbelt
/// profile.
pub(crate) fn under_seatbelt(entry: &Path) -> Command {
    let mut parameter = OsString::from("-DENTRY=");
    parameter.push(entry);
    let mut command = Command::new(SANDBOX_EXEC);
    command
        .args(["-p", SEATBELT_PROFILE])
        .arg(parameter)
        .arg(entry)
        .arg(READER_MODE)
        .current_dir("/");
    command
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_reader_learns_nothing_of_the_process_that_started_it() {
        // System call 202 is sysctl. 38 and 49 are its two numbers for what a process started
        // with, and 14 and 1 stand for its name, parent and user. Each names this test's program.
        let script = format!(
            r#"for my $about ([38], [49], [14, 1]) {{
                my $said = "\0" x 1048576;
                my $size = pack("Q", 1048576);
                my @asked = (1, @$about, {});
                my $failed = syscall(202, pack("i*", @asked), scalar(@asked), $said, $size, 0, 0);
                print !$failed && index($said, "halter_core") >= 0 ? "shown " : "hidden ";
            }}"#,
            std::process::id()
        );
        // The perl that `/usr/bin/perl` would start, since a reader may start nothing else.
        let perl = fs::read_dir("/usr/bin")
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                name.starts_with("perl5.") && name.ends_with(|last: char| last.is_ascii_digit())
            })
            .expect("macOS has a perl");
        let mut parameter = OsString::from("-DENTRY=");
        parameter.push(&perl);
        let looks = |command: &mut std::process::Command| {
            let looked = command.args(["-e", &script]).output().unwrap();
            assert!(looked.status.success(), "{looked:?}");
            String::from_utf8(looked.stdout).unwrap()
        };
        let plain = looks(&mut std::process::Command::new(&perl));
        assert_eq!(plain, "shown shown shown ");
        let mut sandboxed = std::process::Command::new(SANDBOX_EXEC);
        sandboxed
            .args(["-p", SEATBELT_PROFILE])
            .arg(parameter)
            .arg(&perl);
        assert_eq!(looks(&mut sandboxed), "hidden hidden hidden ");
    }
}
