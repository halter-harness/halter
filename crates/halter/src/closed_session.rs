//! Tidying up after a session that has closed.

use std::path::Path;

use halter_core::record::{RecordError, read_lines};
use halter_core::session_list::cut_off;

use crate::os_sandbox::remove_session_temp;

/// Removes the temporary folder of the session `session_id`, which has closed, unless a prompt
/// of it is still cut off. That prompt's commands may need the files they left there.
pub(crate) fn tidy_closed_session(sessions_dir: &Path, session_id: &str) {
    if !left_cut_off(sessions_dir, session_id) {
        remove_session_temp(sessions_dir, session_id);
    }
}

/// Whether the session closed with a prompt still cut off. A record that can't be read may hold
/// one, but a session that never got as far as its first line does not.
fn left_cut_off(sessions_dir: &Path, session_id: &str) -> bool {
    match read_lines(sessions_dir, session_id) {
        Ok(lines) => cut_off(&lines),
        Err(error) => !matches!(
            error,
            RecordError::NotFound { .. } | RecordError::NotStarted { .. }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::left_cut_off;

    #[test]
    fn a_session_that_never_started_was_not_cut_off_and_a_damaged_one_may_be() {
        let sessions =
            std::env::temp_dir().join(format!("halter-left-cut-off-{}", std::process::id()));
        for id in ["empty", "damaged"] {
            std::fs::create_dir_all(sessions.join(id)).unwrap();
        }
        std::fs::write(sessions.join("empty/record.jsonl"), "").unwrap();
        std::fs::write(sessions.join("damaged/record.jsonl"), "{}\n").unwrap();

        let left = ["missing", "empty", "damaged"].map(|id| left_cut_off(&sessions, id));

        std::fs::remove_dir_all(&sessions).unwrap();
        assert_eq!(left, [false, false, true]);
    }
}
