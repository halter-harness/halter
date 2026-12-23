//! Runs the program of an extension once in its sandbox, as a hook does, and says how it ended.

use std::io;
use std::pin::pin;
use std::time::Duration;

use tokio::io::{AsyncWriteExt, copy, sink};
use tokio::net::unix::pipe::Receiver;

use crate::clock::Clock;
use crate::extensions::HookEnding;
use crate::hook::HookRun;
use crate::sandbox::entry_status::{EntryReport, EntryStatus};
use crate::sandbox::running_program::{ProgramPipes, ProgramSandbox};
use crate::tool::shell::bubblewrap_run::read_all;

/// The number of SIGKILL, the signal that ends a sandbox from outside, as when the system has no
/// memory left.
const SIGKILL: i32 = 9;

impl ProgramSandbox {
    /// Runs the program once with `input` on its standard input, and drops what it writes to its
    /// standard output. It is stopped once `limit` has passed or `stop` has resolved. When this
    /// returns, everything it started has ended, but for what `start` says of macOS. Dropping the
    /// future stops it too.
    pub async fn run_once(
        &self,
        input: &str,
        limit: Duration,
        stop: impl Future<Output = ()>,
        clock: &impl Clock,
    ) -> HookRun {
        let not_started = |reason: String| HookRun {
            ending: HookEnding::NotStarted { reason },
            errors: String::new(),
        };
        let (mut status, status_writer) = match status_pipe() {
            Ok(pipe) => pipe,
            Err(error) => return not_started(format!("cannot start the sandbox: {error}")),
        };
        let (mut running, pipes) = match self.start_telling(Some(status_writer)) {
            Ok(started) => started,
            Err(problem) => return not_started(problem),
        };
        let stopped = {
            let mut talk = pin!(talk(pipes, input));
            let mut time_up = pin!(clock.sleep(limit));
            let mut stop = pin!(stop);
            let mut is_talking = true;
            loop {
                // Biased, so an end that came at the same moment as the limit counts as an end.
                tokio::select! {
                    biased;
                    () = running.ended() => break None,
                    () = &mut time_up => break Some(HookEnding::TimedOut),
                    () = &mut stop => break Some(HookEnding::Cancelled),
                    () = &mut talk, if is_talking => is_talking = false,
                }
            }
        };
        if let Some(ending) = stopped {
            let errors = running.stop(clock).await;
            return HookRun { ending, errors };
        }
        let report = EntryReport::read(&read_all(&mut status, clock).await);
        let errors = running.end(clock).await;
        match report {
            EntryReport::Ended(EntryStatus::Exited(code)) => HookRun {
                ending: HookEnding::Exited { code },
                errors,
            },
            EntryReport::Ended(EntryStatus::Signalled(signal)) => HookRun {
                ending: HookEnding::Signalled { signal },
                errors,
            },
            EntryReport::Started => HookRun {
                ending: HookEnding::Signalled { signal: SIGKILL },
                errors,
            },
            EntryReport::Failed(reason) => not_started(reason),
            EntryReport::NotStarted if errors.is_empty() => {
                not_started("the sandbox ended before it".to_owned())
            }
            EntryReport::NotStarted => not_started(errors),
        }
    }
}

fn status_pipe() -> io::Result<(Receiver, io::PipeWriter)> {
    let (reader, writer) = io::pipe()?;
    Ok((Receiver::from_owned_fd(reader.into())?, writer))
}

/// Gives the program its `input`, and reads what it writes for as long as it does, since a full
/// pipe would stop it.
async fn talk(pipes: ProgramPipes, input: &str) {
    let ProgramPipes {
        input: mut to_program,
        mut output,
    } = pipes;
    let write = async {
        // It fails when the program closes its input unread, which it may.
        let _ = to_program.write_all(input.as_bytes()).await;
        drop(to_program);
    };
    let read = async {
        // A failed read ends the output as its close does.
        let _ = copy(&mut output, &mut sink()).await;
    };
    tokio::join!(write, read);
}
