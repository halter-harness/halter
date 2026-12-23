//! What is said beside a note: when it was written and by whom, and what it is about.

use halter_core::notes::{Note, Writer};
use halter_core::workspace_path::WorkspacePath;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::ui::gate_question::shown_in_order;
use crate::ui::session_picker::time_words;

/// When a note that waits was proposed, as seen from `now` in the user's time zone, and what it
/// is about.
pub(crate) fn proposal_words(note: &Note, now: Timestamp, time_zone: &TimeZone) -> String {
    let from = format!("from {}", time_words(note.at, now, time_zone));
    if note.about.is_empty() {
        return from;
    }
    let paths: Vec<String> = note.about.iter().map(path_words).collect();
    format!("{from} · about {}", paths.join(", "))
}

/// The day a kept note was written, as seen from `now` in the user's time zone: `today`,
/// `20 Dec`, or `20 Dec 2025` in another year.
pub(crate) fn day_words(note: &Note, now: Timestamp, time_zone: &TimeZone) -> String {
    let words = time_words(note.at, now, time_zone);
    match words.rsplit_once(' ') {
        Some((day, time)) if time.contains(':') => day.to_owned(),
        _ => words,
    }
}

/// Who wrote a kept note, when that was the user.
pub(crate) fn writer_words(note: &Note) -> &'static str {
    match note.writer {
        Writer::User => "you",
        Writer::Model { .. } => "",
    }
}

/// Why a kept note is sent to no session, when `path` is gone.
pub(crate) fn gone_words(path: &WorkspacePath) -> String {
    format!(
        "out of date: {} is gone, so no session is sent it",
        path_words(path)
    )
}

/// A path that a model may have named, with what would hide or reorder its characters escaped.
fn path_words(path: &WorkspacePath) -> String {
    shown_in_order(&path.to_string())
}

/// Two notes that wait and two that are kept, the last one out of date.
#[cfg(test)]
pub(crate) fn made_up_notes() -> Vec<crate::project_notes::ListedNote> {
    use crate::project_notes::{ListedNote, Standing};
    use halter_core::notes::NoteText;

    let path = |text: &str| WorkspacePath::new(text).expect("the path is a plain one");
    let note = |number, at: &str, text, by_user, about: &[&str]| Note {
        number,
        at: at.parse().expect("the time is written right"),
        text: NoteText::new(text).expect("the text is a note's"),
        writer: if by_user {
            Writer::User
        } else {
            Writer::Model {
                session: "example-session".to_owned(),
            }
        },
        about: about.iter().map(|text| path(text)).collect(),
    };
    let listed = |note, standing| ListedNote { note, standing };
    vec![
        listed(
            note(
                3,
                "2026-12-22T14:02:00Z",
                "Tests need `docker compose up db` first, or they hang.",
                false,
                &["tests/conftest.py"],
            ),
            Standing::Waiting,
        ),
        listed(
            note(
                4,
                "2026-12-22T14:03:00Z",
                "Dates are stored in UTC and shown in the shop's zone.",
                false,
                &["src/dates.py", "src/zone\u{202e}s.py"],
            ),
            Standing::Waiting,
        ),
        listed(
            note(
                2,
                "2026-12-20T09:00:00Z",
                "The API client is generated. Edit openapi.yaml instead.",
                false,
                &[],
            ),
            Standing::Kept,
        ),
        listed(
            note(
                1,
                "2025-12-11T09:00:00Z",
                "src/legacy/ is frozen until the March release.",
                true,
                &["src/legacy"],
            ),
            Standing::OutOfDate(path("src/legacy")),
        ),
    ]
}
