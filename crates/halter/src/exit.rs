//! How a command ended, as an exit status and the one last line on standard error.

use std::io::{self, Write};

use halter_core::event::EndReason;
use halter_core::record::RecordError;
use halter_core::session::SessionError;

use crate::text_log::shown;

/// The prompt ended as completed.
const COMPLETED: u8 = 0;

/// The prompt ended early, at a cap or because the model stopped short.
const ENDED_EARLY: u8 = 1;

/// The command could not run: flags, profile, key, a session in use or nothing to resume.
const CANNOT_RUN: u8 = 2;

/// The model provider still failed after the retries.
const MODEL_FAILED: u8 = 3;

/// The record could not be read or written.
const RECORD_FAILED: u8 = 4;

/// A gated call waits for a person's decision, which `halter resume` carries.
const WAITING: u8 = 5;

/// A state the code says cannot happen, the same status a Rust panic exits with.
const BUG: u8 = 101;

/// The prompt was cancelled, the status a shell gives a process stopped by Ctrl-C.
pub(crate) const CANCELLED: u8 = 130;

/// Writes Halter's last line to standard error.
///
/// A terminal that has gone, as after a hang-up, cannot show the line, so a failed write is
/// ignored rather than turned into a panic.
pub(crate) fn print_last_line(line: &str) {
    let _ = writeln!(io::stderr(), "halter: {line}");
}

/// How a command ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The prompt ran and ended for this reason.
    Ended(EndReason),
    /// The command could not start or carry on a session, for the reason given.
    CannotRun(String),
    /// The record could not be read or written.
    RecordFailed(String),
    /// Halter reached a state it says cannot happen.
    Bug(String),
    /// A command that runs no prompt printed what was asked, summed up in the line given.
    Shown(String),
    /// A gated call waits for a decision, and the prompt has not ended.
    Waiting {
        /// The call the question is about.
        call_id: String,
        /// What the gate found, in plain words that follow "it".
        finding: String,
    },
}

impl Outcome {
    /// The exit status and the last line on standard error, without its `halter: ` start.
    ///
    /// The line for an ended prompt has a fixed form, such as
    /// `prompt ended: model_error (rate_limited)`, because a caller sorts failed runs by it.
    pub(crate) fn status_and_last_line(&self) -> (u8, String) {
        match self {
            Outcome::Ended(end) => (status_for(end), format!("prompt ended: {}", end_text(end))),
            Outcome::CannotRun(problem) => (CANNOT_RUN, problem.clone()),
            Outcome::RecordFailed(problem) => (RECORD_FAILED, problem.clone()),
            Outcome::Bug(problem) => (BUG, format!("a bug in Halter: {problem}")),
            Outcome::Shown(summary) => (COMPLETED, summary.clone()),
            Outcome::Waiting { call_id, finding } => {
                // Both come from what the model wrote, so they are escaped before they reach
                // the terminal.
                let (call_id, finding) = (shown(call_id), shown(finding));
                (
                    WAITING,
                    format!(
                        "call {call_id} waits for a decision: it {finding}; resume the session \
                         with --allow {call_id} or --refuse {call_id}"
                    ),
                )
            }
        }
    }
}

impl From<SessionError> for Outcome {
    fn from(error: SessionError) -> Outcome {
        let text = error.to_string();
        match error {
            SessionError::Workspace { .. }
            | SessionError::Manifest(_)
            | SessionError::NothingToResume { .. }
            | SessionError::PromptUnfinished { .. }
            | SessionError::NoPrompt
            | SessionError::WasInspection
            | SessionError::InspectorNotStarted { .. } => Outcome::CannotRun(text),
            // The call ids in it come from what the model wrote.
            SessionError::DecisionDoesNotFit { .. } => Outcome::CannotRun(shown(&text)),
            SessionError::WaitingForDecision { call_id, finding } => {
                Outcome::Waiting { call_id, finding }
            }
            SessionError::RecordDoesNotFit { .. } => Outcome::RecordFailed(text),
            SessionError::Record(record) => record.into(),
            SessionError::Context(_)
            | SessionError::Stopped
            | SessionError::NoSandbox
            | SessionError::NoReviewer => Outcome::Bug(text),
        }
    }
}

