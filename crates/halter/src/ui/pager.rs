//! Shows text in the user's pager, where the terminal's own search and scrolling work.
//!
//! The pager runs in a process group of its own, which becomes the terminal's foreground group
//! while it runs. So the keys that send signals, such as Ctrl-C, Ctrl-\ and Ctrl-Z, reach the
//! pager and not Halter, whose session goes on working behind it.

use std::io::{self, Write};
use std::os::fd::BorrowedFd;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};

use nix::sys::signal::{SigSet, SigmaskHow, Signal, killpg, pthread_sigmask};
use nix::sys::termios::{SetArg, tcgetattr, tcsetattr};
use nix::unistd::{Pid, getpgrp, tcsetpgrp};

/// The pager used when `PAGER` is not set: less, passing colour codes through.
pub(crate) const DEFAULT_PAGER: &str = "less -R";

/// What `LESS` is set to for the pager when the user has not set it: pass colour codes
/// through, since the text carries them.
const LESS_OPTIONS: &str = "R";

/// The pager that is open, if any, so another thread can end it.
#[derive(Debug, Default)]
pub(crate) struct OpenPager {
    // The pager's process group while it runs, and 0 when none does.
    group: AtomicI32,
}

impl OpenPager {
    /// Ends the pager, if one is open, so the thread that waits for it goes on. Safe to call
    /// from any thread at any time.
    pub(crate) fn stop(&self) {
        let group = self.group.load(Ordering::SeqCst);
        if group != 0 {
            // The group may have ended since it was read; then there is nothing left to stop.
            let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
        }
    }
}

/// Runs `pager` through the shell, as `PAGER` is meant to be read, with `text` on its standard
/// input, and waits until the user closes it. `terminal` is the terminal it shows on, and
/// `open` lets another thread end it.
///
/// The caller gives the terminal back first and takes it again afterwards. The terminal's
/// settings are put back as they were before the pager, whatever the pager left them as. A
/// pager closed before it read all the text is no failure, and neither is one ended through
/// `open`. Fails when the shell cannot be started, or says it could not find or run the pager.
pub(crate) fn show(
    pager: &str,
    text: &str,
    terminal: BorrowedFd,
    open: &OpenPager,
) -> io::Result<()> {
    let settings = tcgetattr(terminal).ok();
    let mut command = Command::new("sh");
    // The shell itself passes over the keys that send signals, so it waits for the whole
    // pager even when that is a pipeline whose first part dies of Ctrl-C.
    command
        .arg("-c")
        .arg(format!("trap '' INT QUIT TSTP\n{pager}"))
        .stdin(Stdio::piped())
        .process_group(0);
    if std::env::var_os("LESS").is_none() {
        command.env("LESS", LESS_OPTIONS);
    }
    let mut child = command.spawn()?;
    let group = Pid::from_raw(child.id().cast_signed());
    open.group.store(group.as_raw(), Ordering::SeqCst);
    // A terminal that is not this process's own cannot be handed over, and then it sends this
    // process no signals either, so the pager runs as it is.
    let handed = tcsetpgrp(terminal, group).is_ok();
    // The pager may have tried to read the terminal before it was its own, which stops it.
    // Waking a group that is not stopped does nothing.
    let _ = killpg(group, Signal::SIGCONT);
    if let Some(mut input) = child.stdin.take() {
        // The user may quit the pager before it has read everything, which ends the write with
        // a broken pipe. What they saw is what they wanted.
        let _ = input.write_all(text.as_bytes());
    }
    let status = child.wait();
    open.group.store(0, Ordering::SeqCst);
    if handed {
        take_the_terminal_back(terminal)?;
    }
    if let Some(settings) = settings {
        tcsetattr(terminal, SetArg::TCSANOW, &settings)?;
    }
    match status?.code() {
        Some(NOT_FOUND) => Err(io::Error::other("the shell found no such command")),
        Some(NOT_RUNNABLE) => Err(io::Error::other("the shell could not run it")),
        _ => Ok(()),
    }
}

/// Makes this process's group the terminal's foreground group again.
///
/// A process outside the foreground group that sets the foreground group gets SIGTTOU, which
/// stops it, so the signal is held back on this thread for the call.
pub(crate) fn take_the_terminal_back(terminal: BorrowedFd) -> io::Result<()> {
    let mut held = SigSet::empty();
    held.add(Signal::SIGTTOU);
    let mut before = SigSet::empty();
    pthread_sigmask(SigmaskHow::SIG_BLOCK, Some(&held), Some(&mut before))?;
    let taken = tcsetpgrp(terminal, getpgrp());
    pthread_sigmask(SigmaskHow::SIG_SETMASK, Some(&before), None)?;
    Ok(taken?)
}

/// The status a POSIX shell exits with when the command is not found.
const NOT_FOUND: i32 = 127;

/// The status a POSIX shell exits with when the command was found but could not be run.
const NOT_RUNNABLE: i32 = 126;

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd;
    use std::sync::Arc;
    use std::thread;

    use nix::pty::openpty;
    use nix::sys::termios::LocalFlags;

    use super::*;

    fn scratch_folder(name: &str) -> std::path::PathBuf {
        let folder =
            std::env::temp_dir().join(format!("halter-pager-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn show_on_a_terminal(pager: &str, text: &str) -> io::Result<()> {
        let terminal = openpty(None, None).unwrap();
        show(pager, text, terminal.slave.as_fd(), &OpenPager::default())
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
            &OpenPager::default(),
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
    fn an_open_pager_can_be_ended_from_another_thread() {
        let folder = scratch_folder("stop");
        let ready = folder.join("ready");
        let terminal = openpty(None, None).unwrap();
        let open = Arc::new(OpenPager::default());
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
