//! Saves the files that come with a message, and says what the model reads of them.

use std::panic::resume_unwind;

use crate::attached_files::{Attached, with_attached};
use crate::called_skill::words_of_a_call;
use crate::event::Entry;
use crate::grant::Mask;
use crate::message_file::{MessageFile, MessageFileKind};
use crate::pasted_text::PastedPart;
use crate::picked_file::PickedFile;
use crate::picture_clearing::Held;
use crate::sha256::sha256_hex;
use crate::told_of_file::{for_the_model, told_of_file, why_no_picture};
use crate::tool::output_file::{NotSaved, OUTPUTS_FOLDER, OutputFolder};
use crate::view_input::ViewInput;
use crate::viewed::{Made, PAGE_LINE, REGION_LINE, TOO_MANY_IN_MESSAGE, VIEW_LINE, Viewed};

/// The largest file of which a copy is saved, in bytes.
const LARGEST_ORIGINAL: u64 = 16 * 1024 * 1024;

/// A message of the user as it goes into the record, with its files saved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeptMessage {
    pub(super) text: String,
    pub(super) attached: Vec<MessageFile>,
    pub(super) pasted: Vec<PastedPart>,
}

impl KeptMessage {
    /// The message with these long pastes marked in the text it was made from. They must be in their
    /// order and not overlap. What a paste says is not taken for the user's own words.
    #[must_use]
    pub fn with_pasted(mut self, pasted: Vec<PastedPart>) -> KeptMessage {
        self.pasted = pasted;
        self
    }

    /// Whether each picture that comes with the message goes to the model as one, in their order. The
    /// model gets the name of another, with the reason.
    pub fn shows_pictures(&self) -> Vec<bool> {
        let kinds = self.attached.iter().map(|file| &file.kind);
        kinds
            .filter_map(|kind| match kind {
                MessageFileKind::Picture { picture } => Some(picture.is_some()),
                MessageFileKind::Pdf { .. } => None,
            })
            .collect()
    }

    /// The line for a message that came while the prompt with this number ran.
    pub(super) fn during(self, prompt: u32) -> Entry {
        Entry::UserMessage {
            prompt,
            text: self.text,
            attached: self.attached,
            pasted: self.pasted,
        }
    }
}

impl From<String> for KeptMessage {
    fn from(text: String) -> KeptMessage {
        KeptMessage {
            text,
            attached: Vec::new(),
            pasted: Vec::new(),
        }
    }
}

/// Something that comes with a message, which the user's words name by its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessagePart {
    /// A link or a text file, which goes into the message as it is.
    Named(Attached),
    /// A picture or a PDF, which is saved first.
    Picked(PickedFile),
}

/// Saves what comes with the messages of one session. A clone does the same.
#[derive(Debug, Clone)]
pub struct FileKeeper {
    pub(super) outputs: OutputFolder,
    pub(super) mask: Mask,
    /// Whether the session's model reads pictures, or none when nobody said.
    pub(super) reads_pictures: Option<bool>,
    /// Whether the model has the tool that shows it a file.
    pub(super) can_view: bool,
}

impl FileKeeper {
    /// Whether the session's model reads pictures, or none when nobody said.
    pub fn reads_pictures(&self) -> Option<bool> {
        self.reads_pictures
    }

    /// Saves `files`, and makes the message `text` with them, in their order, as `keep_parts` does.
    ///
    /// # Panics
    ///
    /// As `keep_parts` does.
    pub async fn keep(&self, text: String, files: Vec<PickedFile>) -> KeptMessage {
        let parts = files.into_iter().map(MessagePart::Picked).collect();
        self.keep_parts(text, parts).await
    }

    /// Saves the files among `parts`, and makes the message `text` with all of them, in their order.
    ///
    /// A file that can't be saved, or a picture for a model that reads none, is only named in the
    /// message, with the reason. So are the pictures past what one message may bring. Keep one message
    /// at a time, so that they go out in order.
    ///
    /// This waits for the disk, away from the session, which goes on. Dropping the future sends
    /// nothing. What was saved by then stays, and is not saved twice when the file comes again.
    ///
    /// # Panics
    ///
    /// When called outside a Tokio runtime, or while one ends.
    pub async fn keep_parts(&self, text: String, parts: Vec<MessagePart>) -> KeptMessage {
        let keeper = self.clone();
        match tokio::task::spawn_blocking(move || keeper.kept(&text, parts)).await {
            Ok(kept) => kept,
            Err(error) => resume_unwind(error.into_panic()),
        }
    }

