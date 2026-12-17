//! Runs one command in a fresh bubblewrap sandbox, and stops it from inside when asked.
//!
//! The sandbox ends when its command returns, and everything the command started ends with it.
//! So this needs no process group and no watchdog: bubblewrap is killed if Halter dies, and the
//! halter binary inside stops everything when Halter closes the stop pipe.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, PipeWriter, Read, Write};
use std::path::Path;
use std::pin::pin;
use std::process::ExitStatus;
use std::sync::PoisonError;

use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::{Child, Command};

use super::{
    Capped, DRAIN, Ending, GRACE, OutputCap, Reading, STARTING, TimeLimit, drain, read_into,
};
use crate::clock::Clock;
use crate::sandbox::bubblewrap::{Bubblewrap, BubblewrapStart};
use crate::sandbox::entry_status::EntryStatus;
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

/// bubblewrap and the two pipes that talk to the halter binary inside.
struct Sandbox {
    bubblewrap: Child,
    status: Receiver,
    // The status line starts with it. Only the halter binary inside is told it.
    key: String,
    // Closing it asks the halter binary inside to stop everything.
    stop: Option<PipeWriter>,
}

/// Starts bubblewrap with `start`'s arguments for `command`, or says why it could not start.
///
/// bubblewrap starts with only the clean environment and with no open files but its three
/// pipes, since the halter binary inside starts with bubblewrap's environment. It is killed
/// when the returned value is dropped, and when the thread that called this ends.
pub(super) fn start(
    sandboxed: &Sandboxed<'_>,
    start: &BubblewrapStart,
    command: &str,
) -> Result<Running, Ending> {
    // The lock guards no data, so one a panicking thread left poisoned is still sound.
    let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    let could_not_start = |error: io::Error| Ending::CouldNotStart(error.to_string());
    let (output, output_writer) = io::pipe().map_err(could_not_start)?;
    let output = Receiver::from_owned_fd(output.into()).map_err(could_not_start)?;
    let (status, status_writer) = io::pipe().map_err(could_not_start)?;
    let status = Receiver::from_owned_fd(status.into()).map_err(could_not_start)?;
    let (stop_reader, mut stop) = io::pipe().map_err(could_not_start)?;
    let key = status_key().map_err(could_not_start)?;
    // The halter binary inside reads the key before it starts bash, so the pipe is empty again
    // by the time a command could look at it. The pipe holds far more than one line, so this
    // write does not wait.
    stop.write_all(format!("{key}\n").as_bytes())
        .map_err(could_not_start)?;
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
        .stdin(stop_reader)
        .stdout(output_writer)
        .stderr(status_writer)
        // Keeps a Ctrl-C in the terminal from reaching the sandbox, as with a plain command.
        .process_group(0)
        .kill_on_drop(true);
    let child = bubblewrap.spawn().map_err(could_not_start)?;
    Ok(Running {
        sandbox: Sandbox {
            bubblewrap: child,
            status,
            key,
            stop: Some(stop),
        },
        output,
    })
}

/// A new key for one sandbox's status line: 16 bytes from the kernel's random source, in hex.
///
/// It is a secret the command must not guess, not an id a test would need to know, so it
/// comes from the kernel and not from the id source passed around.
fn status_key() -> io::Result<String> {
    let mut bytes = [0_u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let mut key = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(key, "{byte:02x}");
    }
    Ok(key)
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
        live: &mut LiveOutput,
    ) -> (Ending, Capped) {
        let mut cap = OutputCap::new(saver);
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
            drain(&mut read, &mut reading, clock).await;
            ending
        };
        if let Reading::Ended(Err(error)) = &reading {
            cap.note_read_error(error);
        }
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
        let text = self.status_text(clock).await;
        match EntryStatus::read(&text, &self.key) {
            Ok(EntryStatus::Exited(code)) => Ending::Exited(code),
            Ok(EntryStatus::Signalled(signal)) => Ending::Signalled(signal),
            Err(message) if message.is_empty() => Ending::Abandoned(format!(
                "the sandbox ended without saying how the command ended ({status})"
            )),
            Err(message) => Ending::CouldNotStart(message),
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
        // A kill to bubblewrap ends everything inside at once. It fails only when bubblewrap
        // has already been reaped, and then there is nothing left to kill.
        let _ = self.bubblewrap.start_kill();
        // The kill cannot be ignored, so this returns at once, and it reaps bubblewrap.
        let _ = self.bubblewrap.wait().await;
    }

    /// Everything written to the status pipe. bubblewrap and the processes inside hold its only
    /// writing ends, and both have exited, so the read ends at once; `DRAIN` bounds it all the
    /// same.
    async fn status_text(&mut self, clock: &impl Clock) -> String {
        let mut bytes = Vec::new();
        let read = self.status.read_to_end(&mut bytes);
        tokio::select! {
            _ = read => {}
            () = clock.sleep(DRAIN) => {}
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}
