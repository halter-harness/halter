//! Drives a session: starts it on an async runtime, prints its events until the prompt ends,
//! passes signals on as cancels, and reports how the prompt ended.

use std::io;

use halter_core::event::Line;
use halter_core::session::{Command, SessionError, SessionHandle};

use crate::exit::Outcome;
use crate::keep_awake::KeepAwake;
use crate::output::{OutputForm, Printer};
use crate::signals::{Request, Signals, exit_at_once};

/// Starts a session with `start` and drives it until its prompt ends. `earlier` holds the
/// lines the record had before, so the plain log's meter counts from the session's start.
///
/// Signals are listened for before the session starts, so none goes unheard.
pub(crate) fn run_session(
    start: impl FnOnce() -> Result<SessionHandle, SessionError>,
    form: OutputForm,
    earlier: Vec<Line>,
) -> Outcome {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            return Outcome::CannotRun(format!("cannot start the async runtime: {error}"));
        }
    };
    let outcome = runtime.block_on(async move {
        let signals = match Signals::listen() {
            Ok(signals) => signals,
            Err(problem) => return Outcome::CannotRun(problem),
        };
        match start() {
            Ok(handle) => {
                let _awake = KeepAwake::begin();
                drive(
                    handle,
                    signals,
                    Printer::new(form, tokio::io::stdout(), earlier),
                )
                .await
            }
            Err(error) => error.into(),
        }
    });
    // A write to standard output that nobody reads never returns, and a normal shutdown would
    // wait for it. The prompt has ended, so nothing is left to wait for.
    runtime.shutdown_background();
    outcome
}

/// Prints every event to standard output, then waits for the prompt to end.
///
/// The first signal cancels the prompt, and the second exits at once. When standard output
/// fails, as when its reader goes away in `halter run ... | head`, printing stops and the
/// prompt is cancelled, so it still ends with a complete record. A signal that comes while a
/// write is stuck, as when nobody reads the pipe, also stops printing: the session waits for
/// each event to be taken, so it could not see the cancel otherwise.
async fn drive(
    mut handle: SessionHandle,
    mut signals: Signals,
    mut printer: Printer<tokio::io::Stdout>,
) -> Outcome {
    let mut printing = true;
    loop {
        let event = tokio::select! {
            request = signals.next() => {
                act_on(request, &handle).await;
                continue;
            }
            event = handle.events.recv() => event,
        };
        let Some(event) = event else { break };
        if !printing {
            continue;
        }
        tokio::select! {
            result = printer.print(&event) => {
                if let Err(error) = result {
                    printing = false;
                    report_output_failure(&error);
                    cancel(&handle).await;
                }
            }
            request = signals.next() => {
                printing = false;
                act_on(request, &handle).await;
            }
        }
    }
    match handle.finish().await {
        Ok(end) => Outcome::Ended(end),
        Err(error) => error.into(),
    }
}

async fn act_on(request: Request, handle: &SessionHandle) {
    match request {
        Request::Cancel => cancel(handle).await,
        Request::ExitAtOnce => exit_at_once(),
    }
}

async fn cancel(handle: &SessionHandle) {
    // The send fails only once the session has ended, when there is nothing to cancel.
    let _ = handle.commands.send(Command::Cancel).await;
}

#[expect(
    clippy::print_stderr,
    reason = "standard output has failed, so the reason goes to the terminal"
)]
fn report_output_failure(error: &io::Error) {
    // A reader that went away is the normal end of `| head`, which needs no message.
    if error.kind() != io::ErrorKind::BrokenPipe {
        eprintln!("halter: standard output failed, so the prompt is cancelled: {error}");
    }
}
