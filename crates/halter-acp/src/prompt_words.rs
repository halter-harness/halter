//! The text of a prompt the editor sends, with the files and links attached to it.

use std::fmt::Write as _;

use agent_client_protocol::v1::schema::{ContentBlock, EmbeddedResourceResource};

/// Why a prompt could not be turned into text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PromptProblem {
    /// It holds a picture, a sound or another kind of block Halter did not say it takes.
    #[error("Halter takes text, links and text files, and the prompt holds something else")]
    NotText,
    /// It holds no word and no attachment.
    #[error("the prompt is empty")]
    Empty,
}

/// The text the model is sent for the blocks of a prompt: the user's words with each link in its
/// place, and after them the text of each attached file.
pub(crate) fn prompt_words(blocks: &[ContentBlock]) -> Result<String, PromptProblem> {
    let mut words = String::new();
    let mut attached = String::new();
    for block in blocks {
        match block {
            ContentBlock::Text(text) => words.push_str(&text.text),
            ContentBlock::ResourceLink(link) => push_link(&mut words, &link.name, &link.uri),
            ContentBlock::Resource(resource) => match &resource.resource {
                EmbeddedResourceResource::TextResourceContents(file) => {
                    push_link(&mut words, last_part(&file.uri), &file.uri);
                    // Writing to a String cannot fail.
                    let _ = write!(
                        attached,
                        "\n\n<attached uri=\"{}\">\n{}\n</attached>",
                        file.uri, file.text
                    );
                }
                _ => return Err(PromptProblem::NotText),
            },
            _ => return Err(PromptProblem::NotText),
        }
    }
    words.push_str(&attached);
    if words.trim().is_empty() {
        return Err(PromptProblem::Empty);
    }
    Ok(words)
}

fn push_link(words: &mut String, name: &str, uri: &str) {
    // Writing to a String cannot fail.
    let _ = write!(words, "[{name}]({uri})");
}

/// The last part of an address, such as `main.rs` for `file:///home/dev/shop/main.rs`.
fn last_part(uri: &str) -> &str {
    uri.trim_end_matches('/').rsplit('/').next().unwrap_or(uri)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn words(blocks: Value) -> Result<String, PromptProblem> {
        let blocks: Vec<ContentBlock> = serde_json::from_value(blocks).unwrap();
        prompt_words(&blocks)
    }

    #[test]
    fn a_link_stays_in_its_place_and_a_files_text_follows_the_words() {
        let blocks = json!([
            {"type": "text", "text": "Compare "},
            {"type": "resource_link", "name": "old.py", "uri": "file:///work/shop/old.py"},
            {"type": "text", "text": " with "},
            {"type": "resource", "resource": {"uri": "file:///work/shop/new.py", "text": "tax = 2"}},
            {"type": "text", "text": "."},
        ]);
        assert_eq!(
            words(blocks).unwrap(),
            "Compare [old.py](file:///work/shop/old.py) with [new.py](file:///work/shop/new.py).\
             \n\n<attached uri=\"file:///work/shop/new.py\">\ntax = 2\n</attached>"
        );
    }

    #[test]
    fn a_prompt_with_nothing_in_it_or_with_a_picture_is_refused() {
        for blocks in [json!([]), json!([{"type": "text", "text": " \n"}])] {
            assert_eq!(words(blocks), Err(PromptProblem::Empty));
        }
        let picture = json!({"type": "image", "mimeType": "image/png", "data": "aGk="});
        let packed =
            json!({"type": "resource", "resource": {"uri": "file:///a.zip", "blob": "aGk="}});
        for block in [picture, packed] {
            let blocks = json!([{"type": "text", "text": "Look."}, block]);
            assert_eq!(words(blocks), Err(PromptProblem::NotText));
        }
    }
}
