//! Runs a program that Halter starts outside the sandbox to its end.

use std::convert::Infallible;
use std::ffi::OsString;
use std::process::{Command, ExitStatus};
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::{Pid, getpgid};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, ChildStderr, ChildStdout};

use crate::added_tool::StopCall;
use crate::clock::Clock;
use crate::tool::shell::entry_process::{EntryProcess, StartFailure, started_by};

/// The most bytes of what a program prints that are held in memory.
const MOST_HELD: usize = 1024 * 1024;

/// How long a program that changes something may take to put things in order, once it was asked to end,
/// before it is killed.
pub(crate) const TIME_TO_END: Duration = Duration::from_secs(10);

/// How long what a program printed is still read for once it has ended. Only a process that left its
/// group can hold the pipes open then.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// The last part of some text, or all of it.
#[derive(Debug, Default)]
struct Held {
    bytes: Vec<u8>,
    is_cut: bool,
}

impl Held {
    fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        if self.bytes.len() > MOST_HELD {
            self.bytes.drain(..self.bytes.len() - MOST_HELD / 2);
            self.is_cut = true;
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).trim().to_owned()
    }
}

/// What a program printed.
#[derive(Debug, Default)]
pub(crate) struct Printed {
    /// Its output and its error output as they came.
    all: Held,
    /// Its output alone. What comes from both can mix in the middle of a line.
    output: Held,
}

impl Printed {
    /// Whether the start of all it printed is no longer held.
    pub(crate) fn is_cut(&self) -> bool {
        self.all.is_cut
    }

    /// What is held of all it printed, without the empty space around it.
    pub(crate) fn text(&self) -> String {
        self.all.text()
    }

    /// Its output without the error output, or none when the start of it is no longer held.
    pub(crate) fn whole_output(&self) -> Option<String> {
        (!self.output.is_cut).then(|| self.output.text())
    }
}

/// How the run of a program ended.
#[derive(Debug)]
pub(crate) enum ProgramEnd {
    Ended(ExitStatus),
    /// Nothing of it ran, for this reason.
    NotStarted(String),
    /// Some of it ran, and it was killed for this reason.
    Killed(String),
    /// The user stopped it.
    Stopped,
    /// Its limit passed.
    TooLong,
}

/// What the first process of a command is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Starts {
    /// The program itself.
    TheProgram,
    /// A bubblewrap, which starts the program in a room of its own.
    Bubblewrap,
}

/// Runs `command`, which `starts` a program, until it ends, `limit` has passed or `stop` has resolved,
/// and holds what it prints in `printed`. It reads nothing.
///
/// A program that is stopped or takes too long is asked to end as Ctrl-C does, so that it can take
/// back what it only half did, and is killed when `time_to_end` has passed too. With none it is killed
/// at once. Its process group ends with it,
/// and so does what a bubblewrap has inside. When this future is dropped or Halter dies, all of that is
/// killed.
pub(crate) async fn run_program(
    command: Command,
    starts: Starts,
    limit: Duration,
    time_to_end: Duration,
    stop: StopCall<'_>,
    clock: &impl Clock,
    printed: &mut Printed,
) -> ProgramEnd {
    let passed = command.get_envs();
    let environment: Vec<(OsString, OsString)> = passed
        .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
        .collect();
    let mut command = tokio::process::Command::from(command);
    let mut process = match EntryProcess::start_or_kill(&mut command, &environment) {
        Ok(process) => process,
        Err(StartFailure::NotStarted(why)) => return ProgramEnd::NotStarted(why),
        Err(StartFailure::Killed(why)) => return ProgramEnd::Killed(why),
    };
    drop(process.child.stdin.take());
    let mut pipes = Pipes::of(&mut process.child);
    let end = tokio::select! {
        biased;
        end = pipes.read_until_it_ends(&mut process.child, printed) => end,
        () = stop => ProgramEnd::Stopped,
        () = clock.sleep(limit) => ProgramEnd::TooLong,
    };
    let may_end_by_itself = process.child.id().is_some() && !time_to_end.is_zero();
    if may_end_by_itself && ask_to_end(&process.child, starts) {
        tokio::select! {
            biased;
            _ = pipes.read_until_it_ends(&mut process.child, printed) => {}
            () = clock.sleep(time_to_end) => {}
        }
    }
    if process.child.id().is_some() {
        process.end_now(Duration::ZERO, clock).await;
    } else {
        process.end_what_is_left().await;
    }
    tokio::select! {
        biased;
        () = pipes.read_to_the_end(printed) => {}
        () = clock.sleep(LAST_WORDS) => {}
    }
    end
}

