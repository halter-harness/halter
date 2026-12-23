//! What is said about a note: who wrote it and when, what it is about and whether it is sent.

use halter_core::notes::{Sending, Writer};
use halter_core::workspace_path::WorkspacePath;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::project_notes::{ListedNote, Standing};
use crate::ui::session_picker::time_words;
use halter_core::unseen_characters::with_unseen_written_out;

/// What Halter does with the notes of one kind, which stands over them in a list.
pub(crate) fn group_words(standing: &Standing) -> &'static str {
    match standing {
        Standing::Waiting => "Halter won't send these until you keep them.",
        Standing::Kept(_) => "Halter sends these to every new session.",
    }
}

/// Who wrote a note and when, as seen from `now` in the user's time zone, and for one that waits
/// what it is about.
pub(crate) fn origin_words(listed: &ListedNote, now: Timestamp, time_zone: &TimeZone) -> String {
    let note = &listed.note;
    let day = day_words(note.at, now, time_zone);
    let kept = match listed.standing {
        Standing::Waiting => false,
        Standing::Kept(_) => true,
    };
    match note.writer {
        Writer::User => format!("You wrote this {day}."),
        Writer::Model { .. } if kept => format!("The model proposed this {day}, and you kept it."),
        Writer::Model { .. } if note.about.is_empty() => format!("The model proposed this {day}."),
        Writer::Model { .. } => {
            let paths: Vec<String> = note.about.iter().map(path_words).collect();
            format!(
                "The model proposed this {day}. It is about {}.",
                paths.join(" and ")
            )
        }
    }
}

/// Why no session is sent a kept note, or none for one that is sent or waits.
pub(crate) fn unsent_words(standing: &Standing) -> Option<String> {
    let why = match standing {
        Standing::Waiting | Standing::Kept(Sending::Sent) => return None,
        Standing::Kept(Sending::OutOfDate(path)) => {
            format!("{} no longer exists", path_words(path))
        }
        Standing::Kept(Sending::PastLimit) => "the newer notes take all the room".to_owned(),
        Standing::Kept(Sending::HoldsCredential) => {
            "it holds a credential this session was granted".to_owned()
        }
    };
    Some(format!("Halter leaves this one out, because {why}."))
}

/// The day of `then` as a sentence has it: `today`, `on 20 Dec`, or `on 20 Dec 2025` in another
/// year.
fn day_words(then: Timestamp, now: Timestamp, time_zone: &TimeZone) -> String {
    let day = day_of(then, now, time_zone);
    match day.as_str() {
        "today" => day,
        _ => format!("on {day}"),
    }
}

/// The day of `then`: `today`, `20 Dec`, or `20 Dec 2025` in another year.
pub(crate) fn day_of(then: Timestamp, now: Timestamp, time_zone: &TimeZone) -> String {
    let words = time_words(then, now, time_zone);
    match words.rsplit_once(' ') {
        Some((day, time)) if time.contains(':') => day.to_owned(),
        _ => words,
    }
}

/// A path that a model may have named, with what would hide or reorder its characters escaped.
fn path_words(path: &WorkspacePath) -> String {
    with_unseen_written_out(&path.to_string())
}

/// Two notes that wait and two that are kept, the last one out of date.
#[cfg(test)]
pub(crate) fn made_up_notes() -> Vec<ListedNote> {
    use halter_core::notes::{Note, NoteText};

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
            Standing::Kept(Sending::Sent),
        ),
        listed(
            note(
                1,
                "2025-12-11T09:00:00Z",
                "src/legacy/ is frozen until the March release.",
                true,
                &["src/legacy"],
            ),
            Standing::Kept(Sending::OutOfDate(path("src/legacy"))),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_note_that_is_not_sent_says_why() {
        for (sending, why) in [
            (Sending::Sent, None),
            (
                Sending::PastLimit,
                Some("Halter leaves this one out, because the newer notes take all the room."),
            ),
            (
                Sending::HoldsCredential,
                Some(
                    "Halter leaves this one out, because it holds a credential this session was \
                     granted.",
                ),
            ),
        ] {
            assert_eq!(unsent_words(&Standing::Kept(sending)).as_deref(), why);
        }
    }

    #[test]
    fn where_a_note_comes_from_is_said_in_full_sentences() {
        let said = |at: &str, about: &[&str], writer: Writer, standing| {
            let mut listed = made_up_notes().remove(0);
            listed.note.at = at.parse().unwrap();
            listed.note.writer = writer;
            let paths = about.iter().map(|path| WorkspacePath::new(*path).unwrap());
            listed.note.about = paths.collect();
            listed.standing = standing;
            let now = "2026-12-22T14:05:00Z".parse().unwrap();
            origin_words(&listed, now, &TimeZone::UTC)
        };
        let model = || Writer::Model {
            session: "example-session".to_owned(),
        };
        let today = "2026-12-22T14:02:00Z";
        for (words, expected) in [
            (
                said(today, &[], model(), Standing::Waiting),
                "The model proposed this today.",
            ),
            (
                said(today, &["a.py", "b.py"], model(), Standing::Waiting),
                "The model proposed this today. It is about a.py and b.py.",
            ),
            (
                said(
                    "2026-12-20T09:00:00Z",
                    &["a.py"],
                    model(),
                    Standing::Kept(Sending::Sent),
                ),
                "The model proposed this on 20 Dec, and you kept it.",
            ),
            (
                said(
                    "2025-12-20T09:00:00Z",
                    &[],
                    Writer::User,
                    Standing::Kept(Sending::Sent),
                ),
                "You wrote this on 20 Dec 2025.",
            ),
        ] {
            assert_eq!(words, expected);
        }
    }
}
