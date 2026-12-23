//! A picture that a tool gave back or the user added: how the record names it, and its bytes in a request.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::file_reader::request::{PictureFormat, PixelSize};
use crate::model::{Message, ModelRequest};
use crate::unchanged_file::read_unchanged;

/// A picture saved in the session's folder, as the result of a call or a message names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SavedPicture {
    /// Where it was saved, as a path inside the session folder.
    pub file: String,
    /// The SHA-256 of its bytes, in lowercase hex.
    pub sha256: String,
    /// How many bytes it has.
    pub bytes: u64,
    /// The format it was saved in.
    pub format: PictureFormat,
    /// Its size in pixels.
    pub size: PixelSize,
    /// The SHA-256 of the file it was read from, in lowercase hex.
    pub source_sha256: String,
}

/// A picture in a request to a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Picture {
    /// What the record says of it. Its SHA-256 stands for the bytes in the request's hash.
    #[serde(flatten)]
    pub saved: SavedPicture,
    /// The bytes to send, or none of them while the request is only rebuilt from the record.
    #[serde(skip)]
    pub bytes: PictureBytes,
}

/// The bytes of a picture, which many copies of a request share.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PictureBytes(Arc<[u8]>);

impl PictureBytes {
    /// The bytes themselves.
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for PictureBytes {
    fn from(bytes: Vec<u8>) -> PictureBytes {
        PictureBytes(bytes.into())
    }
}

/// Says how many bytes there are, since a picture's bytes tell a reader nothing and are many.
impl fmt::Debug for PictureBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}

/// Reads the bytes of each picture of `request` from the session in `session_folder`.
///
/// Returns the files that are gone or no longer hold what the record says, each once. Their
/// pictures are left without bytes, so such a request is not to be sent.
pub(crate) fn load_pictures(session_folder: &Path, request: &mut ModelRequest) -> Vec<String> {
    let mut missing = Vec::new();
    let pictures = request
        .messages
        .iter_mut()
        .flat_map(|message| -> Vec<&mut Picture> {
            match message {
                Message::ToolResults { results } => results
                    .iter_mut()
                    .flat_map(|result| &mut result.pictures)
                    .collect(),
                Message::User { pictures, .. } => pictures.iter_mut().collect(),
                Message::Assistant { .. } => Vec::new(),
            }
        });
    for picture in pictures {
        let saved = &picture.saved;
        match read_unchanged(
            &session_folder.join(&saved.file),
            saved.bytes,
            &saved.sha256,
        ) {
            Some(bytes) => picture.bytes = bytes.into(),
            None if missing.contains(&saved.file) => {}
            None => missing.push(saved.file.clone()),
        }
    }
    missing
}