/// Asks the program that `leader`, which has not been waited for, is or `starts` to end. Returns
/// whether there was one to ask.
fn ask_to_end(leader: &Child, starts: Starts) -> bool {
    let leader = leader.id().and_then(|id| i32::try_from(id).ok());
    let Some(leader) = leader.map(Pid::from_raw) else {
        return false;
    };
    match starts {
        Starts::TheProgram => killpg(leader, Signal::SIGINT).is_ok(),
        // A bubblewrap that gets the signal kills what is inside at once. Its one child is the first
        // process inside, and the program is a child of that one. The two share a group, and the first
        // ignores the signal as every first process does.
        Starts::Bubblewrap => {
            let inside = started_by(leader).into_iter().flat_map(started_by);
            let mut groups: Vec<Pid> = inside
                .filter_map(|program| getpgid(Some(program)).ok())
                .filter(|group| *group != leader)
                .collect();
            groups.dedup();
            let asked = groups
                .iter()
                .filter(|group| killpg(**group, Signal::SIGINT).is_ok());
            asked.count() > 0
        }
    }
}

/// The pipes that a program prints to.
struct Pipes {
    output: Option<ChildStdout>,
    errors: Option<ChildStderr>,
}

impl Pipes {
    fn of(child: &mut Child) -> Pipes {
        Pipes {
            output: child.stdout.take(),
            errors: child.stderr.take(),
        }
    }

    /// Reads into `printed` until `child` has ended. Something that it left running may still hold the
    /// pipes then.
    async fn read_until_it_ends(&mut self, child: &mut Child, printed: &mut Printed) -> ProgramEnd {
        tokio::select! {
            ended = child.wait() => match ended {
                Ok(status) => ProgramEnd::Ended(status),
                Err(error) => ProgramEnd::Killed(error.to_string()),
            },
            never = self.read_for_good(printed) => match never {},
        }
    }

    /// Reads into `printed` as long as it is asked to.
    async fn read_for_good(&mut self, printed: &mut Printed) -> Infallible {
        self.read_to_the_end(printed).await;
        std::future::pending().await
    }

