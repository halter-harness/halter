//! What a new session is sent of the notes the user keeps about its project.

use std::path::Path;

use halter_core::extensions::Extensions;
use halter_core::grant::GrantedValues;
use halter_core::notes::{MOST_NOTE_BYTES_SENT, MOST_NOTES_SENT, NotesToSend};
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::project_notes::ProjectNotes;
use crate::text_log::shown;

/// What line 0 of a new session in `workspace` says it is sent, and a sentence for each thing
/// the user should know about it. A session with no sandbox of Halter's is sent no note, as it
/// is offered no extension of any kind.
pub(crate) fn notes_setup(
    workspace: &Path,
    sandbox: Option<&SessionSandbox>,
) -> (Option<Extensions>, Vec<String>) {
    let granted = granted_values(sandbox);
    // With no home folder for Halter there are no notes, and the session does not need any.
    let Ok(project) = ProjectNotes::new(workspace, granted.clone()) else {
        return (None, Vec::new());
    };
    let notes = match project.read() {
        Ok(notes) => notes,
        Err(error) => {
            return (
                None,
                vec![format!("The session starts without your notes: {error}.")],
            );
        }
    };
    if sandbox.is_none() {
        let off = "Your notes about this project are off, since Halter adds no sandbox here.";
        let warnings = if notes.kept.is_empty() {
            None
        } else {
            Some(off.to_owned())
        };
        return (None, warnings.into_iter().collect());
    }
    let chosen = notes.to_send(workspace, &granted);
    let warnings = left_out_warnings(&chosen);
    let extensions = (!chosen.notes.is_empty()).then(|| Extensions {
        notes: chosen.notes,
        ..Extensions::default()
    });
    (extensions, warnings)
}

/// The values of the credentials a session in `sandbox` was granted. One with no sandbox of
/// Halter's is granted none.
pub(crate) fn granted_values(sandbox: Option<&SessionSandbox>) -> GrantedValues {
    sandbox.map_or_else(GrantedValues::default, SessionSandbox::granted_values)
}

/// A sentence for each reason notes are left out, apart from a missing file, which `/notes` alone
/// shows.
fn left_out_warnings(chosen: &NotesToSend) -> Vec<String> {
    let mut warnings = Vec::new();
    if chosen.with_credential > 0 {
        warnings.push(format!(
            "Notes left out since they hold a credential this session was granted: {}.",
            chosen.with_credential
        ));
    }
    if chosen.past_limit > 0 {
        warnings.push(format!(
            "Older notes left out since a session is sent at most {MOST_NOTES_SENT}, or {} KiB: \
             {}.",
            MOST_NOTE_BYTES_SENT / 1024,
            chosen.past_limit
        ));
    }
    warnings
}

/// Prints `warnings` on standard error before the session starts.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_about_notes(warnings: &[String]) {
    for warning in warnings {
        eprintln!("halter: {}", shown(warning));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_reason_to_leave_notes_out_has_its_sentence_and_a_gone_file_has_none() {
        let mut chosen = NotesToSend {
            out_of_date: 4,
            ..NotesToSend::default()
        };
        assert_eq!(left_out_warnings(&chosen), Vec::<String>::new());
        chosen.with_credential = 2;
        chosen.past_limit = 3;
        assert_eq!(
            left_out_warnings(&chosen),
            [
                "Notes left out since they hold a credential this session was granted: 2.",
                "Older notes left out since a session is sent at most 40, or 8 KiB: 3.",
            ]
        );
    }
}
