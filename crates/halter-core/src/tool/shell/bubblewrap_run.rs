//! Runs one command in a fresh bubblewrap sandbox, and stops it from inside when asked.
//!
//! The sandbox ends when its command returns, and everything the command started ends with it.
//! So this needs no process group and no watchdog: bubblewrap is killed if Halter dies, and the
//! halter binary inside stops everything when Halter closes the stop pipe.

use std::ffi::OsString;
use std::io::{self, PipeReader, PipeWriter};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::pin::pin;
use std::process::{ExitStatus, Stdio};

use command_fds::CommandFdExt;
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::{Child, Command};

use super::{Capped, DRAIN, Ending, GRACE, OutputCap, Reading, TimeLimit, drain, read_into};
use crate::clock::Clock;
use crate::grant::Mask;
use crate::sandbox::bubblewrap::{Bubblewrap, BubblewrapStart, PassedPipes};
use crate::sandbox::entry_status::{EntryReport, EntryStatus};
use crate::tool::live_output::LiveOutput;
use crate::tool::output_file::{OUTPUTS_VARIABLE, OutputSaver};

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
}

impl Pipes {
    /// Makes the pipes, or says why the command could not start.
    pub(super) fn new() -> Result<Pipes, Ending> {
        let could_not_start = |error: io::Error| Ending::CouldNotStart(error.to_string());
        let receiver = |reader: io::PipeReader| {
            Receiver::from_owned_fd(reader.into()).map_err(could_not_start)
        };
        let (output, output_writer) = io::pipe().map_err(could_not_start)?;
        let (messages, messages_writer) = io::pipe().map_err(could_not_start)?;
        let (status, status_writer) = io::pipe().map_err(could_not_start)?;
        let (stop_reader, stop) = io::pipe().map_err(could_not_start)?;
        let (info, info_writer) = io::pipe().map_err(could_not_start)?;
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
        })
    }

    /// The file numbers bubblewrap and the halter binary inside are told.
    pub(super) fn passed(&self) -> PassedPipes {
        PassedPipes {
            status: self.status_writer.as_raw_fd(),
            stop: self.stop_reader.as_raw_fd(),
            info: self.info_writer.as_raw_fd(),
        }
    }
}

/// Starts bubblewrap with `start`'s arguments for `command`, or says why it could not start.
/// `start` must name the file numbers `pipes` has.
///
/// bubblewrap starts with only the clean environment, since the halter binary inside starts
/// with bubblewrap's environment. The halter binary inside closes every file bubblewrap
/// passed on but the status and stop pipes before bash starts. bubblewrap is killed when the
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
    } = pipes;
    // Passed at the numbers they have here, which `start` names, so nothing is moved onto a
    // number in the new process that the standard library may be using there.
    let passed: Vec<OwnedFd> = vec![status_writer.into(), stop_reader.into(), info_writer.into()];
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
        .stdin(Stdio::null())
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
            messages,
            info,
            stop: Some(stop),
        },
        output,
    })
}

