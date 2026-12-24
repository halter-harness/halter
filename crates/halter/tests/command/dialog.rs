//! Talks to a command of halter's that shows pages and asks questions, on a pseudo-terminal.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::process::{Child, Command, Stdio};

use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use nix::pty::{OpenptyResult, Winsize, openpty};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

/// What stands at the end of every page that asks something.
const QUESTION: &str = "Your answer: ";

/// A terminal of 30 rows and 100 columns.
pub(crate) fn pseudo_terminal() -> OpenptyResult {
    let size = Winsize {
        ws_row: 30,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let pty = openpty(&size, None).unwrap();
    // Halter must not get a copy of this end, or the other would never close.
    fcntl(&pty.master, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
    pty
}

/// A command of halter's that asks questions, on a pseudo-terminal.
pub(crate) struct Dialog {
    child: Child,
    terminal: File,
    seen: String,
}

impl Dialog {
    /// Starts `command`, which is halter, on a terminal of 30 rows and 100 columns.
    pub(crate) fn start(mut command: Command) -> Dialog {
        let pty = pseudo_terminal();
        let child = command
            .stdin(Stdio::from(pty.slave.try_clone().unwrap()))
            .stdout(Stdio::from(pty.slave.try_clone().unwrap()))
            .stderr(Stdio::from(pty.slave))
            .spawn()
            .unwrap();
        Dialog {
            child,
            terminal: File::from(pty.master),
            seen: String::new(),
        }
    }

    /// The next page, up to its question.
    pub(crate) fn page(&mut self) -> String {
        self.page_up_to(QUESTION)
    }

    /// The next page, up to this `question` at its end.
    pub(crate) fn page_up_to(&mut self, question: &str) -> String {
        while !self.seen.ends_with(question) {
            assert!(self.read(), "halter ended early: {}", self.seen);
        }
        std::mem::take(&mut self.seen)
    }

    /// Types `line` and returns the page that follows.
    pub(crate) fn answer(&mut self, line: &str) -> String {
        self.send(line);
        self.page()
    }

    pub(crate) fn send(&mut self, line: &str) {
        self.terminal
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
    }

    /// Types the last answer, and returns the exit status with all that halter still wrote.
    pub(crate) fn end_with(mut self, line: &str) -> (i32, String) {
        self.send(line);
        self.end()
    }

    /// Asks halter to stop as Ctrl-C does, and returns what `end` does.
    pub(crate) fn stop(self) -> (i32, String) {
        let child = Pid::from_raw(self.child.id().cast_signed());
        kill(child, Signal::SIGINT).unwrap();
        self.end()
    }

    /// The exit status with all that halter still wrote, once it has ended.
    pub(crate) fn end(mut self) -> (i32, String) {
        while self.read() {}
        let status = self.child.wait().unwrap();
        (status.code().unwrap(), self.seen)
    }

    /// Reads what halter writes next. False once it has ended. Fails after 10 seconds of silence.
    fn read(&mut self) -> bool {
        let mut ready = [PollFd::new(self.terminal.as_fd(), PollFlags::POLLIN)];
        let ready = poll(&mut ready, PollTimeout::from(10_000_u16)).unwrap();
        assert_ne!(ready, 0, "halter hangs after: {}", self.seen);
        let mut chunk = [0; 4096];
        // Linux gives an error once the other end is closed, and macOS nothing.
        let read = self.terminal.read(&mut chunk).unwrap_or(0);
        let text = String::from_utf8_lossy(&chunk[..read]);
        self.seen.push_str(&text.replace('\r', ""));
        read > 0
    }
}
