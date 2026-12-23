//! `halter notes`: prints the user's notes about the project in a folder.

use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::grant::GrantedValues;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::exit::Outcome;
use crate::project_notes::{ListedNote, ProjectNotes, Standing};
use crate::text_log::shown;
use crate::ui::note_words::{day_words, gone_words, proposal_words, writer_words};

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
    for ListedNote { note, standing } in notes {
        let day = || match writer_words(note) {
            "" => day_words(note, now, time_zone),
            writer => format!("{} · {writer}", day_words(note, now, time_zone)),
        };
        let (heading, details) = match standing {
            Standing::Waiting => ("waiting", proposal_words(note, now, time_zone)),
            Standing::Kept => ("kept", day()),
            Standing::OutOfDate(path) => ("kept", format!("{} · {}", day(), gone_words(path))),
        };
        if under != heading {
            under = heading;
            text.push_str(heading);
            text.push('\n');
        }
        // Writing to a string never fails.
        let _ = writeln!(text, "- {}\n  {details}", note.text.as_str());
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
        "{waiting} waiting, {kept} kept; type /notes on halter's screen to answer or change them"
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
            "waiting\n\
             - Tests need `docker compose up db` first, or they hang.\n  \
               from today 14:02 · about tests/conftest.py\n\
             - Dates are stored in UTC and shown in the shop's zone.\n  \
               from today 14:03 · about src/dates.py, src/zone\\u{202e}s.py\n\
             kept\n\
             - The API client is generated. Edit openapi.yaml instead.\n  \
               20 Dec\n\
             - src/legacy/ is frozen until the March release.\n  \
               11 Dec 2025 · you · out of date: src/legacy is gone, so no session is sent it\n"
        );
        assert_eq!(notes_text(&[], now, &TimeZone::UTC), "");
        assert_eq!(
            summary(&notes),
            "2 waiting, 2 kept; type /notes on halter's screen to answer or change them"
        );
    }
}
