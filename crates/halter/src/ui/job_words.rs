//! What the conversation says when a background job starts and when it ends.

use halter_core::event::Entry;
use halter_core::unseen_characters::with_unseen_written_out;

/// What `entry` says of a background job, or none when it is neither the start nor the end of one.
pub(crate) fn job_words(entry: &Entry) -> Option<String> {
    match entry {
        Entry::JobStarted {
            job,
            command,
            ports,
            ..
        } => Some(started(*job, command, ports)),
        Entry::JobEnded {
            job,
            ending,
            ran_ms,
            ..
        } => {
            let words = with_unseen_written_out(&ending.words(*ran_ms));
            Some(format!("Job {job} {words}."))
        }
        _ => None,
    }
}

/// What the start of a background job says: its number, the addresses it serves and the first line
/// of its command.
fn started(job: u32, command: &str, ports: &[u16]) -> String {
    let mut lines = command.trim().lines();
    let first = with_unseen_written_out(lines.next().unwrap_or_default());
    let cut = if lines.next().is_some() { " …" } else { "" };
    let addresses: Vec<String> = ports
        .iter()
        .map(|port| format!("http://localhost:{port}"))
        .collect();
    let at = match addresses.as_slice() {
        [] => String::new(),
        addresses => format!(" at {}", addresses.join(" and ")),
    };
    format!("Started job {job}{at}: {first}{cut}")
}

#[cfg(test)]
mod tests {
    use halter_core::job_ending::JobEnding;

    use super::*;

    #[test]
    fn a_start_names_the_job_its_addresses_and_the_first_line_of_its_command() {
        for (command, ports, words) in [
            ("make test\n", [].as_slice(), "Started job 1: make test"),
            (
                "cd web\nnpm run dev",
                &[5173, 6006],
                "Started job 1 at http://localhost:5173 and http://localhost:6006: cd web …",
            ),
            ("a\u{1b}[2J", &[], "Started job 1: a\\u{1b}[2J"),
        ] {
            assert_eq!(started(1, command, ports), words);
        }
    }

    #[test]
    fn an_end_says_how_it_ended_with_nothing_that_moves_the_cursor() {
        let entry = Entry::JobEnded {
            job: 1,
            ending: JobEnding::FailedToStart {
                reason: "no folder a\u{1b}[2J".to_owned(),
            },
            ran_ms: None,
            output_bytes: None,
            network: None,
            workspace_after: None,
        };
        assert_eq!(
            job_words(&entry).unwrap(),
            "Job 1 could not start: no folder a\\u{1b}[2J."
        );
    }
}
