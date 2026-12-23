//! Shows text in the user's pager, where the terminal's own search and scrolling work.

use std::io;
use std::os::fd::BorrowedFd;
use std::process::ExitStatus;

use crate::ui::foreground::{self, OpenProgram};

/// The pager used when `PAGER` is not set: less, passing colour codes through.
pub(crate) const DEFAULT_PAGER: &str = "less -R";

/// What `LESS` is set to for the pager when the user has not set it: pass colour codes
/// through, since the text carries them.
const LESS_OPTIONS: &str = "R";

/// Runs `pager` through the shell with `text` on its standard input, and waits until the user
/// closes it. `terminal` is the terminal it shows on, and `open` lets another thread end it.
///
/// The caller gives the terminal back first and takes it again afterwards, and the terminal's
/// settings come back as they were. A pager closed before it read all the text is no failure,
/// and neither is one ended through `open`. Returns how the pager ended. Fails when the shell cannot
/// be started, or says it could not find or run the pager.
pub(crate) fn show(
    pager: &str,
    text: &str,
    terminal: BorrowedFd,
    open: &OpenProgram,
) -> io::Result<ExitStatus> {
    // The shell itself passes over the keys that send signals, so it waits for the whole
    // pager even when that is a pipeline whose first part dies of Ctrl-C.
    let mut command = foreground::shell_command(&format!("trap '' INT QUIT TSTP\n{pager}"));
    if std::env::var_os("LESS").is_none() {
        command.env("LESS", LESS_OPTIONS);
    }
    let status = foreground::run(command, Some(text), terminal, open)?;
    foreground::shell_failure(status).map_or(Ok(status), Err)
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd;
    use std::sync::Arc;
    use std::thread;

    use nix::pty::openpty;
    use nix::sys::termios::{LocalFlags, tcgetattr};

    use super::*;

    fn scratch_folder(name: &str) -> std::path::PathBuf {
        let folder =
            std::env::temp_dir().join(format!("halter-pager-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn show_on_a_terminal(pager: &str, text: &str) -> io::Result<ExitStatus> {
        let terminal = openpty(None, None).unwrap();
        show(pager, text, terminal.slave.as_fd(), &OpenProgram::default())
    }

    #[test]
    fn the_pager_gets_the_whole_text_on_its_input() {
        let folder = scratch_folder("text");
        let shown = folder.join("shown.txt");

        show_on_a_terminal(
            &format!("cat > '{}'", shown.display()),
            "line one\nline two\n",
        )
        .unwrap();

        let written = std::fs::read_to_string(&shown).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(written, "line one\nline two\n");
    }

    #[test]
    fn the_pager_starts_outside_the_workspace() {
        let folder = scratch_folder("folder");
        let started = folder.join("started.txt");

        show_on_a_terminal(
            &format!("cat > /dev/null; pwd > '{}'", started.display()),
            "text\n",
        )
        .unwrap();

        let written = std::fs::read_to_string(&started).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(written, "/\n");
    }

    #[test]
    fn less_is_asked_to_pass_colours_through() {
        let folder = scratch_folder("less");
        let options = folder.join("options.txt");

        show_on_a_terminal(
            &format!(
                "cat > /dev/null; printf '%s' \"$LESS\" > '{}'",
                options.display()
            ),
            "text\n",
        )
        .unwrap();

        let written = std::fs::read_to_string(&options).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        let expected = std::env::var("LESS").unwrap_or_else(|_| LESS_OPTIONS.to_owned());
        assert_eq!(written, expected);
    }

    #[test]
    fn the_terminal_settings_come_back_whatever_the_pager_left() {
        let terminal = openpty(None, None).unwrap();
        let before = tcgetattr(terminal.slave.as_fd()).unwrap();
        let slave_path = nix::unistd::ttyname(terminal.slave.as_fd()).unwrap();

        show(
            &format!(
                "cat > /dev/null; stty raw -echo < '{}'",
                slave_path.display()
            ),
            "text\n",
            terminal.slave.as_fd(),
            &OpenProgram::default(),
        )
        .unwrap();

        let after = tcgetattr(terminal.slave.as_fd()).unwrap();
        // macOS sets PENDIN itself when a terminal goes back to lines, to show typed input
        // again, so that one flag is the kernel's and not the settings put back.
        let ours = |flags: LocalFlags| flags - LocalFlags::PENDIN;
        assert_eq!(ours(after.local_flags), ours(before.local_flags));
        assert_eq!(after.input_flags, before.input_flags);
    }

    #[test]
    fn a_pager_the_shell_cannot_find_is_a_failure() {
        let shown = show_on_a_terminal("halter-no-such-pager-command 2>/dev/null", "text\n");

        assert!(shown.is_err());
    }

    #[test]
    fn a_pager_the_shell_cannot_run_is_a_failure() {
        let folder = scratch_folder("run");
        // A file that is there but may not be run.
        let pager = folder.join("pager");
        std::fs::write(&pager, "").unwrap();

        let shown = show_on_a_terminal(&format!("'{}' 2>/dev/null", pager.display()), "text\n");

        std::fs::remove_dir_all(&folder).unwrap();
        assert!(shown.is_err());
    }

    #[test]
    fn a_pager_that_quits_before_reading_is_no_failure() {
        let long = "x".repeat(1 << 20);

        assert!(show_on_a_terminal("true", &long).is_ok());
    }

    #[test]
    fn a_pager_that_opens_after_the_stop_ends_at_once() {
        let terminal = openpty(None, None).unwrap();
        let open = OpenProgram::default();
        open.stop();

        let pager = "exec tail -f /dev/null";
        let shown = show(pager, "text\n", terminal.slave.as_fd(), &open);

        assert!(shown.is_ok(), "{shown:?}");
    }

    #[test]
    fn an_open_pager_can_be_ended_from_another_thread() {
        let folder = scratch_folder("stop");
        let ready = folder.join("ready");
        let terminal = openpty(None, None).unwrap();
        let open = Arc::new(OpenProgram::default());
        let pager = format!(
            "cat > /dev/null; touch '{}'; exec tail -f /dev/null",
            ready.display()
        );
        let stopper = {
            let (open, ready) = (Arc::clone(&open), ready.clone());
            thread::spawn(move || {
                // The pager marks when it has read its text and waits for the user.
                while !ready.exists() {
                    thread::yield_now();
                }
                open.stop();
            })
        };

        let shown = show(&pager, "text\n", terminal.slave.as_fd(), &open);

        stopper.join().unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(shown.is_ok(), "{shown:?}");
    }
}
