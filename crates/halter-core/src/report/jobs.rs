//! The background jobs of a session, and which of them the user should look at.

use std::collections::{BTreeMap, BTreeSet};

use crate::event::{Entry, Line};
use crate::job_ending::JobEnding;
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

/// The jobs that did not end well, when their command was not started again after that. One that
/// failed on a branch that a rewind left is not in it, unless nobody can tell how far it got.
pub(super) fn jobs_to_look_at(lines: &[Line], path: &[&Line]) -> Vec<NeedsALook> {
    let on_path: BTreeSet<u64> = path.iter().map(|line| line.seq).collect();
    let mut last_runs = BTreeMap::new();
    for job in reported_jobs(lines) {
        let is_unknown = job.ending == Some(JobEnding::CutOff);
        if is_unknown || on_path.contains(&job.seq) {
            last_runs.insert(job.command.clone(), job);
        }
    }
    let to_look_at = last_runs.into_values().filter_map(|job| {
        let ending = job.ending.filter(needs_a_look)?;
        Some(NeedsALook::JobEnded {
            seq: job.seq,
            job: job.job,
            command: job.command,
            ending,
            ran_ms: job.ran_ms,
        })
    });
    to_look_at.collect()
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
