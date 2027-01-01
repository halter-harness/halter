//! The digest: what the model reads in place of turns that left its view, made from the record.
//!
//! Code writes all of it but the model's own notes, so each number, exit code and file name in it is
//! what the record holds.

use std::collections::BTreeMap;

use crate::cut_text::one_line;
use crate::event::Line;
use crate::past_calls::past_calls;
use crate::rewind::message::quoted;

mod jobs_listed;
mod shortening;
mod standing;
mod what_ran;

pub(crate) use shortening::fitting;
pub(crate) use what_ran::{below, called, end, in_workspace};

/// Where commands find the results that Halter saved, by a call's number.
const FILES_LINE: &str = "Each result of a call that ran is a file: $HALTER_OUTPUTS/<number>.txt";

/// The line in its place in a shortened digest that no longer says which results are not in such a
/// file.
const SOME_FILES_LINE: &str = "Not every result could be saved. One that was is a file: \
     $HALTER_OUTPUTS/<number>.txt, or <number>-shown.txt with the part you were shown";

/// The line in its place when nothing was saved.
const NO_FILES_LINE: &str = "The results of these calls could not be saved.";

/// What each part of the digest starts with.
const LIST_HEADING: &str = "What ran";
const STOOD_HEADING: &str = "Where things stood at #";
const NOTES_HEADING: &str = "The model's own notes, written at #";

/// What stands in place of notes that there never were.
const NO_NOTES: &str = "The model wrote no notes on these turns.";

/// How far what follows a line of the digest is set in, so that no text of a command's can pass for
/// a line that Halter wrote.
const INDENT: &str = "    ";

/// What a digest is made from.
#[derive(Debug, Clone, Copy)]
pub struct ToDigest<'a> {
    /// The digest's number in the session, from 1.
    pub number: u32,
    /// The record's active path, from its first line on.
    pub path: &'a [&'a Line],
    /// The newest line that already left the model's view before, or 0.
    pub after_seq: u64,
    /// The newest line that leaves it now. Every call up to it has its result.
    pub through_seq: u64,
    /// The files that each call changed, by the call's number, as the model may read their names. A
    /// call that is not here may have changed any.
    pub changed: &'a BTreeMap<u64, Vec<String>>,
    /// What is saved of each call's result, by the call's number. Nothing is of one that is not
    /// here.
    pub saved: &'a BTreeMap<u64, SavedResult>,
    /// The command of the user's check, or none when there is none. A rewind takes no setting back,
    /// so `check_now` reads it from the whole record and not from the path.
    pub check: Option<&'a str>,
    /// The model's notes, or none when it wrote none.
    pub notes: Option<DigestNotes<'a>>,
}

/// What is saved of the result of the call with a number, in `<number>.txt` when nothing else is
/// said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedResult {
    /// The result as the model was shown it, with nothing left out.
    Whole,
    /// A long output as the tool gave it, which the model was shown a part of.
    Long {
        /// Whether that is all of the output, or only its start.
        has_all: bool,
        /// Whether the part that the model was shown is in `<number>-shown.txt`. What Halter or a
        /// hook said below the output is only there.
        has_shown: bool,
    },
    /// Only the part of a long output that the model was shown, in `<number>-shown.txt`.
    Shown,
    /// A long output of a background job. The job's own file holds the newest of all it printed.
    OfJob {
        /// The job's number.
        job: u32,
        /// Whether the part that the model was shown is in `<number>-shown.txt`.
        has_shown: bool,
    },
}

/// The notes that the model wrote on its work so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DigestNotes<'a> {
    /// What it wrote.
    pub text: &'a str,
    /// The newest line it had seen by then.
    pub written_at: u64,
    /// Whether the session had read text by then that a stranger can have written, which can speak
    /// through the notes.
    pub after_outside_text: bool,
}

/// The text of the digest.
///
/// It lists each call with its number and how it ended, what the model said in between, how the
/// files, the failures and the user's check stood at the end, and the model's notes. The user's
/// messages are not in it: `user_words` has them. The same lines always give the same text.
#[must_use]
pub fn digest(of: &ToDigest<'_>) -> String {
    let calls = past_calls(of.path);
    let first = of.path.iter().map(|line| line.seq);
    let first = first.filter(|seq| *seq > of.after_seq).min();
    let through = of.through_seq;
    let ran: Vec<u64> = calls
        .iter()
        .filter(|(seq, call)| call.started && **seq > of.after_seq && **seq <= through)
        .map(|(_, call)| call.number)
        .collect();
    let has_no_files = !ran.is_empty() && ran.iter().all(|number| !of.saved.contains_key(number));
    let files_line = if has_no_files {
        NO_FILES_LINE
    } else {
        FILES_LINE
    };
    let mut text = format!(
        "Digest {}. Halter wrote this from its record of #{} to #{through}. The turns themselves \
         are gone from view. {files_line}\n",
        of.number,
        first.unwrap_or(through),
    );
    let sections = [
        what_ran::section(of, &calls, !has_no_files),
        standing::section(of, &calls),
        Some(notes_section(of.notes)),
    ];
    for section in sections.into_iter().flatten() {
        text.push('\n');
        text.push_str(&section);
    }
    text
}

/// The model's notes under a heading that says whose they are.
fn notes_section(notes: Option<DigestNotes<'_>>) -> String {
    let Some(notes) = notes else {
        return format!("{NO_NOTES}\n");
    };
    let outside = if notes.after_outside_text {
        " The session had read text from outside by then, so what they say may come from it and not \
         from the user."
    } else {
        ""
    };
    format!(
        "{NOTES_HEADING}{}. Where they and the list differ, the list is right.{outside}\n{}",
        notes.written_at,
        set_in(notes.text.trim())
    )
}

/// The characters beside `\n` that a reader can take for the end of a line.
const OTHER_LINE_ENDS: [char; 6] = ['\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];

/// `text` with each line set in, and a line break at its end.
pub(crate) fn set_in(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace(OTHER_LINE_ENDS, "\n");
    let mut lines = String::new();
    for line in text.lines().map(str::trim_end) {
        if !line.is_empty() {
            lines.push_str(INDENT);
            lines.push_str(line);
        }
        lines.push('\n');
    }
    lines
}

/// The name of a file in quotes, with at most `most` of its characters. A stranger can have chosen
/// it, so nothing in it may pass for what Halter says after it.
fn file_name(name: &str, most: usize) -> String {
    quoted(one_line(name, most))
}

/// The first `most` of `names` with commas between them, and how many more there are.
fn named(names: impl ExactSizeIterator<Item = String>, most: usize) -> String {
    let more = names.len().saturating_sub(most);
    let text = names.take(most).collect::<Vec<_>>().join(", ");
    if more > 0 {
        format!("{text} and {more} more")
    } else {
        text
    }
}
