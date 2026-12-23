//! The tool with which the model proposes a note about the project, and what a session holds it to.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::event::{Entry, Line, ToolStatus};
use crate::notes::{MAX_NOTE_CHARACTERS, NoteText};
use crate::tool::ToolSpec;
use crate::tool_findings::has_outside_text;
use crate::unseen_characters::first_unseen;
use crate::workspace_path::WorkspacePath;

/// The name the model knows the tool by.
pub const PROPOSE_NOTE: &str = "propose_note";

/// The most files and folders one proposed note may be about.
pub const MOST_PATHS: usize = 3;

/// The most notes the model may propose in a session, on every branch of its record.
const MOST_PROPOSALS: usize = 3;

/// The result of a proposal past the most that a session may make.
pub(crate) const REFUSED_PROPOSAL_LIMIT: &str = "Halter refused this call: 3 notes were proposed \
    in this session, which is the most. Nothing was written. Tell the user what you would note.";

/// The result of a proposal in a session that read text from outside. What a command downloads
/// doesn't count, since nearly every session installs or fetches something.
pub(crate) const REFUSED_PROPOSAL_AFTER_OUTSIDE_TEXT: &str = "Halter refused this call: this \
    session has used the web or an MCP server, whose text must not end up in a note. Nothing \
    was written. Tell the user what you would note, and they can keep it with /remember.";

/// A note as the model proposes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// What it says.
    pub text: NoteText,
    /// The files and folders it is about, at most [`MOST_PATHS`].
    pub about: Vec<WorkspacePath>,
}

/// The input of the tool.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    text: String,
    #[serde(default)]
    about: Vec<String>,
}

impl Proposal {
    /// What the model is told about the tool.
    pub fn tool_spec() -> ToolSpec {
        let mut input_schema = json!({
            "type": "object",
            "properties": {
                "text": {"type": "string", "maxLength": MAX_NOTE_CHARACTERS},
                "about": {
                    "type": "array",
                    "items": {"type": "string"},
                    "maxItems": MOST_PATHS,
                    "description": "Paths in the workspace that the note is about, if any. Once \
                        one is gone, the note is no longer used."
                }
            },
            "required": ["text"],
            "additionalProperties": false
        });
        // A request's hash covers the bytes of the specs, so their fields have one order.
        input_schema.sort_all_objects();
        ToolSpec {
            name: PROPOSE_NOTE.to_owned(),
            description: "Propose a one-line note about this project for later sessions: a \
                command that works, the place where something lives, or a rule the user stated. \
                Never a report of what you did. The user decides whether it is kept. At most 3 a \
                session."
                .to_owned(),
            input_schema,
        }
    }

    /// The note that `input` proposes, or what is wrong with it.
    pub fn read(input: &Value) -> Result<Proposal, String> {
        let Input { text, about } = Input::deserialize(input).map_err(|error| error.to_string())?;
        let text = NoteText::new(&text).map_err(|problem| problem.to_string())?;
        if about.len() > MOST_PATHS {
            return Err(format!(
                "the note is about {} paths, and {MOST_PATHS} is the most",
                about.len()
            ));
        }
        let about: Result<Vec<_>, _> = about.iter().map(|path| named(path)).collect();
        Ok(Proposal {
            text,
            about: about?,
        })
    }
}

/// The path in the workspace that `path` names.
fn named(path: &str) -> Result<WorkspacePath, String> {
    // The user reads the path before the yes, so all of it has to show.
    if let Some(character) = first_unseen(path) {
        return Err(format!(
            "a path holds the character U+{:04X}, which does not show on a screen",
            u32::from(character)
        ));
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    WorkspacePath::new(path)
        .ok_or_else(|| format!("{path:?} is not a path below the workspace's folder"))
}

/// The status and the text of the result when a proposal with `input` can't be written after what
/// the record's `lines` hold, or none when it can.
pub(crate) fn refusal(input: &Value, lines: &[Line]) -> Option<(ToolStatus, String)> {
    let refused = |text: &str| Some((ToolStatus::RefusedByBoundary, text.to_owned()));
    if has_outside_text(lines) {
        return refused(REFUSED_PROPOSAL_AFTER_OUTSIDE_TEXT);
    }
    if let Err(problem) = Proposal::read(input) {
        let text = format!("the input does not fit the {PROPOSE_NOTE} tool: {problem}");
        return Some((ToolStatus::Rejected, text));
    }
    if proposed_in(lines) >= MOST_PROPOSALS {
        return refused(REFUSED_PROPOSAL_LIMIT);
    }
    None
}

/// How many notes the record's `lines` say were proposed. One that may have been written counts.
fn proposed_in(lines: &[Line]) -> usize {
    let mut proposed = 0;
    // Calls run one at a time, so a result is that of the call started last.
    let mut is_running = false;
    for line in lines {
        match &line.entry {
            Entry::ToolCallStarted { name, .. } => is_running = name == PROPOSE_NOTE,
            Entry::ToolCallFinished { status, .. } => {
                let is_written = matches!(status, ToolStatus::Completed | ToolStatus::Unknown);
                if std::mem::take(&mut is_running) && is_written {
                    proposed += 1;
                }
            }
            _ => {}
        }
    }
    proposed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: &Value) -> Result<Proposal, String> {
        Proposal::read(input)
    }

    #[test]
    fn a_proposal_has_the_text_of_a_note_and_up_to_three_paths_of_the_workspace() {
        let input = json!({
            "text": " Tests need the database first. ",
            "about": ["tests/conftest.py", "db/", "größe.md"]
        });
        let paths = ["tests/conftest.py", "db", "größe.md"];
        assert_eq!(
            read(&input),
            Ok(Proposal {
                text: NoteText::new("Tests need the database first.").unwrap(),
                about: paths.map(|path| WorkspacePath::new(path).unwrap()).to_vec(),
            })
        );
        assert_eq!(read(&json!({"text": "Short."})).unwrap().about, []);
    }

    #[test]
    fn a_proposal_that_can_not_be_a_note_is_told_why() {
        for (input, why) in [
            (json!({}), "missing field `text`"),
            (json!({"text": "a", "by": "user"}), "unknown field `by`"),
            (json!({"text": "a\nb"}), "a note is one line"),
            (json!({"text": "a\u{202e}b"}), "U+202E"),
            (json!({"text": "a".repeat(301)}), "has 301 characters"),
            (
                json!({"text": "a", "about": ["a", "b", "c", "d"]}),
                "about 4 paths",
            ),
            (json!({"text": "a", "about": ["zone\u{202e}s"]}), "U+202E"),
            (json!({"text": "a", "about": ["../b"]}), "\"../b\" is not"),
            (json!({"text": "a", "about": ["/etc"]}), "\"/etc\" is not"),
            (json!({"text": "a", "about": ["/"]}), "\"\" is not"),
        ] {
            let problem = read(&input).unwrap_err();
            assert!(problem.contains(why), "{input}: {problem}");
        }
    }
}
