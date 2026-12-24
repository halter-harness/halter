//! Runs one command in a fresh bubblewrap sandbox, and stops it from inside when asked.
//!
//! The sandbox ends when its command returns, and everything the command started ends with it.
//! So this needs no process group and no watchdog: bubblewrap is killed if Halter dies, and the
//! halter binary inside stops everything when Halter closes the stop pipe.

use std::ffi::OsString;
use std::future::pending;
use std::io::{self, PipeReader, PipeWriter};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::{ExitStatus, Stdio};

use command_fds::CommandFdExt;
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::{Child, Command};

use super::{
    DRAIN, Ending, ForAJob, GRACE, OutputSink, Reading, drain, first_opened, read_into, read_now,
    stopped_by, take_last,
};
use crate::clock::Clock;
use crate::sandbox::bubblewrap::{Bubblewrap, BubblewrapStart, PassedPipes};
use crate::sandbox::entry_status::{EntryReport, EntryStatus};
use crate::sandbox::first_process::wait_until_gone;
use crate::sandbox::pause_pipes::PausePipes;
use crate::tool::output_file::OUTPUTS_VARIABLE;

/// What a sandboxed command needs besides the command itself.
pub(super) struct Sandboxed<'a> {
    pub(super) bubblewrap: &'a Bubblewrap,
    pub(super) environment: &'a [(OsString, OsString)],
    pub(super) outputs: &'a Path,
}

/// A sandbox that has started, with the pipe that carries its command's output.
pub(super) struct Running {
    sandbox: Sandbox,
    output: Receiver,
}

/// bubblewrap and the pipes that talk to it and to the halter binary inside.
struct Sandbox {
    bubblewrap: Child,
    // Only the halter binary inside writes it.
    status: Receiver,
    /// What was read from `status` while the command ran.
    reported: Vec<u8>,
    // bubblewrap's standard error. A command can write to it too, so it is read only when the
    // command never started.
    messages: Receiver,
    // bubblewrap writes the process id of its first process inside here.
    info: Receiver,
    // Closing it asks the halter binary inside to stop everything.
    stop: Option<PipeWriter>,
}

/// The pipes for one sandbox, made before bubblewrap's arguments, which name the file numbers
/// of those passed on.
pub(super) struct Pipes {
    output: Receiver,
    output_writer: PipeWriter,
    messages: Receiver,
    messages_writer: PipeWriter,
    status: Receiver,
    status_writer: PipeWriter,
    stop_reader: PipeReader,
    stop: PipeWriter,
    info: Receiver,
    info_writer: PipeWriter,
    /// Those over which Halter has everything inside paused, for a sandbox that may be.
    pause: Option<PausePipes>,
    /// The listeners for the ports that the command is to serve.
    ports: Option<OwnedFd>,
}

impl Pipes {
    /// Makes the pipes besides those `for_a_job`, or says why the command could not start.
    pub(super) fn new(for_a_job: Option<ForAJob>) -> Result<Pipes, Ending> {
        let could_not_start = |error: io::Error| Ending::CouldNotStart(error.to_string());
        let receiver = |reader: io::PipeReader| {
            Receiver::from_owned_fd(reader.into()).map_err(could_not_start)
        };
        let (output, output_writer) = io::pipe().map_err(could_not_start)?;
        let (messages, messages_writer) = io::pipe().map_err(could_not_start)?;
        let (status, status_writer) = io::pipe().map_err(could_not_start)?;
        let (stop_reader, stop) = io::pipe().map_err(could_not_start)?;
        let (info, info_writer) = io::pipe().map_err(could_not_start)?;
        let (pause, ports) = match for_a_job {
            Some(ForAJob {
                pause, listeners, ..
            }) => (Some(pause), listeners),
            None => (None, None),
        };
        Ok(Pipes {
            output: receiver(output)?,
            output_writer,
            messages: receiver(messages)?,
            messages_writer,
            status: receiver(status)?,
            status_writer,
            stop_reader,
            stop,
            info: receiver(info)?,
            info_writer,
            pause,
            ports,
        })
    }

    /// The file numbers bubblewrap and the halter binary inside are told.
    pub(super) fn passed(&self) -> PassedPipes {
        PassedPipes {
            status: self.status_writer.as_raw_fd(),
            stop: self.stop_reader.as_raw_fd(),
            info: self.info_writer.as_raw_fd(),
            pause: self.pause.as_ref().map(PausePipes::numbers),
            serves_ports: self.ports.is_some(),
        }
    }
}

