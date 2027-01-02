//! The tool calls in a reply, each checked against its tool before anything runs.

use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use crate::job_input::{JOB, JobInput};
use crate::listed_keys::ListedKeys;
use crate::model::Block;
use crate::tool::edit::EditInput;

/// A shell command's time limit when the call sets none.
pub(crate) const SHELL_DEFAULT_SECONDS: u64 = 120;

/// The longest time limit a call may set for a shell command.
pub(crate) const SHELL_MOST_SECONDS: u64 = 3_600;

/// One tool call from a reply, with what checking it found.
#[derive(Debug)]
pub(crate) struct Call {
    /// The id the provider gave the call.
    pub(crate) id: String,
    /// The tool the model named.
    pub(crate) name: String,
    /// What to run, or why nothing runs.
    pub(crate) checked: Checked,
}

/// A call that fits one of the tools, or the reason it does not.
#[derive(Debug)]
pub(crate) enum Checked {
    /// A shell command and its own time limit.
    Shell {
        /// The input as the model wrote it, for the intent line.
        input: serde_json::Value,
        /// The command.
        command: String,
        /// The command's own time limit.
        limit: Duration,
        /// The granted credentials the call lists, which the command gets.
        grants: ListedKeys,
    },
    /// An edit.
    Edit {
        /// The input for the intent line and the hooks, under the edit tool's own field names.
        input: serde_json::Value,
        /// The edit asked for.
        edit: EditInput,
    },
    /// A call to the job tool. The session knows whether it offers it.
    Job {
        /// The input as the model wrote it, for the intent line.
        input: serde_json::Value,
        /// What it asks for, or what is wrong with the input.
        asked: Result<JobInput, String>,
    },
    /// A call to a tool beyond these. The session knows whether it has one by that name.
    Other {
        /// The input as the model wrote it.
        input: serde_json::Value,
    },
    /// Nothing runs, for the reason given, which the model is shown.
    Rejected(String),
}

