//! What a server answers to one call, in Halter's own plain types.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::model::{
    CallToolResult, ContentBlock, CustomResult, Resource, ResourceContents, ServerResult,
};
use serde_json::{Value, json};

/// What the model reads in place of content that Halter has no reader for.
const UNKNOWN_CONTENT: &str = "[The server sent a kind of content that Halter does not know.]";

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
        if let Some(value) = result.structured_content
            && !repeats(&parts, &value)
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

fn unknown_part() -> AnswerPart {
    AnswerPart::Text(UNKNOWN_CONTENT.to_owned())
}

/// Whether the text of `parts` already says all that the structured `value` does.
///
/// The protocol asks a server to repeat its structured result as text. Some libraries put a
/// result that is no object under the one key `result`, and send a list as one text per item.
fn repeats(parts: &[AnswerPart], value: &Value) -> bool {
    let texts: Vec<&str> = parts
        .iter()
        .filter_map(|part| match part {
            AnswerPart::Text(text) => Some(text.as_str()),
            AnswerPart::Binary { .. } => None,
        })
        .collect();
    let inner = match value.as_object() {
        Some(object) if object.len() == 1 => object.get("result"),
        _ => None,
    };
    let one_text_says = |wanted: &Value| texts.iter().any(|text| says(text, wanted));
    let one_text_per_item = |items: &Vec<Value>| {
        items.len() == texts.len()
            && items
                .iter()
                .zip(&texts)
                .all(|(item, text)| says(text, item))
    };
    one_text_says(value)
        || inner.is_some_and(one_text_says)
        || inner
            .and_then(Value::as_array)
            .is_some_and(one_text_per_item)
}

/// Whether `text` is `value`, as plain text or written as JSON.
fn says(text: &str, value: &Value) -> bool {
    value.as_str() == Some(text)
        || serde_json::from_str::<Value>(text).is_ok_and(|parsed| parsed == *value)
}

/// Reads a result that the library could not. When only some of its content is of a kind the
/// library does not know, that content is replaced and the rest is kept, since the call was
/// made and answered.
pub(crate) fn with_readable_content(mut result: Value) -> ServerResult {
    if let Some(blocks) = result.get_mut("content").and_then(Value::as_array_mut) {
        for block in blocks {
            if serde_json::from_value::<ContentBlock>(block.clone()).is_err() {
                *block = json!({ "type": "text", "text": UNKNOWN_CONTENT });
            }
        }
        if let Ok(result) = serde_json::from_value(result.clone()) {
            return ServerResult::CallToolResult(result);
        }
    }
    ServerResult::CustomResult(CustomResult(result))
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
