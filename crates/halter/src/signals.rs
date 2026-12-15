//! Ctrl-C and the terminate signal, which a run treats as a request to cancel.

use std::process;

use tokio::signal::unix::{Signal, SignalKind, signal};

use crate::exit::CANCELLED;

/// Listens for SIGINT and SIGTERM from when it is made until it is dropped.
///
/// While it exists, neither signal stops the process on its own: the caller decides what each
/// one means.
pub(crate) struct Signals {
    interrupt: Signal,
    terminate: Signal,
    received: u32,
}

/// What a signal asks for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Request {
    /// End the prompt as cancelled, with a complete record.
    Cancel,
    /// Exit now. This is the second signal, so the person does not want to wait.
    ExitAtOnce,
}

impl Signals {
    /// Starts listening. Made before the session starts, so no signal goes unheard.
    pub(crate) fn listen() -> Result<Signals, String> {
        let listen_problem =
            |error: std::io::Error| format!("cannot listen for Ctrl-C and SIGTERM: {error}");
        Ok(Signals {
            interrupt: signal(SignalKind::interrupt()).map_err(listen_problem)?,
            terminate: signal(SignalKind::terminate()).map_err(listen_problem)?,
            received: 0,
        })
    }

    /// Waits for the next signal and says what it asks for: the first a cancel, any later one
    /// an exit.
    pub(crate) async fn next(&mut self) -> Request {
        tokio::select! {
            Some(()) = self.interrupt.recv() => {}
            Some(()) = self.terminate.recv() => {}
            // Both streams end only when the runtime shuts down, when no signal can come.
            else => std::future::pending().await,
        }
        self.received += 1;
        if self.received == 1 {
            Request::Cancel
        } else {
            Request::ExitAtOnce
        }
    }
}

/// Exits with the status of a cancel, leaving the record where the session was, as after a
/// crash. Each command's watchdog stops its process group once this process has gone.
#[expect(
    clippy::print_stderr,
    reason = "the command writes its last line straight to the terminal"
)]
pub(crate) fn exit_at_once() -> ! {
    eprintln!("halter: stopped at once; the record ends where the session was");
    process::exit(CANCELLED.into());
}
