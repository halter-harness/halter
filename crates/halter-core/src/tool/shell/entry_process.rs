//! Starts one of the halter binary's hidden modes that is asked things over its standard input
//! and answers on its standard output.

use std::process::Stdio;
use std::sync::PoisonError;

use tokio::process::{Child, Command};

use super::{Group, STARTING, Watchdog, group_of};

/// A hidden mode that has started and waits for its first request.
pub(super) struct EntryProcess {
    /// The process, with its input, output and error output on pipes.
    pub(super) child: Child,
    /// Its process group, which is killed when this is dropped. Its watchdog ends the mode if
    /// Halter dies, so a later Halter never races a write that is still going on.
    pub(super) group: Group,
}

impl EntryProcess {
    /// Starts `program`, a command that runs the mode, with an empty environment. Fails with
    /// the reason, and with nothing left running, when it or its watchdog cannot start.
    pub(super) fn start(program: &mut Command) -> Result<EntryProcess, String> {
        program
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Keeps a Ctrl-C in the terminal from reaching the sandbox, as with a command.
            .process_group(0)
            .kill_on_drop(true);
        let spawned = {
            // The lock guards no data, so one a panicking thread left poisoned is still sound.
            let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
            program.spawn()
        };
        let child = spawned.map_err(|error| format!("cannot start the sandbox: {error}"))?;
        let mut group = Group {
            command: group_of(&child),
            watchdog: None,
        };
        match Watchdog::start(group.command) {
            Ok(watchdog) => group.watchdog = Some(watchdog),
            Err(error) => {
                // The mode is still waiting for its first request, so nothing has been done.
                group.kill();
                return Err(format!("its watchdog could not start: {error}"));
            }
        }
        Ok(EntryProcess { child, group })
    }
}
