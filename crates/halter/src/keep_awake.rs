//! Keeps the Mac awake while there is work for it.

use std::process::{Child, Command, Stdio};

use halter_core::event::Entry;
use halter_core::session::Event;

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

/// Keeps the Mac awake while a session that stays open works on a prompt or has its work
/// inspected, and lets it sleep while a question waits for the user.
#[derive(Debug, Default)]
pub(crate) struct AwakeAtWork {
    awake: Option<KeepAwake>,
}

impl AwakeAtWork {
    /// Takes in what the session did.
    pub(crate) fn hears(&mut self, event: &Event) {
        let line = match event {
            Event::Recorded(line) => line,
            Event::InspectionDone(_) => {
                self.awake = None;
                return;
            }
            _ => return,
        };
        let works = matches!(
            line.entry,
            Entry::PromptStarted { .. }
                | Entry::UserMessage { .. }
                | Entry::TurnStarted { .. }
                | Entry::ToolCallStarted { .. }
                | Entry::ApprovalDecided { .. }
                | Entry::HelperStarted { .. }
        );
        let waits = matches!(
            line.entry,
            Entry::ApprovalRequested { .. } | Entry::PromptEnded { .. }
        );
        if works {
            self.awake.get_or_insert_with(KeepAwake::begin);
        } else if waits {
            self.awake = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use nix::sys::signal::kill;
    use nix::unistd::Pid;

    use halter_core::event::EndReason;
    use halter_core::session::InspectionEnd;

    use super::*;
    use crate::ui::sample::{inspection, line, prompt_ended, prompt_started, turn_started};

    #[test]
    fn the_program_runs_until_it_is_dropped() {
        let awake = KeepAwake::with(&["/usr/bin/tail", "-f", "/dev/null"], true);
        let pid = Pid::from_raw(awake.caffeinate.as_ref().unwrap().id().cast_signed());
        assert_eq!(kill(pid, None), Ok(()));
        drop(awake);
        assert_eq!(kill(pid, None), Err(nix::errno::Errno::ESRCH));
    }

    #[test]
    fn nothing_runs_on_linux_and_a_missing_program_stops_no_work() {
        let on_linux = KeepAwake::with(&["/usr/bin/tail", "-f", "/dev/null"], false);
        assert!(on_linux.caffeinate.is_none());
        let missing = KeepAwake::with(&["/no/such/program"], true);
        assert!(missing.caffeinate.is_none());
    }

    #[test]
    fn a_session_is_at_work_from_a_prompt_to_its_end_but_for_the_time_a_question_waits() {
        let requested = || {
            let command = serde_json::json!({
                "call_id": "call_7",
                "input_sha256": "a".repeat(64),
                "question": {"kind": "tool_call", "name": "deploy", "findings": []},
            });
            line(3, "00:03.000", "approval_requested", command)
        };
        let decided = || {
            let fields = serde_json::json!({
                "call_id": "call_7", "decision": "refused", "decided_by": "cancel",
                "waited_ms": 4000
            });
            line(4, "00:04.000", "approval_decided", fields)
        };
        let mut session = AwakeAtWork::default();
        let mut is_awake = |event: &Event| {
            session.hears(event);
            session.awake.is_some()
        };
        assert!(is_awake(&prompt_started(1, "00:01.000", "Deploy.")));
        assert!(!is_awake(&requested()));
        assert!(is_awake(&decided()));
        assert!(!is_awake(&prompt_ended(5, "00:05.000")));
        // An inspection comes after the prompt whose work it tries.
        for line in inspection(6, "completed", &serde_json::json!([])) {
            assert!(is_awake(&line));
        }
        let end = InspectionEnd::Stopped {
            end: EndReason::Cancelled,
        };
        assert!(!is_awake(&Event::InspectionDone(end)));
        // A prompt that was cut off goes on with its next turn.
        assert!(is_awake(&turn_started(6, "00:06.000")));
    }
}
