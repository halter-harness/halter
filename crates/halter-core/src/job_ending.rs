//! How a background job ended, as the record holds it and as the user reads it.

use nix::sys::signal::Signal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::duration_words::duration;

/// How a background job ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "ending", rename_all = "snake_case")]
pub enum JobEnding {
    /// Its command ended by itself. With neither an exit code nor a signal, nobody can tell how.
    Exited {
        /// The command's exit code, or none when a signal ended it.
        exit_code: Option<i32>,
        /// The number of the signal that ended it.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "i32")]
        signal: Option<i32>,
    },
    /// The model stopped it.
    StoppedByModel,
    /// The user stopped it.
    StoppedByUser,
    /// The session was closed.
    SessionClosed,
    /// The user rewound the session.
    Rewound,
    /// The disk was nearly full.
    DiskLimit,
    /// A file that its sandbox keeps closed was replaced by a new one, which the sandbox could not
    /// close.
    ClosedFileOpened {
        /// The file.
        path: String,
    },
    /// Something moved in another job, which was paused while this one started. A file that this
    /// one uses may have changed, so it was stopped.
    PausedJobMoved {
        /// The number of the other job.
        paused_job: u32,
    },
    /// It could not be started, so nothing of the command ran.
    FailedToStart {
        /// Why not.
        reason: String,
    },
    /// Halter stopped while it ran, so it was stopped too. A later process wrote its end.
    CutOff,
}

impl JobEnding {
    /// Whether the job ended without anybody asking for it.
    pub fn is_by_itself(&self) -> bool {
        match self {
            JobEnding::Exited { .. }
            | JobEnding::DiskLimit
            | JobEnding::ClosedFileOpened { .. }
            | JobEnding::PausedJobMoved { .. }
            | JobEnding::FailedToStart { .. } => true,
            JobEnding::StoppedByModel
            | JobEnding::StoppedByUser
            | JobEnding::SessionClosed
            | JobEnding::Rewound
            | JobEnding::CutOff => false,
        }
    }

    /// How the job ended in words that follow its number, such as `ended after 3m 12s with exit
    /// code 1`.
    ///
    /// `ran_ms` is how long it ran, or none when nobody knows. A path or a reason is written as it
    /// is, so whoever shows the words makes them safe for the screen.
    pub fn words(&self, ran_ms: Option<u64>) -> String {
        let after = ran_ms.map_or_else(String::new, |ran_ms| {
            format!(" after {}", duration(ran_ms / 1000))
        });
        match self {
            JobEnding::Exited {
                exit_code: Some(code),
                ..
            } => format!("ended{after} with exit code {code}"),
            JobEnding::Exited {
                signal: Some(number),
                ..
            } => match Signal::try_from(*number) {
                Ok(signal) => format!("was ended by signal {}{after}", signal.as_str()),
                Err(_) => format!("was ended by signal {number}{after}"),
            },
            JobEnding::Exited { .. } => format!("ended{after}, and its exit code is not known"),
            JobEnding::StoppedByModel => format!("was stopped by the model{after}"),
            JobEnding::StoppedByUser => format!("was stopped by the user{after}"),
            JobEnding::SessionClosed => format!("was stopped with the session{after}"),
            JobEnding::Rewound => format!("was stopped by a rewind{after}"),
            JobEnding::DiskLimit => {
                format!("was stopped{after} because the disk is nearly full")
            }
            JobEnding::ClosedFileOpened { path } => format!(
                "was stopped{after} because {path} is a new file now, which its sandbox could not \
                 keep closed"
            ),
            JobEnding::PausedJobMoved { paused_job } => format!(
                "was stopped{after} because job {paused_job} was paused for its start and moved all the \
                 same, so a file that it uses may have changed"
            ),
            JobEnding::FailedToStart { reason } => format!("could not start: {reason}"),
            JobEnding::CutOff => "was cut off when Halter stopped".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_ending_says_what_ended_the_job_and_when() {
        let exited = |exit_code, signal| JobEnding::Exited { exit_code, signal };
        let opened = JobEnding::ClosedFileOpened {
            path: ".env".to_owned(),
        };
        for (ending, words) in [
            (exited(Some(1), None), "ended after 3m 12s with exit code 1"),
            (
                exited(None, Some(9)),
                "was ended by signal SIGKILL after 3m 12s",
            ),
            (
                exited(None, Some(64)),
                "was ended by signal 64 after 3m 12s",
            ),
            (
                exited(None, None),
                "ended after 3m 12s, and its exit code is not known",
            ),
            (
                JobEnding::StoppedByModel,
                "was stopped by the model after 3m 12s",
            ),
            (
                JobEnding::StoppedByUser,
                "was stopped by the user after 3m 12s",
            ),
            (
                JobEnding::SessionClosed,
                "was stopped with the session after 3m 12s",
            ),
            (JobEnding::Rewound, "was stopped by a rewind after 3m 12s"),
            (
                JobEnding::DiskLimit,
                "was stopped after 3m 12s because the disk is nearly full",
            ),
            (
                opened,
                "was stopped after 3m 12s because .env is a new file now, which its sandbox could \
                 not keep closed",
            ),
            (
                JobEnding::PausedJobMoved { paused_job: 1 },
                "was stopped after 3m 12s because job 1 was paused for its start and moved all the \
                 same, so a file that it uses may have changed",
            ),
        ] {
            assert_eq!(ending.words(Some(192_900)), words);
        }
    }

    #[test]
    fn a_job_that_never_ran_or_was_cut_off_names_no_time() {
        let reason = "no such folder".to_owned();
        for (ending, words) in [
            (
                JobEnding::FailedToStart { reason },
                "could not start: no such folder",
            ),
            (JobEnding::CutOff, "was cut off when Halter stopped"),
            (JobEnding::StoppedByModel, "was stopped by the model"),
        ] {
            assert_eq!(ending.words(None), words);
        }
    }
    #[test]
    fn only_a_stop_that_somebody_asked_for_is_no_end_by_itself() {
        let by_itself = [
            JobEnding::Exited {
                exit_code: Some(0),
                signal: None,
            },
            JobEnding::DiskLimit,
            JobEnding::ClosedFileOpened {
                path: ".env".to_owned(),
            },
            JobEnding::PausedJobMoved { paused_job: 1 },
            JobEnding::FailedToStart {
                reason: "no bash".to_owned(),
            },
        ];
        assert!(by_itself.iter().all(JobEnding::is_by_itself));
        let asked_for = [
            JobEnding::StoppedByModel,
            JobEnding::StoppedByUser,
            JobEnding::SessionClosed,
            JobEnding::Rewound,
            JobEnding::CutOff,
        ];
        assert!(!asked_for.iter().any(JobEnding::is_by_itself));
    }
}
