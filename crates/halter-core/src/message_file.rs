//! A file that came with a message of the user: how the record names it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::picture::SavedPicture;

/// A picture or a PDF that came with a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MessageFile {
    /// The file, as the user named it.
    pub path: String,
    /// How many bytes it has.
    pub bytes: u64,
    /// The SHA-256 of its bytes, in lowercase hex.
    pub sha256: String,
    /// Where a copy of the file itself was saved, as a path inside the session folder, or none when
    /// it is over 16 MiB or could not be saved.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub original: Option<String>,
    /// What it is, and what the model got of it.
    #[serde(flatten)]
    pub kind: MessageFileKind,
}

/// What a file that came with a message is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MessageFileKind {
    /// A picture.
    Picture {
        /// What the model was sent, or none when it was sent the path alone: the model reads no
        /// pictures, or the picture could not be saved.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "SavedPicture")]
        picture: Option<SavedPicture>,
    },
    /// A PDF.
    Pdf {
        /// How many pages it has.
        pages: u32,
        /// Where its text was saved, as a path inside the session folder, or none when it is short
        /// and stands in the message, or could not be saved.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        text_file: Option<String>,
    },
}

/// The files that the model was sent as a picture, each with that picture, in their order.
pub(crate) fn sent_as_pictures(
    files: &[MessageFile],
) -> impl Iterator<Item = (&MessageFile, &SavedPicture)> {
    files.iter().filter_map(|file| match &file.kind {
        MessageFileKind::Picture { picture } => Some((file, picture.as_ref()?)),
        MessageFileKind::Pdf { .. } => None,
    })
}