    fn kept(&self, text: &str, parts: Vec<MessagePart>) -> KeptMessage {
        let mut held = Held::default();
        let mut told = Vec::new();
        let mut attached = Vec::new();
        for part in parts {
            match part {
                MessagePart::Named(named) => told.push(named),
                MessagePart::Picked(file) => {
                    let (named, saved) = self.keep_one(file, &mut held);
                    told.push(named);
                    attached.push(saved);
                }
            }
        }
        // The block of a skill that the user called comes last, so that it is known for one.
        let words = words_of_a_call(text).unwrap_or(text);
        let skill = &text[words.len()..];
        KeptMessage {
            text: format!("{}{skill}", with_attached(words, &told)),
            attached,
            pasted: Vec::new(),
        }
    }

    /// Saves one file. `held` is the pictures that the message brings already, and gains this one.
    fn keep_one(&self, file: PickedFile, held: &mut Held) -> (Attached, MessageFile) {
        let PickedFile {
            name,
            place,
            bytes,
            made,
        } = file;
        let sha256 = sha256_hex(&bytes);
        let size = bytes.len() as u64;
        let (ending, pages) = match &made {
            Made::Picture { .. } => ("picture", None),
            Made::Text { text, .. } => ("pdf", Some(text.pages)),
        };
        let no_picture = why_no_picture(&made, self.reads_pictures, *held, TOO_MANY_IN_MESSAGE);
        let viewed = Viewed {
            asked: ViewInput::whole(&name),
            source_sha256: sha256.clone(),
            made,
        };
        let told = told_of_file(viewed, no_picture, &self.mask, |ending, bytes| {
            self.save(ending, bytes)
        });
        if let Some(picture) = &told.picture {
            *held = held.and_one_of(picture.bytes);
        }
        // Only a model that reads pictures and has the tool for them can look closer. A picture from
        // the clipboard is in no other file, so without this one its message would name a path that
        // leads nowhere.
        let can_look_closer = self.can_view
            && self.reads_pictures == Some(true)
            && (told.is_shown || no_picture.is_some());
        let is_needed = can_look_closer || place.is_none();
        let original = (is_needed && size <= LARGEST_ORIGINAL)
            .then(|| self.save(ending, &bytes).ok())
            .flatten();
        let mut text = self.mask.text(&told.text);
        let original_name = original.as_deref().map(for_the_model);
        if let Some(original) = original_name.as_deref().filter(|_| can_look_closer) {
            text = match pages {
                None => {
                    let line = if told.is_shown {
                        REGION_LINE
                    } else {
                        VIEW_LINE
                    };
                    format!("{text}\n{}", line.replace("{file}", original))
                }
                // The text of a short PDF ends the rest, so this goes before it.
                Some(_) => format!("{}\n{text}", PAGE_LINE.replace("{file}", original)),
            };
        }
        let attached = Attached {
            name: name.clone(),
            uri: match place {
                Some(place) => place.to_string_lossy().into_owned(),
                None => original_name.unwrap_or_else(|| "no file".to_owned()),
            },
            text: Some(text),
        };
        let file = MessageFile {
            path: name,
            bytes: size,
            sha256,
            original,
            kind: match pages {
                None => MessageFileKind::Picture {
                    picture: told.picture,
                },
                Some(pages) => MessageFileKind::Pdf {
                    pages,
                    text_file: told.text_file,
                },
            },
        };
        (attached, file)
    }

    /// Saves `bytes` in a file that is named after them, so what comes twice is saved once. Returns
    /// where it is, as a path inside the session folder.
    fn save(&self, ending: &str, bytes: &[u8]) -> Result<String, NotSaved> {
        let name = format!("attached-{}.{ending}", &sha256_hex(bytes)[..16]);
        self.outputs.save_once(&name, bytes)?;
        Ok(format!("{OUTPUTS_FOLDER}/{name}"))
    }
}
