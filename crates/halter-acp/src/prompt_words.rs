//! The text of a prompt the editor sends, with the files and links attached to it.

use std::fmt::Write as _;

use agent_client_protocol::v1::schema::{ContentBlock, EmbeddedResourceResource};
use halter_core::attached_files::{Attached, with_attached};
use halter_core::called_skill::with_skill;

use crate::connection::CallableSkill;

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

/// The text the model is sent for the blocks of a prompt: the user's words, with a number in the
/// place of each file and link, and after them what each number stands for.
pub(crate) fn prompt_words(blocks: &[ContentBlock]) -> Result<String, PromptProblem> {
    let mut words = String::new();
    let mut attached = Vec::new();
    for block in blocks {
        let (name, uri, text) = match block {
            ContentBlock::Text(text) => {
                words.push_str(&text.text);
                continue;
            }
            ContentBlock::ResourceLink(link) => (link.name.as_str(), &link.uri, None),
            ContentBlock::Resource(resource) => match &resource.resource {
                EmbeddedResourceResource::TextResourceContents(file) => {
                    (last_part(&file.uri), &file.uri, Some(file.text.clone()))
                }
                _ => return Err(PromptProblem::NotText),
            },
            _ => return Err(PromptProblem::NotText),
        };
        attached.push(Attached {
            name: name.to_owned(),
            uri: uri.clone(),
            text,
        });
        // Writing to a String cannot fail.
        let _ = write!(words, "[{}]", attached.len());
    }
    if words.trim().is_empty() {
        return Err(PromptProblem::Empty);
    }
    Ok(with_attached(&words, &attached))
}

/// The `words` of a prompt with the skill they call, when they begin with a slash and its name.
pub(crate) fn with_called_skill(words: String, skills: &[CallableSkill]) -> String {
    let called = words
        .split_whitespace()
        .next()
        .and_then(|first| first.strip_prefix('/'));
    match skills
        .iter()
        .find(|skill| Some(skill.name.as_str()) == called)
    {
        Some(skill) => with_skill(&words, &skill.name, &skill.instructions),
        None => words,
    }
}

/// The last part of an address, such as `main.rs` for `file:///home/dev/shop/main.rs`.
fn last_part(uri: &str) -> &str {
    uri.trim_end_matches('/').rsplit('/').next().unwrap_or(uri)
}

#[cfg(test)]
mod tests {
    use halter_core::attached_files::own_words;
    use serde_json::{Value, json};

    use super::*;

    fn words(blocks: Value) -> Result<String, PromptProblem> {
        let blocks: Vec<ContentBlock> = serde_json::from_value(blocks).unwrap();
        prompt_words(&blocks)
    }

    #[test]
    fn a_link_and_a_file_leave_their_number_in_the_words_and_follow_them() {
        let blocks = json!([
            {"type": "text", "text": "Compare "},
            {"type": "resource_link", "name": "old.py", "uri": "file:///work/shop/old.py"},
            {"type": "text", "text": " with "},
            {"type": "resource", "resource": {"uri": "file:///work/shop/new.py", "text": "tax = 2"}},
            {"type": "text", "text": "."},
        ]);
        assert_eq!(
            words(blocks).unwrap(),
            "Compare [1] with [2].\n\n<attached_files>\n\
             [1] \"old.py\" at \"file:///work/shop/old.py\"\n\
             [2] \"new.py\" at \"file:///work/shop/new.py\"\n\
             <file number=\"2\">\ntax = 2\n</file>\n\
             </attached_files>"
        );
    }

    #[test]
    fn a_prompt_that_starts_with_a_skills_name_calls_it_and_what_is_attached_stays() {
        let pdf = CallableSkill {
            name: "pdf".to_owned(),
            description: "Fills in forms.".to_owned(),
            instructions: "Run fill.py.".to_owned(),
        };
        let blocks = json!([
            {"type": "text", "text": "/pdf fill in "},
            {"type": "resource_link", "name": "form.pdf", "uri": "file:///work/shop/form.pdf"},
        ]);
        let skills = [pdf];
        let called = with_called_skill(words(blocks).unwrap(), &skills);
        assert!(called.starts_with("/pdf fill in [1]\n\n<attached_files>\n[1] \"form.pdf\""));
        assert!(
            called.ends_with("\n\nRun fill.py.\n</called_skill>"),
            "{called}"
        );
        assert_eq!(own_words(&called), "/pdf fill in [1]");

        for other in ["/pdfs go", "use /pdf", "/", "pdf"] {
            assert_eq!(with_called_skill(other.to_owned(), &skills), other);
        }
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
