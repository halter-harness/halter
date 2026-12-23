//! `halter notes`: prints the user's notes about the project in a folder.

use std::fmt::Write as _;
use std::io::{self, Write};
use std::iter;
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::grant::GrantedValues;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::exit::Outcome;
use crate::project_notes::{ListedNote, ProjectNotes, Standing};
use crate::text_log::shown;
use crate::ui::note_words::{group_words, origin_words, unsent_words};

/// Prints the notes of the project in `workspace` to standard output, the ones that wait for a
/// yes first.
pub(crate) fn notes(workspace: &Path) -> Outcome {
    let listed = workspace
        .canonicalize()
        .map_err(|error| format!("cannot use the workspace {}: {error}", workspace.display()))
        .and_then(|workspace| ProjectNotes::new(&workspace, GrantedValues::default()))
        .and_then(|notes| notes.list());
    let notes = match listed {
        Ok(notes) => notes,
        Err(problem) => return Outcome::CannotRun(shown(&problem)),
    };
    let text = notes_text(&notes, SystemClock.now(), &TimeZone::system());
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => Outcome::Shown(summary(&notes)),
        Err(error) => Outcome::CannotRun(format!("cannot write to standard output: {error}")),
    }
}

/// The notes as text, under a heading for the ones that wait and one for the kept ones.
fn notes_text(notes: &[ListedNote], now: Timestamp, time_zone: &TimeZone) -> String {
    let mut text = String::new();
    let mut under = "";
    for listed in notes {
        let heading = group_words(&listed.standing);
        if under != heading {
            let before = if under.is_empty() { "" } else { "\n" };
            under = heading;
            // Writing to a string never fails.
            let _ = writeln!(text, "{before}{heading}\n");
        }
        let _ = writeln!(text, "- {}", listed.note.text.as_str());
        let unsent = unsent_words(&listed.standing);
        for words in iter::once(origin_words(listed, now, time_zone)).chain(unsent) {
            let _ = writeln!(text, "  {words}");
        }
    }
    text
}

/// How many notes there are, and where to answer them.
fn summary(notes: &[ListedNote]) -> String {
    let waiting = notes
        .iter()
        .filter(|note| note.standing == Standing::Waiting)
        .count();
    let kept = notes.len() - waiting;
    format!(
        "{waiting} waiting for your answer, {kept} kept. Start halter and type /notes to answer or \
         change them."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::note_words::made_up_notes;

    #[test]
    fn the_notes_are_listed_whole_with_who_wrote_them_and_what_is_gone() {
        let now = "2026-12-22T14:05:00Z".parse().unwrap();
        let notes = made_up_notes();
        assert_eq!(
            notes_text(&notes, now, &TimeZone::UTC),
            "Halter won't send these until you keep them.\n\n\
             - Tests need `docker compose up db` first, or they hang.\n  \
               The model proposed this today. It is about tests/conftest.py.\n\
             - Dates are stored in UTC and shown in the shop's zone.\n  \
               The model proposed this today. It is about src/dates.py and src/zone\\u{202e}s.py.\n\
             \n\
             Halter sends these to every new session.\n\n\
             - The API client is generated. Edit openapi.yaml instead.\n  \
               The model proposed this on 20 Dec, and you kept it.\n\
             - src/legacy/ is frozen until the March release.\n  \
               You wrote this on 11 Dec 2025.\n  \
               Halter leaves this one out, because src/legacy no longer exists.\n"
        );
        assert_eq!(notes_text(&[], now, &TimeZone::UTC), "");
        assert_eq!(
            summary(&notes),
            "2 waiting for your answer, 2 kept. Start halter and type /notes to answer or change \
             them."
        );
    }
}
