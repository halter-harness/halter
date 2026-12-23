//! Saves what a call that opened a file made of it, and says what the model reads.

use super::Session;
use super::added_call::SavedAnswer;
use crate::active_path::active_path;
use crate::clock::Clock;
use crate::event::{Entry, Line, ToolStatus};
use crate::file_reader::request::{PictureFormat, WrittenPicture};
use crate::model::ModelClient;
use crate::picture::SavedPicture;
use crate::sha256::sha256_hex;
use crate::tool::shell::KeptAnswer;
use crate::view_input::{VIEW, ViewInput};
use crate::viewed::{
    FILE_CHANGED_LINE, LONGEST_SHOWN_TEXT, MAY_READ_NO_PICTURES, Made, READS_NO_PICTURES, Viewed,
    pdf_words, picture_words,
};

/// What the model reads of one viewed file, and the picture that goes with it.
struct Told {
    status: ToolStatus,
    text: String,
    /// The saved text of a PDF, as a path inside the session folder.
    text_file: Option<String>,
    picture: Option<SavedPicture>,
}

impl<C: Clock, M: ModelClient> Session<C, M> {
    /// Saves what `viewed` holds under the record number `seq` of the call's `tool_call_started`
    /// line, and gives the call's answer. One that couldn't be saved is not shown, since the next
    /// request is built from what is saved.
    pub(super) fn keep_viewed(&mut self, viewed: Viewed, seq: u64) -> SavedAnswer {
        let Viewed {
            asked,
            source_sha256,
            made,
        } = viewed;
        let told = match made {
            Made::Picture { picture, bytes } => {
                self.tell_of_picture(&asked, picture, &bytes, source_sha256, seq)
            }
            Made::Text { text, words } => {
                let words = self.mask.text(&words);
                match self.place_of(&words, seq) {
                    Ok((place, text_file)) => {
                        let mut told = pdf_words(&asked, &text, &place);
                        if words.len() <= LONGEST_SHOWN_TEXT {
                            told.push_str("\n\n");
                            told.push_str(&words);
                        }
                        Told {
                            status: ToolStatus::Completed,
                            text: told,
                            text_file,
                            picture: None,
                        }
                    }
                    Err(problem) => not_saved(&asked, "text", &problem),
                }
            }
        };
        SavedAnswer {
            status: told.status,
            was_sent: true,
            kept: KeptAnswer {
                text: self.mask.text(&told.text),
                bytes_left_out: 0,
                output_file: told.text_file,
            },
            network: None,
            outside_text: true,
            addresses: Vec::new(),
            pictures: told.picture.into_iter().collect(),
        }
    }

    fn tell_of_picture(
        &mut self,
        asked: &ViewInput,
        picture: WrittenPicture,
        bytes: &[u8],
        source_sha256: String,
        seq: u64,
    ) -> Told {
        let instead = match self.reads_pictures() {
            Some(true) => None,
            Some(false) => Some(READS_NO_PICTURES),
            None => Some(MAY_READ_NO_PICTURES),
        };
        if let Some(instead) = instead {
            let what = match asked.page {
                Some(_) => "a page is shown as a picture".to_owned(),
                None => format!("picture, {}", picture.original),
            };
            return Told {
                status: ToolStatus::Failed,
                text: format!("{}: {what}. {instead}", asked.named()),
                text_file: None,
                picture: None,
            };
        }
        let ending = match picture.format {
            PictureFormat::Png => "png",
            PictureFormat::Jpeg => "jpg",
            PictureFormat::Gif => "gif",
            PictureFormat::WebP => "webp",
        };
        let file = match self.shell.keep_file(&format!("{seq}-1.{ending}"), bytes) {
            Ok(file) => file,
            Err(problem) => return not_saved(asked, "picture", problem.reason()),
        };
        let mut text = picture_words(asked, &picture);
        if asked.region.is_some()
            && shown_before(asked, &self.log.lines).is_some_and(|before| before != source_sha256)
        {
            text.push('\n');
            text.push_str(FILE_CHANGED_LINE);
        }
        Told {
            status: ToolStatus::Completed,
            text,
            text_file: None,
            picture: Some(SavedPicture {
                file,
                sha256: sha256_hex(bytes),
                bytes: bytes.len() as u64,
                format: picture.format,
                size: picture.size,
                source_sha256,
            }),
        }
    }

    /// Whether the session's model reads pictures, or none when nobody said.
    fn reads_pictures(&self) -> Option<bool> {
        match self.log.lines.first().map(|line| &line.entry) {
            Some(Entry::SessionStarted(manifest)) => manifest.profile.model.reads_pictures,
            Some(_) | None => None,
        }
    }

    /// Saves the text `words` when it is too long to be shown. Says where the model finds it, with
    /// the saved file as a path inside the session folder.
    fn place_of(&mut self, words: &str, seq: u64) -> Result<(String, Option<String>), String> {
        const STARTS: &str = "Each page starts with a line such as === page 7 ===.";
        if words.len() <= LONGEST_SHOWN_TEXT {
            let below = format!("The text of every page is below. {STARTS}");
            return Ok((below, None));
        }
        let name = format!("{seq}-1.txt");
        let file = self
            .shell
            .keep_file(&name, words.as_bytes())
            .map_err(|problem| problem.reason().to_owned())?;
        let there = format!(
            "The text of every page is in $HALTER_OUTPUTS/{name}, {} lines. {STARTS}",
            words.lines().count()
        );
        Ok((there, Some(file)))
    }
}

fn not_saved(asked: &ViewInput, what: &str, problem: &str) -> Told {
    Told {
        status: ToolStatus::Failed,
        text: format!(
            "{}: the {what} can't be shown, since it was not saved: {problem}.",
            asked.named()
        ),
        text_file: None,
        picture: None,
    }
}

/// The SHA-256 of the file whose pixels the model counts in when it asks for a region of the path and
/// the page that are `asked` for: the one that was last shown whole, or else the last one.
fn shown_before(asked: &ViewInput, lines: &[Line]) -> Option<String> {
    let mut last_whole = None;
    let mut last = None;
    // Calls run one at a time, so a result is that of the call started last.
    let mut is_same = false;
    let mut is_whole = false;
    for line in active_path(lines) {
        match &line.entry {
            Entry::ToolCallStarted { name, input, .. } => {
                let other = ViewInput::read(input).ok().filter(|other| {
                    name == VIEW && (&other.path, other.page) == (&asked.path, asked.page)
                });
                is_same = other.is_some();
                is_whole = other.is_some_and(|other| other.region.is_none());
            }
            Entry::ToolCallFinished { pictures, .. } if is_same => {
                let shown = pictures.first().map(|picture| &picture.source_sha256);
                last = shown.or(last);
                if is_whole {
                    last_whole = shown.or(last_whole);
                }
            }
            Entry::SessionStarted(_)
            | Entry::PromptStarted { .. }
            | Entry::UserMessage { .. }
            | Entry::GuardMessage { .. }
            | Entry::TurnStarted { .. }
            | Entry::ModelCallFailed { .. }
            | Entry::ModelCallStopped { .. }
            | Entry::AssistantMessage { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::ToolCallFinished { .. }
            | Entry::SessionChanged(_)
            | Entry::HookFinished { .. }
            | Entry::CheckpointFailed { .. }
            | Entry::RewindStarted { .. }
            | Entry::Rewound { .. }
            | Entry::ContextCleared { .. }
            | Entry::PicturesMissing { .. }
            | Entry::SessionResumed { .. }
            | Entry::PromptEnded { .. } => {}
        }
    }
    last_whole.or(last).cloned()
}
