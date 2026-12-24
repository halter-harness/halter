//! The tool calls in a reply, each checked against its tool before anything runs.

use std::time::Duration;

use serde::Deserialize;

use crate::job_input::{JOB, JobInput};
use crate::model::Block;
use crate::tool::edit::EditInput;

/// A shell command's time limit when the call sets none.
const SHELL_DEFAULT_SECONDS: u64 = 120;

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
        grants: Vec<String>,
    },
    /// An edit.
    Edit {
        /// The input as the model wrote it, for the intent line.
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
                Checked::Shell {
                    input: input.clone(),
                    command: shell.command,
                    limit: Duration::from_secs(seconds),
                    grants: shell.grants,
                }
            }
        },
        "edit" => match EditInput::deserialize(input) {
            Err(error) => unfit(error),
            Ok(edit) => Checked::Edit {
                input: input.clone(),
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