impl Running {
    /// Waits for the sandbox to end, or stops it when the limit runs out or the prompt is
    /// cancelled. Returns how the command ended and its output.
    pub(super) async fn finish(
        mut self,
        limit: TimeLimit,
        clock: &impl Clock,
        cancel: impl Future<Output = ()>,
        saver: OutputSaver,
        mask: Mask,
        live: &mut LiveOutput,
    ) -> (Ending, Capped) {
        let mut cap = OutputCap::new(saver, mask);
        let mut reading = Reading::Open;
        let ending = {
            let mut read = pin!(read_into(&mut self.output, &mut cap, live));
            let mut time_up = pin!(clock.sleep(limit.duration()));
            let mut cancel = pin!(cancel);
            let stopped = loop {
                // Biased for the same reasons as a plain command: an end that came with the
                // limit counts as an end, and a busy output cannot hide the limit.
                tokio::select! {
                    biased;
                    status = self.sandbox.bubblewrap.wait() => break Err(status),
                    () = &mut time_up => break Ok(Ending::TimedOut(limit)),
                    () = &mut cancel => break Ok(Ending::Cancelled),
                    result = &mut read, if reading.is_open() => reading = Reading::Ended(result),
                }
            };
            let ending = match stopped {
                Err(status) => self.sandbox.ending(status, clock).await,
                Ok(ending) => {
                    self.sandbox.stop(clock).await;
                    ending
                }
            };
            self.sandbox.wait_until_gone(clock).await;
            drain(&mut read, &mut reading, clock).await;
            ending
        };
        if let Reading::Ended(Err(error)) = &reading {
            cap.note_read_error(error);
        }
        cap.end(live);
        (ending, cap.finish())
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
        match EntryReport::read(&read_all(&mut self.status, clock).await) {
            EntryReport::Ended(EntryStatus::Exited(code)) => Ending::Exited(code),
            EntryReport::Ended(EntryStatus::Signalled(signal)) => Ending::Signalled(signal),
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

    /// Asks everything inside to stop, then kills bubblewrap if it has not ended within
    /// `GRACE`. Returns once bubblewrap has exited.
    async fn stop(&mut self, clock: &impl Clock) {
        self.stop = None;
        tokio::select! {
            _ = self.bubblewrap.wait() => {}
            () = clock.sleep(GRACE) => {}
        }
        // A kill to bubblewrap ends everything inside. It fails only when bubblewrap has
        // already been reaped, and then there is nothing left to kill.
        let _ = self.bubblewrap.start_kill();
        // The kill cannot be ignored, so this returns at once, and it reaps bubblewrap.
        let _ = self.bubblewrap.wait().await;
    }

    /// Waits, at most `GRACE`, until bubblewrap's first process inside has ended, once
    /// bubblewrap itself has.
    ///
    /// bubblewrap can exit as soon as the halter binary inside has, and the kernel then ends
    /// the rest of the sandbox a moment later. Until it has, a process inside could still write
    /// a protected path. The first process ends last, so its end means nothing is left.
    async fn wait_until_gone(&mut self, clock: &impl Clock) {
        let info = read_all(&mut self.info, clock).await;
        let Some(pid) = first_process(&info) else {
            return;
        };
        let mut bound = pin!(clock.sleep(GRACE));
        tokio::select! {
            watched = until_ended(pid) => {
                // A process that could not be watched may still be running, so the whole
                // bound is waited out instead.
                if !watched {
                    bound.await;
                }
            }
            () = &mut bound => {}
        }
    }
}

/// The process id of bubblewrap's first process inside, from the JSON it wrote on the info
/// pipe. None when bubblewrap wrote nothing, which happens when it failed before the sandbox
/// was made.
fn first_process(info: &str) -> Option<i32> {
    let info: serde_json::Value = serde_json::from_str(info).ok()?;
    i32::try_from(info.get("child-pid")?.as_i64()?).ok()
}

/// Returns true once the process `pid` has ended, or at once when it has already gone. Returns
/// false when it cannot be watched, or has not ended within `GRACE`.
#[cfg(target_os = "linux")]
async fn until_ended(pid: i32) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::Errno;
    use rustix::process::{Pid, PidfdFlags, pidfd_open};

    let Some(pid) = Pid::from_raw(pid) else {
        return false;
    };
    let pidfd = match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(pidfd) => pidfd,
        Err(Errno::SRCH) => return true,
        Err(_) => return false,
    };
    // The wait runs on a thread of its own, with its own bound, so a process id that the
    // kernel gave to another process meanwhile costs at most `GRACE` and never leaves a thread
    // waiting.
    let waited = tokio::task::spawn_blocking(move || {
        let Ok(bound) = Timespec::try_from(GRACE) else {
            return false;
        };
        let mut watch = [PollFd::new(&pidfd, PollFlags::IN)];
        // A pidfd turns readable when its process ends.
        matches!(poll(&mut watch, Some(&bound)), Ok(ready) if ready > 0)
    });
    waited.await.unwrap_or(false)
}

/// bubblewrap runs only on Linux, so there is never a process to wait for elsewhere.
#[cfg(not(target_os = "linux"))]
#[expect(
    clippy::unused_async,
    reason = "it stands in for the Linux version, which the caller awaits"
)]
async fn until_ended(_pid: i32) -> bool {
    true
}

/// Everything written to a pipe whose writers have all exited. The read ends at once; `DRAIN`
/// bounds it all the same.
/// Reads `pipe` until every writer has closed it, for at most `DRAIN`.
pub(super) async fn read_all(pipe: &mut Receiver, clock: &impl Clock) -> String {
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
    fn the_first_process_is_read_from_bubblewraps_info() {
        let info = "{\n    \"child-pid\": 4242,\n    \"pid-namespace\": 4026532303\n}\n";
        assert_eq!(first_process(info), Some(4242));
    }

    #[test]
    fn info_without_a_process_id_names_none() {
        for info in [
            "",
            "{",
            "{}",
            "{\"child-pid\": \"4242\"}",
            "{\"child-pid\": 99999999999}",
        ] {
            assert_eq!(first_process(info), None, "{info}");
        }
    }
}
