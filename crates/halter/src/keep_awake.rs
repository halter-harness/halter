//! Keeps the Mac awake while there is work for it.

use std::process::{Child, Command, Stdio};

/// Keeps this Mac from going to sleep by itself for as long as it is held. The screen may still
/// go dark, and closing the lid still puts it to sleep. On Linux it does nothing.
///
/// Apple's `caffeinate` does it, and it is stopped once this is dropped. It also ends by itself
/// when Halter goes without dropping anything. Work goes on where it can't be started.
#[derive(Debug)]
pub(crate) struct KeepAwake {
    caffeinate: Option<Child>,
}

impl KeepAwake {
    pub(crate) fn begin() -> KeepAwake {
        let this_halter = std::process::id().to_string();
        let words = ["/usr/bin/caffeinate", "-i", "-w", &this_halter];
        KeepAwake::with(words.as_slice(), cfg!(target_os = "macos"))
    }

    /// Runs the program `words` where `is_mac` says that this is a Mac.
    fn with(words: &[&str], is_mac: bool) -> KeepAwake {
        let program = words.split_first().filter(|_| is_mac);
        KeepAwake {
            caffeinate: program.and_then(|(program, arguments)| {
                Command::new(program)
                    .args(arguments)
                    // It has no use for the keys that Halter's own environment may hold.
                    .env_clear()
                    .current_dir("/")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    // A Mac that may go to sleep is no reason to refuse the work.
                    .ok()
            }),
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        if let Some(caffeinate) = &mut self.caffeinate {
            // Either fails only once it has ended, and then nothing is left to stop.
            let _ = caffeinate.kill();
            let _ = caffeinate.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use nix::sys::signal::kill;
    use nix::unistd::Pid;

    use super::*;

    #[test]
    fn the_program_runs_until_it_is_dropped() {
        let awake = KeepAwake::with(&["/bin/sleep", "30"], true);
        let pid = Pid::from_raw(awake.caffeinate.as_ref().unwrap().id().cast_signed());
        assert_eq!(kill(pid, None), Ok(()));
        drop(awake);
        assert_eq!(kill(pid, None), Err(nix::errno::Errno::ESRCH));
    }

    #[test]
    fn nothing_runs_on_linux_and_a_missing_program_stops_no_work() {
        let on_linux = KeepAwake::with(&["/bin/sleep", "30"], false);
        assert!(on_linux.caffeinate.is_none());
        let missing = KeepAwake::with(&["/no/such/program"], true);
        assert!(missing.caffeinate.is_none());
    }
}
