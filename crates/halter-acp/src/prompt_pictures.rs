//! Reads the pictures of a prompt the editor sends, which can take a moment and can be stopped.

use std::future::Future;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::future::BoxFuture;
use halter_core::picked_file::PickedFile;
use halter_core::sent_as::{NoPicture, SentAs, sent_as};
use halter_core::session::{FileKeeper, KeptMessage, MessagePart};
use tokio::sync::oneshot;

use crate::prompt_words::PromptPart;

/// Reads a picture of the given name from its bytes, or says why it can't be read. Dropping the
/// future stops it.
pub type ReadsPicture =
    Arc<dyn Fn(String, Vec<u8>) -> BoxFuture<'static, Result<PickedFile, String>> + Send + Sync>;

/// A prompt with pictures that are not read yet.
pub(crate) struct UnreadPrompt {
    pub(crate) words: String,
    pub(crate) parts: Vec<PromptPart>,
    /// Ends once the prompt is cancelled.
    pub(crate) cancelled: oneshot::Receiver<()>,
}

/// What came of reading a prompt.
pub(crate) enum PromptRead {
    /// It can be sent, and the user should know of `notices`.
    Ready {
        message: KeptMessage,
        notices: Vec<String>,
    },
    /// A picture in it can't be read, for this reason.
    Unreadable(String),
    /// It was cancelled first.
    Cancelled,
}

impl UnreadPrompt {
    /// Reads the pictures with `reads` and saves them with `keeper`.
    pub(crate) async fn read(self, reads: ReadsPicture, keeper: FileKeeper) -> PromptRead {
        let UnreadPrompt {
            words,
            parts,
            cancelled,
        } = self;
        stopped_by(cancelled, async {
            match read_parts(parts, &reads).await {
                Ok(parts) => keep(words, parts, &keeper).await,
                Err(problem) => PromptRead::Unreadable(problem),
            }
        })
        .await
    }
}

async fn stopped_by(
    cancelled: oneshot::Receiver<()>,
    reading: impl Future<Output = PromptRead>,
) -> PromptRead {
    tokio::select! {
        biased;
        _ = cancelled => PromptRead::Cancelled,
        read = reading => read,
    }
}

async fn read_parts(
    parts: Vec<PromptPart>,
    reads: &ReadsPicture,
) -> Result<Vec<MessagePart>, String> {
    let mut read = Vec::new();
    for part in parts {
        read.push(match part {
            PromptPart::Named(named) => MessagePart::Named(named),
            PromptPart::Picture { name, data } => {
                let picture = match STANDARD.decode(data) {
                    Ok(bytes) => reads(name.clone(), bytes).await,
                    Err(problem) => Err(format!("its data is no base64: {problem}")),
                };
                let picture = picture.map_err(|why| format!("{name} can't be read: {why}"))?;
                MessagePart::Picked(picture)
            }
        });
    }
    Ok(read)
}

async fn keep(words: String, parts: Vec<MessagePart>, keeper: &FileKeeper) -> PromptRead {
    let picked: Vec<&PickedFile> = parts
        .iter()
        .filter_map(|part| match part {
            MessagePart::Picked(file) => Some(file),
            MessagePart::Named(_) => None,
        })
        .collect();
    let expected: Vec<(String, SentAs)> = picked
        .iter()
        .map(|file| file.name().to_owned())
        .zip(sent_as(&picked, keeper.reads_pictures()))
        .filter(|(_, sent)| *sent != SentAs::Text)
        .collect();
    let message = keeper.keep_parts(words, parts).await;
    let notices = expected
        .into_iter()
        .zip(message.shows_pictures())
        .filter(|(_, is_shown)| !is_shown)
        .map(|((name, sent), _)| format!("The model gets only the name of {name}. {}", why(sent)))
        .collect();
    PromptRead::Ready { message, notices }
}

/// Why the model gets no picture that was to be `sent` so.
fn why(sent: SentAs) -> &'static str {
    match sent {
        SentAs::Path(NoPicture::ReadsNone) => "It can't read pictures.",
        SentAs::Path(NoPicture::NobodySaid) => {
            "Halter doesn't know whether it reads pictures. Say it with reads_pictures in the \
             profile."
        }
        SentAs::Path(NoPicture::TooMany) => {
            "One message holds at most 20 pictures and 10 MB of them."
        }
        SentAs::Picture | SentAs::Text => "Halter could not save the picture.",
    }
}
