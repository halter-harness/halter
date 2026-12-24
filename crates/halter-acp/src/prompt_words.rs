//! The text of a prompt the editor sends, with the files and links attached to it.

use std::fmt::Write as _;

use agent_client_protocol::v1::schema::{ContentBlock, EmbeddedResourceResource};
use halter_core::attached_files::{Attached, with_attached};
use halter_core::called_skill::with_skill;
use url::Url;

use crate::connection::CallableSkill;

/// Why a prompt could not be turned into text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PromptProblem {
    /// It holds a sound or another kind of block Halter did not say it takes.
    #[error(
        "Halter takes text, links, text files and pictures, and the prompt holds something else"
    )]
    NotTaken,
    /// It holds no word and no attachment.
    #[error("the prompt is empty")]
    Empty,
}

/// Something that came with a prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PromptPart {
    /// A link or a text file.
    Named(Attached),
    /// A picture, whose bytes are in base64 and not read yet.
    Picture { name: String, data: String },
}

/// A prompt as the editor sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PromptWords {
    /// All of its text, ready for the model.
    Text(String),
    /// The user's words, and what each number in them stands for. Its pictures have to be read
    /// first.
    WithPictures {
        words: String,
        parts: Vec<PromptPart>,
    },
}

/// Puts the blocks of a prompt together: the user's words, with a number in the place of each file,
/// link and picture, and after them what each number stands for.
pub(crate) fn prompt_words(blocks: Vec<ContentBlock>) -> Result<PromptWords, PromptProblem> {
    let mut words = String::new();
    let mut parts = Vec::new();
    for block in blocks {
        let number = parts.len() + 1;
        parts.push(match block {
            ContentBlock::Text(text) => {
                words.push_str(&text.text);
                continue;
            }
            ContentBlock::ResourceLink(link) => PromptPart::Named(Attached {
                name: link.name,
                uri: link.uri,
                text: None,
            }),
            ContentBlock::Resource(resource) => match resource.resource {
                EmbeddedResourceResource::TextResourceContents(file) => {
                    PromptPart::Named(Attached {
                        name: last_part(&file.uri).to_owned(),
                        uri: file.uri,
                        text: Some(file.text),
                    })
                }
                _ => return Err(PromptProblem::NotTaken),
            },
            ContentBlock::Image(picture) => PromptPart::Picture {
                name: picture_name(picture.uri.as_deref(), number),
                data: picture.data,
            },
            _ => return Err(PromptProblem::NotTaken),
        });
        // Writing to a String cannot fail.
        let _ = write!(words, "[{number}]");
    }
    if words.trim().is_empty() {
        return Err(PromptProblem::Empty);
    }
    let named: Option<Vec<Attached>> = parts
        .iter()
        .map(|part| match part {
            PromptPart::Named(named) => Some(named.clone()),
            PromptPart::Picture { .. } => None,
        })
        .collect();
    Ok(match named {
        Some(named) => PromptWords::Text(with_attached(&words, &named)),
        None => PromptWords::WithPictures { words, parts },
    })
}

/// What the picture with this `number` is called: the path of its file, when the editor gave one. The
/// name alone could be that of another file in the project. Another address can hold the whole picture,
/// so it names nothing.
fn picture_name(uri: Option<&str>, number: usize) -> String {
    uri.and_then(|uri| Url::parse(uri).ok())
        .filter(|address| address.scheme() == "file")
        .and_then(|address| address.to_file_path().ok())
        .map_or_else(
            || format!("picture-{number}"),
            |path| path.display().to_string(),
        )
}

/// The `words` of a prompt with the skill they call, when they begin with a slash and its name.
pub(crate) fn with_called_skill(words: String, skills: &[CallableSkill]) -> String {
    // The number of what follows can touch the name, which holds no bracket itself.
    let called = words
        .split(|c: char| c.is_whitespace() || c == '[')
        .find(|word| !word.is_empty())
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
        prompt_words(blocks).map(|prompt| match prompt {
            PromptWords::Text(text) => text,
            PromptWords::WithPictures { .. } => panic!("{prompt:?}"),
        })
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

        // An editor may send the picture right behind the name.
        let touching = with_called_skill("/pdf[1]".to_owned(), &skills);
        assert!(
            touching.starts_with("/pdf[1]\n\n<called_skill"),
            "{touching}"
        );

        for other in ["/pdfs go", "[1]/pdf", "use /pdf", "/", "pdf"] {
            assert_eq!(with_called_skill(other.to_owned(), &skills), other);
        }
    }

    #[test]
    fn a_prompt_with_nothing_in_it_or_with_a_sound_is_refused() {
        for blocks in [json!([]), json!([{"type": "text", "text": " \n"}])] {
            assert_eq!(words(blocks), Err(PromptProblem::Empty));
        }
        let sound = json!({"type": "audio", "mimeType": "audio/wav", "data": "aGk="});
        let packed =
            json!({"type": "resource", "resource": {"uri": "file:///a.zip", "blob": "aGk="}});
        for block in [sound, packed] {
            let blocks = json!([{"type": "text", "text": "Look."}, block]);
            assert_eq!(words(blocks), Err(PromptProblem::NotTaken));
        }
    }
}
