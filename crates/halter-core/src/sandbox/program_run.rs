//! Runs the program of an extension once in its sandbox, as a hook does, and says how it ended.

use std::io;
use std::pin::pin;
use std::sync::PoisonError;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::ChildStdin;

use crate::clock::Clock;
use crate::extensions::HookEnding;
use crate::hook::{HookRun, MOST_OUTPUT};
use crate::sandbox::entry_status::{EntryReport, EntryStatus};
use crate::sandbox::kept_output::KeptOutput;
use crate::sandbox::running_program::{ProgramPipes, ProgramSandbox};
use crate::tool::shell::STARTING;
use crate::tool::shell::bubblewrap_run::read_all;

/// The number of SIGKILL, the signal that ends a sandbox from outside, as when the system has no
/// memory left.
const SIGKILL: i32 = 9;

impl ProgramSandbox {
    /// Runs the program once with `input` on its standard input. It is stopped once `limit` has
    /// passed or `stop` has resolved, and what it wrote to its standard output is dropped then.
    /// When this returns, everything it started has ended, but for what `start` says of macOS.
    /// Dropping the future stops it too.
    pub async fn run_once(
        &self,
        input: &str,
        limit: Duration,
        stop: impl Future<Output = ()>,
        clock: &impl Clock,
    ) -> HookRun {
        let not_started = |reason| HookRun::silent(HookEnding::NotStarted { reason });
        let (mut status, status_writer) = match status_pipe() {
            Ok(pipe) => pipe,
            Err(error) => return not_started(format!("cannot start the sandbox: {error}")),
        };
        let (
            mut running,
            ProgramPipes {
                input: to_program,
                output,
            },
        ) = match self.start_telling(Some(status_writer)) {
            Ok(started) => started,
            Err(problem) => return not_started(problem),
        };
        let mut output = KeptOutput::start_of(output, MOST_OUTPUT, self.mask.fresh());
        let stopped = {
            let mut writing = pin!(write(to_program, input));
            let mut time_up = pin!(clock.sleep(limit));
            let mut stop = pin!(stop);
            let mut is_writing = true;
            loop {
                // Biased, so an end that came at the same moment as the limit counts as an end.
                tokio::select! {
                    biased;
                    () = running.ended() => break None,
                    () = &mut time_up => break Some(HookEnding::TimedOut),
                    () = &mut stop => break Some(HookEnding::Cancelled),
                    () = &mut writing, if is_writing => is_writing = false,
                }
            }
        };
        if let Some(ending) = stopped {
            let errors = running.stop(clock).await;
            return HookRun {
                errors,
                ..HookRun::silent(ending)
            };
        }
        let report = EntryReport::read(&read_all(&mut status, clock).await);
        let errors = running.end(clock).await;
        let output = output.end(clock).await;
        let ended = |ending| HookRun {
            ending,
            output: output.text,
            left_out: output.left_out,
            errors: errors.clone(),
        };
        match report {
            EntryReport::Ended(EntryStatus::Exited(code)) => ended(HookEnding::Exited { code }),
            EntryReport::Ended(EntryStatus::Signalled(signal)) => {
                ended(HookEnding::Signalled { signal })
            }
            EntryReport::Started => ended(HookEnding::Signalled { signal: SIGKILL }),
            EntryReport::Failed(reason) => not_started(reason),
            EntryReport::NotStarted if errors.is_empty() => {
                not_started("the sandbox ended before it".to_owned())
            }
            EntryReport::NotStarted => not_started(errors),
        }
    }
}

/// A pipe on which a hidden mode says how it went. No other process that starts meanwhile gets an end
/// of it.
pub(crate) fn status_pipe() -> io::Result<(Receiver, io::PipeWriter)> {
    // The lock guards no data, so one a panicking thread left poisoned is still sound.
    let starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    let (reader, writer) = io::pipe()?;
    drop(starting);
    Ok((Receiver::from_owned_fd(reader.into())?, writer))
}

/// Gives the program its `input` and closes it.
async fn write(mut to_program: ChildStdin, input: &str) {
    // It fails when the program closes its input unread, which it may.
    let _ = to_program.write_all(input.as_bytes()).await;
}