/// Starts bubblewrap with `start`'s arguments for `command`, or says why it could not start.
/// `start` must name the file numbers `pipes` has.
///
/// bubblewrap starts with only the clean environment, since the halter binary inside starts
/// with bubblewrap's environment. The halter binary inside closes every file bubblewrap
/// passed on but the pipes it is told of before bash starts. bubblewrap is killed when the
/// returned value is dropped, and when the thread that called this ends.
///
/// The caller holds the lock on starting processes from the pipes' making to here.
pub(super) fn start(
    sandboxed: &Sandboxed<'_>,
    start: &BubblewrapStart,
    pipes: Pipes,
    command: &str,
) -> Result<Running, Ending> {
    let could_not_start = |error: io::Error| Ending::CouldNotStart(error.to_string());
    let Pipes {
        output,
        output_writer,
        messages,
        messages_writer,
        status,
        status_writer,
        stop_reader,
        stop,
        info,
        info_writer,
        pause,
        ports,
    } = pipes;
    // Passed at the numbers they have here, which `start` names, so nothing is moved onto a
    // number in the new process that the standard library may be using there.
    let mut passed: Vec<OwnedFd> =
        vec![status_writer.into(), stop_reader.into(), info_writer.into()];
    passed.extend(pause.into_iter().flat_map(PausePipes::into_files));
    let mut bubblewrap = Command::new(sandboxed.bubblewrap.program());
    bubblewrap
        .args(start.arguments())
        .arg(command)
        .env_clear()
        .envs(
            sandboxed
                .environment
                .iter()
                .map(|(name, value)| (name, value)),
        )
        .env(super::GIT_PROMPT_VARIABLE, "0")
        .env(OUTPUTS_VARIABLE, sandboxed.outputs)
        .stdin(ports.map_or_else(Stdio::null, Stdio::from))
        .stdout(output_writer)
        .stderr(messages_writer)
        .preserved_fds(passed)
        // Keeps a Ctrl-C in the terminal from reaching the sandbox, as with a plain command.
        .process_group(0)
        .kill_on_drop(true);
    let child = bubblewrap.spawn().map_err(could_not_start)?;
    // The command holds Halter's copies of the pipe ends given to bubblewrap. Dropping it
    // closes them, so the status pipe ends when the halter binary inside ends.
    drop(bubblewrap);
    Ok(Running {
        sandbox: Sandbox {
            bubblewrap: child,
            status,
            reported: Vec::new(),
            messages,
            info,
            stop: Some(stop),
        },
        output,
    })
}

impl Running {
    /// Waits for the sandbox to end, or stops it when `stop` gives a reason or a path that `closed`
    /// had closed may be open. Returns how the command ended.
    pub(super) async fn finish(
        mut self,
        clock: &impl Clock,
        stop: impl Future<Output = Ending>,
        closed: Option<&BubblewrapStart>,
        output: &mut impl OutputSink,
    ) -> Ending {
        let mut reading = Reading::Open;
        let ending = {
            let mut read = pin!(read_into(&mut self.output, output));
            let stopped = {
                let Sandbox {
                    bubblewrap,
                    status,
                    reported,
                    ..
                } = &mut self.sandbox;
                let mut stop = pin!(stopped_by(stop, opened(closed, status, reported, clock)));
                loop {
                    // Biased for the same reasons as a plain command: an end that came with the
                    // limit counts as an end, and a busy output cannot hide the limit.
                    tokio::select! {
                        biased;
                        status = bubblewrap.wait() => break Err(status),
                        ending = &mut stop => break Ok(ending),
                        result = &mut read, if reading.is_open() => reading = Reading::Ended(result),
                    }
                }
            };
            let ending = match stopped {
                Err(status) => self.sandbox.ending(status, clock).await,
                // The command could read what is open now for as long as it may tidy up.
                Ok(ending @ Ending::ClosedFileOpened(_)) => {
                    self.sandbox.kill().await;
                    ending
                }
                Ok(ending) => {
                    let ending = stopped_with(ending, self.sandbox.reported_end());
                    self.sandbox.stop(clock).await;
                    ending
                }
            };
            wait_until_gone(&mut self.sandbox.info, clock).await;
            drain(&mut read, &mut reading, clock).await;
            ending
        };
        if let Reading::Ended(Err(error)) = &reading {
            output.note_read_error(error);
        }
        if reading.is_open() {
            take_last(&self.output, output);
        }
        ending
    }
}

/// The first path that `closed` had closed and that may be open. None is looked for without it.
///
/// It waits for the first line on `status`, which comes once every mount is in place, and keeps it
/// in `reported`. Until then the empty files that close missing paths are not there.
async fn opened(
    closed: Option<&BubblewrapStart>,
    status: &mut Receiver,
    reported: &mut Vec<u8>,
    clock: &impl Clock,
) -> PathBuf {
    let Some(closed) = closed else {
        return pending().await;
    };
    match status.read_buf(reported).await {
        Ok(1..) => first_opened(|| closed.first_opened(), clock).await,
        // The sandbox never came up, and how it ended says why.
        Ok(0) | Err(_) => pending().await,
    }
}

