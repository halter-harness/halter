//! The block that keeps what the user wrote once the turns around it have left the model's view.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::attached_files::{attached_list, numbers_with_text, own_words, without_called_skill};
use crate::cut_text::both_ends;
use crate::event::{Entry, Line};
use crate::message_file::{MessageFile, MessageFileKind};
use crate::page_comments::commented_page;
use crate::rewind::message::line_ends_written_out;
use crate::told_of_file::for_the_model;

/// The line above the user's words.
const HEADING: &str = "What the user wrote, word for word";

/// The user's messages, as the model reads them after a compaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserWords {
    /// The block, or an empty text when there is no message.
    pub text: String,
    /// How many messages it holds.
    pub messages: u32,
}

/// The user's messages on `path` up to the line `through_seq`, oldest first, each with its number.
///
/// Each stands word for word, with the text of a skill it called and what its comments on a page are
/// on. Words of more than `most_characters`, and a skill's text of more, keep their start and their
/// end, and name the file with all of it when `saved` has its number. The text of a file that came
/// with a message gives way to the file's name and its saved copy. Without a copy it names that same
/// file, or says that the text is gone. What one of Halter's guards or a rewind told the model is
/// not in it.
#[must_use]
pub fn user_words(
    path: &[&Line],
    through_seq: u64,
    most_characters: usize,
    saved: &BTreeSet<u64>,
) -> UserWords {
    let mut text = String::new();
    let mut messages = 0;
    for line in path.iter().filter(|line| line.seq <= through_seq) {
        let (written, attached, how) = match &line.entry {
            Entry::PromptStarted { text, attached, .. } => (text, attached, ""),
            Entry::UserMessage { text, attached, .. } => {
                (text, attached, "(sent while you worked) ")
            }
            _ => continue,
        };
        if text.is_empty() {
            text = format!("{HEADING}\n");
        }
        messages += 1;
        let seq = line.seq;
        let whole = saved
            .contains(&seq)
            .then(|| format!("$HALTER_OUTPUTS/{seq}.txt"));
        let words = message(written, attached, most_characters, whole.as_deref());
        // Writing to a String cannot fail.
        let _ = writeln!(text, "#{seq} {how}{words}");
    }
    UserWords { text, messages }
}

/// A message with at most `most` characters of the user's own words, then the names of the files
/// that came with it in place of their texts, or what its comments are on, then the skill it called.
/// `whole` is the file that
/// holds the message as it came, when there is one.
fn message(written: &str, attached: &[MessageFile], most: usize, whole: Option<&str>) -> String {
    let rest_is_in = whole.map_or_else(String::new, |file| format!(". All of it is in {file}"));
    let mut text = both_ends(own_words(written), most, &rest_is_in);
    let with_text = numbers_with_text(written);
    for (at, name) in attached_list(written).iter().enumerate() {
        let copies = attached.get(at).map_or_else(Vec::new, saved_copies);
        let saved = match whole {
            _ if !copies.is_empty() => format!(", saved as {}", copies.join(" and ")),
            _ if !with_text.contains(&(at + 1)) => String::new(),
            Some(whole) => format!(", with its text in {whole}"),
            None => ", whose text is gone".to_owned(),
        };
        let name = line_ends_written_out(name);
        let _ = write!(text, "\n{name}{saved}");
    }
    if let Some(page) = commented_page(written) {
        let _ = write!(text, "\n{}", both_ends(page, most, &rest_is_in));
    }
    let skill = &written[without_called_skill(written).len()..];
    text.push_str(&shortened_skill(skill, most, &rest_is_in));
    text
}

/// A called skill with at most `most` characters of its text, inside the tag that marks it as no
/// words of the user's.
fn shortened_skill(skill: &str, most: usize, rest_is_in: &str) -> String {
    let start = skill.find(">\n").map_or(0, |at| at + 2);
    let end = skill.rfind("\n</").unwrap_or(skill.len());
    let instructions = both_ends(&skill[start..end], most, rest_is_in);
    format!("{}{instructions}{}", &skill[..start], &skill[end..])
}

/// Whether a file came with the message whose text is in no saved copy, so that the block drops it.
pub(crate) fn drops_a_text(written: &str, attached: &[MessageFile]) -> bool {
    let has_copy = |number: &usize| {
        // A user can write text of the same form, with any number in it.
        let file = number.checked_sub(1).and_then(|at| attached.get(at));
        file.is_some_and(|file| !saved_copies(file).is_empty())
    };
    !numbers_with_text(written).iter().all(has_copy)
}

/// The saved copies of a file, as commands find them: the file itself, or else its picture, and the
/// text of a PDF.
fn saved_copies(file: &MessageFile) -> Vec<String> {
    let (picture, text_file) = match &file.kind {
        MessageFileKind::Picture { picture } => {
            (picture.as_ref().map(|picture| &picture.file), None)
        }
        MessageFileKind::Pdf { text_file, .. } => (None, text_file.as_ref()),
    };
    let itself = file.original.as_ref().or(picture);
    [itself, text_file]
        .into_iter()
        .flatten()
        .map(|file| for_the_model(file))
        .collect()
}
