//! The block that keeps what the user wrote once the turns around it have left the model's view.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::attached_files::{attached_list, numbers_with_text, own_words, without_called_skill};
use crate::cut_text::both_ends;
use crate::event::{Entry, Line};
use crate::message_file::{MessageFile, MessageFileKind};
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
/// Each stands word for word, with the text of a skill it called. The text of a file that came with
/// it gives way to the file's name and its saved copy. Without a copy it names the file of the whole
/// message, when `saved` has its number, or says that the text is gone. A message of more than `most_characters` keeps
/// its start and its end, and names the file with all of it when `saved` has its number. What one of
/// Halter's guards or a rewind told the model is not in it.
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
        let rest_is_in = whole
            .as_ref()
            .map_or_else(String::new, |file| format!(". All of it is in {file}"));
        let words = without_files(written, attached, whole.as_deref());
        let words = both_ends(&words, most_characters, &rest_is_in);
        // Writing to a String cannot fail.
        let _ = writeln!(text, "#{seq} {how}{words}");
    }
    UserWords { text, messages }
}

/// A message without the texts of the files that came with it, which are named below the words.
/// `whole` is the file that holds the message as it came, when there is one.
fn without_files(written: &str, attached: &[MessageFile], whole: Option<&str>) -> String {
    let words = own_words(written);
    let called_skill = &written[without_called_skill(written).len()..];
    let mut text = words.to_owned();
    let with_text = numbers_with_text(written);
    for (at, name) in attached_list(written).iter().enumerate() {
        let copies = attached.get(at).map_or_else(Vec::new, saved_copies);
        let saved = match whole {
            _ if !copies.is_empty() => format!(", saved as {}", copies.join(" and ")),
            _ if !with_text.contains(&(at + 1)) => String::new(),
            Some(whole) => format!(", with its text in {whole}"),
            None => ", whose text is gone".to_owned(),
        };
        let _ = write!(text, "\n{name}{saved}");
    }
    text.push_str(called_skill);
    text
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