    /// Reads into `printed` until nothing holds the pipes any more.
    async fn read_to_the_end(&mut self, printed: &mut Printed) {
        let (mut from_output, mut from_errors) = (vec![0; 8192], vec![0; 8192]);
        while self.output.is_some() || self.errors.is_some() {
            tokio::select! {
                read = read_some(&mut self.output, &mut from_output) => {
                    printed.all.push(&from_output[..read]);
                    printed.output.push(&from_output[..read]);
                }
                read = read_some(&mut self.errors, &mut from_errors) => {
                    printed.all.push(&from_errors[..read]);
                }
            }
        }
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

    use tokio::signal::unix::{SignalKind, signal};

    use super::*;
    use crate::clock::ManualClock;

    /// Runs `script` in a shell that has a named pipe open as its third file, until it ends or `stops`.
    /// Returns once no process that got the pipe from it runs any more.
    async fn run_until_nothing_is_left(
        name: &str,
        script: &str,
        starts: Starts,
        stops: bool,
    ) -> ProgramEnd {
        // A program can't hear Ctrl-C when it starts with the signal ignored, as this process does in the
        // background of a script. One that is caught here is a plain one again there.
        let _caught = signal(SignalKind::interrupt()).unwrap();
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
        let run = Box::pin(run_program(
            command,
            starts,
            limit,
            TIME_TO_END,
            stop,
            &clock,
            &mut printed,
        ));
        let end = tokio::time::timeout(within, run).await.expect("it ends");
        let left = tokio::time::timeout(within, closed).await;
        std::fs::remove_file(&pipe).unwrap();
        left.expect("nothing of it is left").unwrap();
        end
    }

    #[tokio::test]
    async fn what_a_program_leaves_in_the_background_ends_with_it() {
        for (name, script) in [
            ("background", "sleep 1000 >&3 2>&3 & echo >&3"),
            // It holds the output too, which has no end before it is gone.
            ("background-output", "sleep 1000 & echo >&3"),
        ] {
            let end = run_until_nothing_is_left(name, script, Starts::TheProgram, false).await;
            assert!(matches!(end, ProgramEnd::Ended(status) if status.success()));
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_stop_ends_a_child_that_left_the_group_as_bubblewraps_does() {
        let script = "setsid sh -c 'echo >&3; exec sleep 1000' & wait";
        let end = run_until_nothing_is_left("session", script, Starts::Bubblewrap, true).await;
        assert!(matches!(end, ProgramEnd::Stopped));
    }

    #[tokio::test]
    async fn a_program_that_is_stopped_can_put_things_in_order_first() {
        let name = format!("halter-program-tidied-{}", std::process::id());
        let note = std::env::temp_dir().join(name);
        let mark = note.display();
        // Ctrl-C reaches what the program waits for too, which says itself that it runs.
        let tidies =
            format!("trap 'echo tidied > \"{mark}\"; exit' INT; (echo >&3; exec sleep 1000); :");
        let end = run_until_nothing_is_left("order", &tidies, Starts::TheProgram, true).await;
        assert!(matches!(end, ProgramEnd::Stopped));
        assert_eq!(std::fs::read_to_string(&note).unwrap(), "tidied\n");
        std::fs::remove_file(note).unwrap();
    }

    #[tokio::test]
    async fn the_output_is_held_apart_from_the_errors() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "echo one; echo careful >&2; echo two"]);
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let mut printed = Printed::default();
        let (limit, stop) = (Duration::from_secs(60), Box::pin(std::future::pending()));
        run_program(
            command,
            Starts::TheProgram,
            limit,
            TIME_TO_END,
            stop,
            &clock,
            &mut printed,
        )
        .await;
        assert_eq!(printed.whole_output().unwrap(), "one\ntwo");
        assert!(printed.text().contains("careful"));
    }

    #[tokio::test]
    async fn what_a_program_says_after_it_closed_its_output_is_read_to_the_end() {
        let mut command = Command::new("/bin/sh");
        // More than a pipe holds, so the program waits until it is read.
        command.args(["-c", "exec >&-; head -c 200000 /dev/zero >&2"]);
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let mut printed = Printed::default();
        let (limit, stop) = (Duration::from_secs(60), Box::pin(std::future::pending()));
        let run = Box::pin(run_program(
            command,
            Starts::TheProgram,
            limit,
            TIME_TO_END,
            stop,
            &clock,
            &mut printed,
        ));
        let end = tokio::time::timeout(Duration::from_secs(3), run).await;
        assert!(matches!(end, Ok(ProgramEnd::Ended(status)) if status.success()));
        assert_eq!(printed.all.bytes.len(), 200_000);
    }

    #[test]
    fn what_is_printed_without_end_is_held_by_its_last_part() {
        let mut held = Held::default();
        for _ in 0..2 {
            held.push(&vec![b'a'; MOST_HELD / 2]);
        }
        assert!(!held.is_cut);
        held.push(b"the end");
        assert!(held.is_cut && held.bytes.len() <= MOST_HELD);
        assert!(held.text().ends_with("athe end"));
    }
}
