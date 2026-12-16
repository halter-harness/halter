//! Ctrl-C, the terminate signal and, in the terminal UI, the hang-up signal, which Halter
//! treats as a request to cancel.

use std::process;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::signal::unix::{Signal, SignalKind, signal};

use crate::exit::{CANCELLED, print_last_line};

/// Listens for SIGINT and SIGTERM from when it is made until it is dropped.
///
/// While it exists, neither signal stops the process on its own: the caller decides what each
/// one means.
pub(crate) struct Signals {
    interrupt: Signal,
    terminate: Signal,
    // Listened for only by the terminal UI. A run keeps the default, so `nohup halter run`
    // still ignores a hang-up.
    hang_up: Option<Signal>,
    received: u32,
}

// Set while another program has the terminal, such as the pager, which takes Ctrl-C for
// itself. The terminal sends the interrupt to Halter as well, and then it means nothing here.
static INTERRUPT_LEFT_TO_ANOTHER_PROGRAM: AtomicBool = AtomicBool::new(false);

/// Makes Ctrl-C mean nothing to Halter while `left` is true, as while the pager has the
/// terminal. The terminate and hang-up signals still count.
pub(crate) fn leave_interrupt_to_another_program(left: bool) {
    INTERRUPT_LEFT_TO_ANOTHER_PROGRAM.store(left, Ordering::SeqCst);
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
            hang_up: None,
            received: 0,
        })
    }

    /// Starts listening for SIGHUP too, which comes when the terminal's window is closed.
    pub(crate) fn listen_with_hang_up() -> Result<Signals, String> {
        let mut signals = Signals::listen()?;
        let hang_up = signal(SignalKind::hangup())
            .map_err(|error| format!("cannot listen for SIGHUP: {error}"))?;
        signals.hang_up = Some(hang_up);
        Ok(signals)
    }

    /// Waits for the next signal and says what it asks for: the first a cancel, any later one
    /// an exit.
    ///
    /// A Ctrl-C that comes while another program has the terminal is passed over.
    pub(crate) async fn next(&mut self) -> Request {
        loop {
            let hang_up = &mut self.hang_up;
            let hang_up = async move {
                match hang_up {
                    Some(hang_up) => hang_up.recv().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                Some(()) = self.interrupt.recv() => {
                    if INTERRUPT_LEFT_TO_ANOTHER_PROGRAM.load(Ordering::SeqCst) {
                        continue;
                    }
                }
                Some(()) = self.terminate.recv() => {}
                Some(()) = hang_up => {}
                // Both streams end only when the runtime shuts down, when no signal can come.
                else => std::future::pending().await,
            }
            break;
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
pub(crate) fn exit_at_once() -> ! {
    print_last_line("stopped at once; the record ends where the session was");
    process::exit(CANCELLED.into());
}
