//! What a server answers to one call, in Halter's own plain types.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::model::{CallToolResult, ContentBlock, Resource, ResourceContents};

/// A server's answer to one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// What the server sent, in its order. Every word of it is the server's.
    pub parts: Vec<AnswerPart>,
    /// Whether the server says that the call failed.
    pub is_error: bool,
}

/// One piece of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerPart {
    /// Text, for the model to read.
    Text(String),
    /// An image, a sound or another file, decoded.
    Binary {
        /// The kind of file, in the server's words, such as `image/png`.
        mime_type: String,
        /// The file itself.
        bytes: Vec<u8>,
    },
}

impl Answer {
    /// An answer that says only that the call failed, and why.
    pub(crate) fn failed(why: impl Into<String>) -> Self {
        Self {
            parts: vec![AnswerPart::Text(why.into())],
            is_error: true,
        }
    }

    pub(crate) fn from_result(result: CallToolResult) -> Self {
        let mut parts: Vec<_> = result.content.into_iter().map(read_block).collect();
        // A server repeats its structured result as text, for clients that read only text. The
        // structured one matters where it did not.
        if parts.is_empty()
            && let Some(value) = result.structured_content
        {
            parts.push(AnswerPart::Text(value.to_string()));
        }
        Self {
            parts,
            is_error: result.is_error == Some(true),
        }
    }
}

fn read_block(block: ContentBlock) -> AnswerPart {
    match block {
        ContentBlock::Text(text) => AnswerPart::Text(text.text),
        ContentBlock::Image(image) => decoded(&image.data, image.mime_type),
        ContentBlock::Audio(audio) => decoded(&audio.data, audio.mime_type),
        ContentBlock::Resource(embedded) => read_resource(embedded.resource),
        ContentBlock::ResourceLink(link) => AnswerPart::Text(link_line(&link)),
        _ => unknown_part(),
    }
}

fn read_resource(resource: ResourceContents) -> AnswerPart {
    match resource {
        ResourceContents::TextResourceContents { text, .. } => AnswerPart::Text(text),
        ResourceContents::BlobResourceContents {
            blob, mime_type, ..
        } => decoded(
            &blob,
            mime_type.unwrap_or_else(|| "application/octet-stream".to_owned()),
        ),
        _ => unknown_part(),
    }
}

/// The library may learn new kinds of content, and its types say so.
fn unknown_part() -> AnswerPart {
    AnswerPart::Text("[The server sent a kind of content that Halter does not know.]".to_owned())
}

fn decoded(data: &str, mime_type: String) -> AnswerPart {
    match STANDARD.decode(data) {
        Ok(bytes) => AnswerPart::Binary { mime_type, bytes },
        Err(_) => AnswerPart::Text(format!(
            "[The server sent a file of the kind {mime_type} that could not be decoded.]"
        )),
    }
}

/// A link's name and address. Halter does not read what is behind it.
fn link_line(link: &Resource) -> String {
    format!("{}: {}", link.name, link.uri)
}
