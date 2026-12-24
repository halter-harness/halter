//! Which background jobs run, as far as the lines of the session on screen say.

use halter_core::event::{Entry, Line};

/// The numbers of the jobs that have started and not ended, in order. No job outlives the process
/// that started it, so none from before the session was opened again counts.
pub(crate) fn running_jobs(lines: &[Line]) -> Vec<u32> {
    let mut running = Vec::new();
    for line in lines {
        match &line.entry {
            Entry::JobStarted { job, .. } => running.push(*job),
            Entry::JobEnded { job, .. } => running.retain(|running| running != job),
            Entry::SessionResumed { .. } => running.clear(),
            _ => {}
        }
    }
    running
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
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
    }
}