impl Sandbox {
    /// How the command ended, once bubblewrap has exited on its own.
    async fn ending(&mut self, status: io::Result<ExitStatus>, clock: &impl Clock) -> Ending {
        let status = match status {
            Ok(status) => status,
            Err(error) => {
                return Ending::Abandoned(format!("waiting for bubblewrap failed: {error}"));
            }
        };
        let abandoned = || {
            Ending::Abandoned(format!(
                "the sandbox ended without saying how the command ended ({status})"
            ))
        };
        let mut report = String::from_utf8_lossy(&self.reported).into_owned();
        report.push_str(&read_all(&mut self.status, clock).await);
        match EntryReport::read(&report) {
            EntryReport::Ended(status) => ended_with(status),
            EntryReport::Failed(reason) => Ending::CouldNotStart(reason),
            EntryReport::Started => abandoned(),
            // Nothing inside ever ran, so what bubblewrap wrote says why.
            EntryReport::NotStarted => {
                let messages = read_all(&mut self.messages, clock).await;
                match messages.trim() {
                    "" => abandoned(),
                    message => Ending::CouldNotStart(message.to_owned()),
                }
            }
        }
    }

    /// How the command ended, when the sandbox has said that by now.
    fn reported_end(&mut self) -> Option<Ending> {
        let mut buffer = [0; 1024];
        while let Ok(count @ 1..) = read_now(&self.status, &mut buffer) {
            self.reported.extend_from_slice(&buffer[..count]);
        }
        match EntryReport::read(&String::from_utf8_lossy(&self.reported)) {
            EntryReport::Ended(status) => Some(ended_with(status)),
            EntryReport::NotStarted | EntryReport::Started | EntryReport::Failed(_) => None,
        }
    }

    /// Asks everything inside to stop, then kills bubblewrap if it has not ended within
    /// `GRACE`. Returns once bubblewrap has exited.
    async fn stop(&mut self, clock: &impl Clock) {
        self.stop = None;
        tokio::select! {
            _ = self.bubblewrap.wait() => {}
            () = clock.sleep(GRACE) => {}
        }
        self.kill().await;
    }

    /// Kills bubblewrap and with it everything inside, and returns once it has exited.
    async fn kill(&mut self) {
        // A kill to bubblewrap ends everything inside. It fails only when bubblewrap has
        // already been reaped, and then there is nothing left to kill.
        let _ = self.bubblewrap.start_kill();
        // The kill cannot be ignored, so this returns at once, and it reaps bubblewrap.
        let _ = self.bubblewrap.wait().await;
    }
}

/// How a command ended whose sandbox was stopped with `ending`, when it had `ended` before that. The
/// sandbox can last a moment longer than its command.
fn stopped_with(ending: Ending, ended: Option<Ending>) -> Ending {
    match ending {
        // Something went wrong while the command ran, so its own end doesn't tell all.
        Ending::Abandoned(_) => ending,
        Ending::Cancelled
        | Ending::TimedOut(_)
        | Ending::Exited(_)
        | Ending::Signalled(_)
        | Ending::CouldNotStart(_)
        | Ending::ClosedFileOpened(_)
        | Ending::DiskFilled(_) => ended.unwrap_or(ending),
    }
}

fn ended_with(status: EntryStatus) -> Ending {
    match status {
        EntryStatus::Exited(code) => Ending::Exited(code),
        EntryStatus::Signalled(signal) => Ending::Signalled(signal),
    }
}

/// Reads `pipe` until every writer has closed it, for at most `DRAIN`.
pub(crate) async fn read_all(pipe: &mut Receiver, clock: &impl Clock) -> String {
    let mut bytes = Vec::new();
    let read = pipe.read_to_end(&mut bytes);
    tokio::select! {
        _ = read => {}
        () = clock.sleep(DRAIN) => {}
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_that_came_after_the_end_counts_only_when_something_went_wrong() {
        let went_wrong = Ending::Abandoned("a paused job moved".into());
        let ended = || Some(Ending::Exited(0));

        assert_eq!(stopped_with(Ending::Cancelled, ended()), Ending::Exited(0));
        assert_eq!(stopped_with(Ending::Cancelled, None), Ending::Cancelled);
        assert_eq!(stopped_with(went_wrong.clone(), ended()), went_wrong);
    }
}
