//! The background jobs of a session, and which of them the user should look at.

use std::collections::BTreeSet;

use crate::command_result::CommandVerdict;
use crate::event::{Entry, Line};
use crate::job_ending::JobEnding;
use crate::job_result::job_result;
use crate::report::NeedsALook;

/// A background job of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedJob {
    /// The line that starts it.
    pub seq: u64,
    /// Its number.
    pub job: u32,
    /// The command.
    pub command: String,
    /// The ports it serves.
    pub ports: Vec<u16>,
    /// How it ended, or none when nothing says so: it still runs, or Halter was stopped with it.
    pub ending: Option<JobEnding>,
    /// How long it ran, or none when that isn't known.
    pub ran_ms: Option<u64>,
}

/// Every job of `lines`, in the order of their starts. One on a branch that a rewind left is here
/// too, since it ran.
pub(super) fn reported_jobs(lines: &[Line]) -> Vec<ReportedJob> {
    let mut jobs: Vec<ReportedJob> = Vec::new();
    for line in lines {
        match &line.entry {
            Entry::JobStarted {
                job,
                command,
                ports,
                ..
            } => jobs.push(ReportedJob {
                seq: line.seq,
                job: *job,
                command: command.clone(),
                ports: ports.clone(),
                ending: None,
                ran_ms: None,
            }),
            Entry::JobEnded {
                job,
                ending,
                ran_ms,
                ..
            } => {
                if let Some(ended) = jobs.iter_mut().find(|listed| listed.job == *job) {
                    ended.ending = Some(ending.clone());
                    ended.ran_ms = *ran_ms;
                }
            }
            _ => {}
        }
    }
    jobs
}

/// The runs of commands as jobs, each with the line that starts it, the command and what to say of
/// it, if anything. One on a branch that a rewind left is not in it, unless nobody can tell how far
/// it got.
pub(super) fn runs_as_jobs(
    lines: &[Line],
    on_path: &BTreeSet<u64>,
) -> impl Iterator<Item = (u64, String, Option<NeedsALook>)> {
    let runs = reported_jobs(lines)
        .into_iter()
        .filter(|job| job.ending == Some(JobEnding::CutOff) || on_path.contains(&job.seq));
    runs.map(move |job| {
        let result = match job.ending {
            Some(JobEnding::Exited {
                exit_code: Some(code),
                ..
            }) => job_result(lines, job.job, code),
            _ => None,
        };
        let tests_failed = result.is_some_and(|result| result.verdict == CommandVerdict::Failed);
        let ending = job
            .ending
            .filter(|ending| tests_failed || needs_a_look(ending));
        let look = ending.map(|ending| NeedsALook::JobEnded {
            seq: job.seq,
            job: job.job,
            command: job.command.clone(),
            ending,
            ran_ms: job.ran_ms,
            result,
        });
        (job.seq, job.command, look)
    })
}

/// Whether the user should look at a job that ended like this. One that somebody stopped, or that
/// ended with its session, did what was asked of it.
fn needs_a_look(ending: &JobEnding) -> bool {
    match ending {
        JobEnding::Exited { exit_code, .. } => *exit_code != Some(0),
        JobEnding::DiskLimit
        | JobEnding::ClosedFileOpened { .. }
        | JobEnding::PausedJobMoved { .. }
        | JobEnding::FailedToStart { .. }
        | JobEnding::CutOff => true,
        JobEnding::StoppedByModel
        | JobEnding::StoppedByUser
        | JobEnding::SessionClosed
        | JobEnding::Rewound => false,
    }
}
