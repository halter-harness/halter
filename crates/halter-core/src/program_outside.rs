//! Runs a program that Halter starts outside the sandbox to its end.

use std::io;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::added_tool::StopCall;
use crate::clock::Clock;
use crate::tool::shell::entry_process::kill_with_children;

/// The most bytes of what a program prints that are held in memory.
const MOST_HELD: usize = 1024 * 1024;

/// What a program printed.
#[derive(Debug, Default)]
pub(crate) struct Printed {
    /// The end of it, or all.
    held: Vec<u8>,
    is_cut: bool,
}

impl Printed {
    fn push(&mut self, bytes: &[u8]) {
        self.held.extend_from_slice(bytes);
        if self.held.len() > MOST_HELD {
            self.held.drain(..self.held.len() - MOST_HELD / 2);
            self.is_cut = true;
        }
    }

    /// What is held of it, without the empty space around it.
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.held).trim().to_owned()
    }

    /// Whether its start is no longer held.
    pub(crate) fn is_cut(&self) -> bool {
        self.is_cut
    }
}

/// How the run of a program ended.
#[derive(Debug)]
pub(crate) enum ProgramEnd {
    Ended(ExitStatus),
    /// Nothing of it ran.
    NotStarted(io::Error),
    /// The user stopped it.
    Stopped,
    /// Its limit passed.
    TooLong,
}

/// Runs `command` until it ends, `limit` has passed or `stop` has resolved, and holds what it prints in
/// `printed`. It reads nothing. Its process group ends with it, and so does what a bubblewrap that
/// `command` starts has inside, also when this future is dropped.
pub(crate) async fn run_program(
    command: Command,
    limit: Duration,
    stop: StopCall<'_>,
    clock: &impl Clock,
    printed: &mut Printed,
) -> ProgramEnd {
    let mut command = tokio::process::Command::from(command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    tokio::select! {
        biased;
        end = to_its_end(command, printed) => end,
        () = stop => ProgramEnd::Stopped,
        () = clock.sleep(limit) => ProgramEnd::TooLong,
    }
}

/// The process group of a program that has not been waited for. All of it is killed when this is
/// dropped, with what bubblewrap started that has left it.
struct EndsWithTheCall(Pid);

impl EndsWithTheCall {
    /// Kills what the program, which has just ended, left behind.
    fn end_what_is_left(self) {
        // The group keeps its number for as long as anything is in it. It fails when nothing is.
        let _ = killpg(self.0, Signal::SIGKILL);
        std::mem::forget(self);
    }
}

impl Drop for EndsWithTheCall {
    fn drop(&mut self) {
        kill_with_children(self.0);
    }
}

/// Runs `command`, which leads a process group, to its end.
async fn to_its_end(mut command: tokio::process::Command, printed: &mut Printed) -> ProgramEnd {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return ProgramEnd::NotStarted(error),
    };
    let group = child.id().and_then(|id| i32::try_from(id).ok());
    let group = group.map(|id| EndsWithTheCall(Pid::from_raw(id)));
    let (mut output, mut errors) = (child.stdout.take(), child.stderr.take());
    let (mut from_output, mut from_errors) = ([0; 8192], [0; 8192]);
    while output.is_some() || errors.is_some() {
        tokio::select! {
            read = read_some(&mut output, &mut from_output) => printed.push(&from_output[..read]),
            read = read_some(&mut errors, &mut from_errors) => printed.push(&from_errors[..read]),
        }
    }
    let ended = child.wait().await;
    if let Some(group) = group {
        group.end_what_is_left();
    }
    match ended {
        Ok(status) => ProgramEnd::Ended(status),
        Err(error) => ProgramEnd::NotStarted(error),
    }
}