impl Checked {
    /// Why a new call to the shell or the edit tool must not run, or `None` when it may. Reading a
    /// list takes its items for the fields in their order. A hook looks for a field by its name,
    /// so it would let through what it is there to stop.
    ///
    /// [`check`] lets such a call pass, since the record of an earlier session may hold one that ran.
    pub(crate) fn has_no_names(&self, tool: &str) -> Option<String> {
        match self {
            Checked::Shell { input, .. } | Checked::Edit { input, .. } if !input.is_object() => {
                Some(format!(
                    "the input does not fit the {tool} tool: it is not a JSON object"
                ))
            }
            Checked::Shell { .. }
            | Checked::Edit { .. }
            | Checked::Job { .. }
            | Checked::Other { .. }
            | Checked::Rejected(_) => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShellInput {
    command: String,
    timeout_seconds: Option<u64>,
    // Only the `os` setting's spec offers it. A call that lists a name in another setting
    // is refused by the gate, since that session has no grants.
    #[serde(default)]
    grants: Vec<String>,
}

/// The tool calls in a reply, in the order the model wrote them, each checked.
pub(crate) fn calls(blocks: &[Block]) -> Vec<Call> {
    let mut calls = Vec::new();
    for block in blocks {
        match block {
            Block::Text { .. } => {}
            Block::ToolCall { id, name, input } => calls.push(Call {
                id: id.clone(),
                name: name.clone(),
                checked: check(name, input),
            }),
            // The adapters send such a call back with an empty input, since a server may refuse
            // the broken text, so the result quotes the text for the model to see its mistake.
            Block::MalformedToolCall {
                id,
                name,
                arguments,
                error,
            } => calls.push(Call {
                id: id.clone(),
                name: name.clone(),
                checked: Checked::Rejected(format!(
                    "the input for {name} is not valid JSON: {error}. The input was: {arguments}"
                )),
            }),
        }
    }
    calls
}

pub(crate) fn check(name: &str, input: &serde_json::Value) -> Checked {
    let unfit = |error: serde_json::Error| {
        Checked::Rejected(format!("the input does not fit the {name} tool: {error}"))
    };
    match name {
        "shell" => match ShellInput::deserialize(input) {
            Err(error) => unfit(error),
            Ok(shell) => {
                let seconds = shell.timeout_seconds.unwrap_or(SHELL_DEFAULT_SECONDS);
                if !(1..=SHELL_MOST_SECONDS).contains(&seconds) {
                    return Checked::Rejected(format!(
                        "timeout_seconds must be from 1 to {SHELL_MOST_SECONDS}"
                    ));
                }
                let grants = match ListedKeys::read(shell.grants) {
                    Ok(grants) => grants,
                    Err(problem) => return Checked::Rejected(problem),
                };
                Checked::Shell {
                    input: input.clone(),
                    command: shell.command,
                    limit: Duration::from_secs(seconds),
                    grants,
                }
            }
        },
        "edit" => match EditInput::deserialize(input) {
            Err(error) => unfit(error),
            Ok(edit) => Checked::Edit {
                input: under_own_names(input, &edit),
                edit,
            },
        },
        JOB => Checked::Job {
            asked: JobInput::read(input),
            input: input.clone(),
        },
        _ => Checked::Other {
            input: input.clone(),
        },
    }
}

/// The input of `edit` under the edit tool's own field names. A hook that guards a file looks for
/// `path`, and must find it whatever name the model gave the field. An input that is not an object
/// stays as it is, for [`Checked::has_no_names`] to refuse.
fn under_own_names(input: &serde_json::Value, edit: &EditInput) -> serde_json::Value {
    let own = json!({"path": edit.path, "old_text": edit.old_text, "new_text": edit.new_text});
    // An equal one is kept as it is, with its fields in the order the model wrote them.
    if input.is_object() && *input != own {
        own
    } else {
        input.clone()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_edit_is_read_under_the_names_other_harnesses_use() {
        let own = json!({"path": "a.py", "old_text": "1", "new_text": "2"});
        for names in [
            ["path", "old_text", "new_text"],
            ["file_path", "old_string", "new_string"],
            ["filePath", "oldString", "newString"],
            ["path", "old_str", "new_str"],
            ["path", "old_text", "content"],
            ["path", "old_text", "file_text"],
        ] {
            let checked = check(
                "edit",
                &json!({names[0]: "a.py", names[1]: "1", names[2]: "2"}),
            );
            let Checked::Edit { input, edit } = checked else {
                panic!("{names:?}: {checked:?}");
            };
            assert_eq!(input, own, "{names:?}");
            assert_eq!(serde_json::to_value(&edit).unwrap(), own, "{names:?}");
        }
    }

    #[test]
    fn an_edit_without_field_names_stays_one_that_must_not_run() {
        let checked = check("edit", &json!(["a.py", "1", "2"]));
        assert!(
            matches!(checked, Checked::Edit { .. }),
            "an old record may hold one"
        );
        assert!(checked.has_no_names("edit").is_some());
    }

    #[test]
    fn an_edit_that_could_mean_two_things_is_refused() {
        for (input, why) in [
            (
                json!({"path": "a", "file_path": "b", "new_text": "2"}),
                "duplicate field `path`",
            ),
            (
                json!({"path": "a", "old_text": "1", "new_text": "2", "replace_all": true}),
                "unknown field `replace_all`",
            ),
            (
                json!({"path": "a", "old_text": "1"}),
                "missing field `new_text`",
            ),
        ] {
            let Checked::Rejected(told) = check("edit", &input) else {
                panic!("{input} is refused");
            };
            assert!(told.contains(why), "{told}");
        }
    }

    #[test]
    fn a_call_in_an_old_record_is_read_though_its_input_is_a_list() {
        let checked = check("shell", &json!(["make", 60, []]));
        let Checked::Shell { command, .. } = &checked else {
            panic!("{checked:?}");
        };
        assert_eq!(command, "make");
        assert!(checked.has_no_names("shell").is_some());
    }
}
