//! The background jobs of the session on screen, as far as its lines say.

use halter_core::event::{Entry, Line};
use halter_core::job_ending::JobEnding;
use jiff::Timestamp;

/// A background job that the session has started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedJob {
    pub(crate) number: u32,
    pub(crate) command: String,
    pub(crate) ports: Vec<u16>,
    /// When it started. While it runs, this is later by the time in which the machine slept since
    /// then.
    pub(crate) started: Timestamp,
    /// How it ended, or none while it runs.
    pub(crate) end: Option<JobEnd>,
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobEnd {
    pub(crate) ending: JobEnding,
    /// How long it ran, or none when nobody knows.
    pub(crate) ran_ms: Option<u64>,
    /// How much it printed, or none when nobody knows.
    pub(crate) output_bytes: Option<u64>,
}

/// Every job that the session has started, in the order of their numbers, those of the branches
/// that a rewind left too. No job outlives the process that started it, so one from before the
/// session was opened again has ended.
pub(crate) fn listed_jobs(lines: &[Line]) -> Vec<ListedJob> {
    let mut jobs: Vec<ListedJob> = Vec::new();
    for line in lines {
        match &line.entry {
            Entry::JobStarted {
                job,
                command,
                ports,
                ..
            } => jobs.push(ListedJob {
                number: *job,
                command: command.clone(),
                ports: ports.clone(),
                started: line.ts,
                end: None,
            }),
            Entry::JobEnded {
                job,
                ending,
                ran_ms,
                output_bytes,
                ..
            } => {
                if let Some(ended) = jobs.iter_mut().find(|listed| listed.number == *job) {
                    ended.end = Some(JobEnd {
                        ending: ending.clone(),
                        ran_ms: *ran_ms,
                        output_bytes: *output_bytes,
                    });
                }
            }
            Entry::SessionResumed { .. } => {
                for job in &mut jobs {
                    job.end.get_or_insert(JobEnd {
                        ending: JobEnding::CutOff,
                        ran_ms: None,
                        output_bytes: None,
                    });
                }
            }
            _ => {}
        }
    }
    jobs
}

/// The numbers of the jobs that run, in order.
pub(crate) fn running_jobs(lines: &[Line]) -> Vec<u32> {
    let running = listed_jobs(lines).into_iter();
    running
        .filter(|job| job.end.is_none())
        .map(|job| job.number)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// A record with these lines.
    fn lines(entries: Vec<Value>) -> Vec<Line> {
        (0..)
            .zip(entries)
            .map(|(seq, entry)| Line {
                seq,
                parent: None,
                ts: Timestamp::UNIX_EPOCH,
                entry: serde_json::from_value(entry).unwrap(),
            })
            .collect()
    }

    #[test]
    fn a_job_runs_from_its_start_to_its_end_or_the_end_of_its_process() {
        let started = |job: u32| {
            json!({"type": "job_started", "job": job, "call_id": "c", "command": "make",
                "ports": [], "output_file": "outputs/job.txt"})
        };
        let ended = json!({"type": "job_ended", "job": 1, "ending": "stopped_by_model",
            "ran_ms": 1, "output_bytes": 0});
        let resumed = json!({"type": "session_resumed", "bytes_cut": 0, "calls_in_doubt": [],
            "halter": {"version": "0.0.1", "commit": "2", "dirty": false},
            "limits": {"max_turns": 1, "max_seconds": 1, "max_cost_usd": null}});
        let all = lines(vec![
            started(1),
            started(2),
            started(3),
            ended,
            resumed,
            started(4),
        ]);
        assert_eq!(running_jobs(&all[..3]), [1, 2, 3]);
        assert_eq!(running_jobs(&all[..4]), [2, 3]);
        assert_eq!(running_jobs(&all), [4]);
        let ends: Vec<_> = listed_jobs(&all)
            .into_iter()
            .map(|job| (job.number, job.end.map(|end| (end.ending, end.ran_ms))))
            .collect();
        let cut_off = Some((JobEnding::CutOff, None));
        let expected = [
            (1, Some((JobEnding::StoppedByModel, Some(1)))),
            (2, cut_off.clone()),
            (3, cut_off),
            (4, None),
        ];
        assert_eq!(ends, expected);
    }
}