impl From<RecordError> for Outcome {
    fn from(error: RecordError) -> Outcome {
        let text = error.to_string();
        match error {
            RecordError::BadSessionId(_)
            | RecordError::AlreadyExists { .. }
            | RecordError::NotFound { .. }
            | RecordError::NotStarted { .. }
            | RecordError::InUse { .. } => Outcome::CannotRun(text),
            RecordError::Io { .. }
            | RecordError::Unwritable { .. }
            | RecordError::Stopped { .. }
            | RecordError::Damaged { .. }
            | RecordError::UnknownField { .. }
            | RecordError::OtherFormat { .. } => Outcome::RecordFailed(text),
        }
    }
}

fn status_for(end: &EndReason) -> u8 {
    match end {
        EndReason::Completed => COMPLETED,
        EndReason::TurnCap
        | EndReason::TimeCap
        | EndReason::CostCap
        | EndReason::CostUnknown
        | EndReason::Refused
        | EndReason::OutputLimit
        | EndReason::NoUsableReply
        | EndReason::ContextFull { .. }
        | EndReason::CheckFailed
        | EndReason::CheckNotRun => ENDED_EARLY,
        EndReason::Cancelled => CANCELLED,
        EndReason::ModelError { .. } => MODEL_FAILED,
    }
}

/// The end reason by the names the record uses, with a model failure's kind in brackets.
fn end_text(end: &EndReason) -> String {
    // The record's own names, so the line and the record never disagree.
    let value = serde_json::to_value(end)
        .expect("an end reason holds no map, so it always converts to JSON");
    let reason = value["reason"].as_str().unwrap_or("unknown");
    match value["failure"]["kind"].as_str() {
        Some(kind) => format!("{reason} ({kind})"),
        None => reason.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use halter_core::model::ModelFailure;

    use super::*;

    #[test]
    fn a_waiting_call_is_named_with_its_control_characters_escaped() {
        let waiting: Outcome = SessionError::WaitingForDecision {
            call_id: "call_\u{1b}]0;x\u{7}".to_owned(),
            finding: "would delete cloud resources (`aws s3 rb \u{1b}[2J`)".to_owned(),
        }
        .into();
        let (status, line) = waiting.status_and_last_line();
        assert_eq!(status, 5);
        assert!(!line.contains('\u{1b}'), "{line}");
        assert!(line.starts_with("call call_"), "{line}");
        let wrong: Outcome = SessionError::DecisionDoesNotFit {
            problem: "the question waits on call call_1, not \u{1b}[2J".to_owned(),
        }
        .into();
        assert!(!wrong.status_and_last_line().1.contains('\u{1b}'));
    }

    #[test]
    fn a_model_error_names_its_failure_in_brackets() {
        let end = EndReason::ModelError {
            failure: ModelFailure::RateLimited {
                retry_after_ms: Some(1000),
            },
        };
        assert_eq!(
            Outcome::Ended(end).status_and_last_line(),
            (3, "prompt ended: model_error (rate_limited)".to_owned())
        );
    }

    #[test]
    fn each_end_reason_has_its_status() {
        let cases = [
            (EndReason::Completed, 0, "completed"),
            (EndReason::TurnCap, 1, "turn_cap"),
            (EndReason::TimeCap, 1, "time_cap"),
            (EndReason::CostCap, 1, "cost_cap"),
            (EndReason::CostUnknown, 1, "cost_unknown"),
            (EndReason::Refused, 1, "refused"),
            (EndReason::OutputLimit, 1, "output_limit"),
            (EndReason::NoUsableReply, 1, "no_usable_reply"),
            (EndReason::ContextFull { largest: None }, 1, "context_full"),
            (EndReason::CheckFailed, 1, "check_failed"),
            (EndReason::CheckNotRun, 1, "check_not_run"),
            (EndReason::Cancelled, 130, "cancelled"),
        ];
        for (end, status, name) in cases {
            assert_eq!(
                Outcome::Ended(end).status_and_last_line(),
                (status, format!("prompt ended: {name}"))
            );
        }
    }

    #[test]
    fn a_session_in_use_cannot_run_and_a_damaged_record_failed() {
        let in_use = SessionError::Record(RecordError::InUse {
            folder: "/tmp/sessions/example".into(),
        });
        let damaged = SessionError::Record(RecordError::Damaged {
            path: "/tmp/sessions/example/record.jsonl".into(),
            line: 3,
            problem: "made up".to_owned(),
        });
        assert_eq!(Outcome::from(in_use).status_and_last_line().0, 2);
        assert_eq!(Outcome::from(damaged).status_and_last_line().0, 4);
        assert_eq!(
            Outcome::from(SessionError::Stopped)
                .status_and_last_line()
                .0,
            101
        );
    }
}