/// Reads the next bytes of `pipe` into `space` and says how many. A pipe at its end is taken away,
/// and one that is gone never has any.
async fn read_some(pipe: &mut Option<impl AsyncRead + Unpin>, space: &mut [u8]) -> usize {
    let Some(open) = pipe else {
        return std::future::pending().await;
    };
    // A pipe that can't be read any more has nothing left to say.
    let read = open.read(space).await.unwrap_or(0);
    if read == 0 {
        *pipe = None;
    }
    read
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::Read;
    use std::path::PathBuf;

    use super::*;
    use crate::clock::ManualClock;

    /// Runs `script` in a shell that has a named pipe open as its third file, until it ends or `stops`.
    /// Returns once no process that got the pipe from it runs any more.
    async fn run_until_nothing_is_left(name: &str, script: &str, stops: bool) -> ProgramEnd {
        let name = format!("halter-program-{name}-{}", std::process::id());
        let pipe: PathBuf = std::env::temp_dir().join(name);
        let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
        assert!(made.success());
        let mut command = Command::new("/bin/sh");
        let opened = format!("exec 3> '{}'; {script}", pipe.display());
        command.args(["-c", &opened]);
        let (ready, is_ready) = tokio::sync::oneshot::channel();
        // A thread of its own, so that a process which is left fails the test and doesn't hang it.
        let (sender, closed) = tokio::sync::oneshot::channel();
        let reading = pipe.clone();
        std::thread::spawn(move || {
            let mut open = File::open(reading).unwrap();
            let mut first = [0];
            let _ = open.read(&mut first);
            let _ = ready.send(());
            let _ = open.read_to_end(&mut Vec::new());
            sender.send(())
        });
        let stop: StopCall<'_> = Box::pin(async move {
            is_ready.await.unwrap();
            if !stops {
                std::future::pending::<()>().await;
            }
        });
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let mut printed = Printed::default();
        let limit = Duration::from_secs(60);
        let within = Duration::from_secs(3);
        let run = Box::pin(run_program(command, limit, stop, &clock, &mut printed));
        let end = tokio::time::timeout(within, run).await.expect("it ends");
        let left = tokio::time::timeout(within, closed).await;
        std::fs::remove_file(&pipe).unwrap();
        left.expect("nothing of it is left").unwrap();
        end
    }

    #[tokio::test]
    async fn what_a_program_leaves_in_the_background_ends_with_it() {
        let script = "sleep 1000 >&3 2>&3 & echo >&3";
        let end = run_until_nothing_is_left("background", script, false).await;
        assert!(matches!(end, ProgramEnd::Ended(status) if status.success()));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_stop_ends_a_child_that_left_the_group_as_bubblewraps_does() {
        let script = "setsid sh -c 'echo >&3; exec sleep 1000' & wait";
        let end = run_until_nothing_is_left("session", script, true).await;
        assert!(matches!(end, ProgramEnd::Stopped));
    }

    #[tokio::test]
    async fn what_a_program_says_after_it_closed_its_output_is_read_to_the_end() {
        let mut command = Command::new("/bin/sh");
        // More than a pipe holds, so the program waits until it is read.
        command.args(["-c", "exec >&-; head -c 200000 /dev/zero >&2"]);
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let mut printed = Printed::default();
        let (limit, stop) = (Duration::from_secs(60), Box::pin(std::future::pending()));
        let run = Box::pin(run_program(command, limit, stop, &clock, &mut printed));
        let end = tokio::time::timeout(Duration::from_secs(3), run).await;
        assert!(matches!(end, Ok(ProgramEnd::Ended(status)) if status.success()));
        assert_eq!(printed.held.len(), 200_000);
    }

    #[test]
    fn what_is_printed_without_end_is_held_by_its_last_part() {
        let mut printed = Printed::default();
        for _ in 0..2 {
            printed.push(&vec![b'a'; MOST_HELD / 2]);
        }
        assert!(!printed.is_cut());
        printed.push(b"the end");
        assert!(printed.is_cut() && printed.held.len() <= MOST_HELD);
        assert!(printed.text().ends_with("athe end"));
    }
}
