//! What the model is told about each tool.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::job_input::job_spec;
use crate::sandbox_setting::SandboxSetting;

mod answered_files;
pub mod edit;
pub mod edit_step;
pub(crate) mod error_lines;
pub mod file_read;
pub(crate) mod first_and_last;
pub(crate) mod job_file;
pub mod job_output;
pub(crate) mod kept_ends;
pub mod live_output;
pub(crate) mod long_lines;
pub mod output_file;
pub(crate) mod recent_output;
pub mod script_read;
pub mod shell;

/// A tool as the model sees it: its name, what it does and the input it takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolSpec {
    /// The name the model calls the tool by.
    pub name: String,
    /// What the tool does, written for the model.
    pub description: String,
    /// A JSON Schema for the tool's input.
    pub input_schema: serde_json::Value,
}

/// The names of the tools every session has.
pub(crate) const BUILT_IN_TOOLS: [&str; 2] = ["shell", EDIT_TOOL];

/// The one that changes one file.
pub(crate) const EDIT_TOOL: &str = "edit";

/// The start of the shell tool's description, the same in every setting.
const SHELL_START: &str = "Run a command with bash in the project's root folder and return its \
    exit code and output. Each call is a new shell: `cd` and exported variables do not carry \
    over. Commands get no keyboard input.";

/// What the shell tool's description says of background jobs in the `outside` setting.
const JOBS_OUTSIDE: &str = "A job started with & keeps running after the call returns.";

/// What it says in the `os` setting, where the sandbox stops every job its command leaves.
const JOBS_IN_SANDBOX: &str = "A job started with & is stopped when the call returns, so start a \
    server and use it in the same command.";

/// What it says in the `os` setting of a session that has the job tool.
const JOBS_BESIDE_THE_JOB_TOOL: &str = "A job started with & is stopped when the call returns. \
    Start a server or anything else that has to keep running with the job tool.";

/// What the shell tool's description says of granted credentials in the `os` setting, where
/// the tool has the `grants` field.
const GRANTS_IN_SANDBOX: &str = "A command gets a credential the user granted only when grants \
    lists its name.";

/// The end of the shell tool's description, the same in every setting.
const SHELL_END: &str = "The time limit is 120 seconds unless timeout_seconds sets another, up \
    to 3600. Long output is shortened in the middle.";

/// The tools every session in `sandbox` offers, in the order the model sees them.
pub(crate) fn tool_specs(sandbox: SandboxSetting) -> Vec<ToolSpec> {
    in_one_order(vec![shell_spec(sandbox), edit_spec()])
}

/// The shell alone, as a helper in `sandbox` is offered it.
pub(crate) fn shell_alone(sandbox: SandboxSetting) -> Vec<ToolSpec> {
    in_one_order(vec![shell_spec(sandbox)])
}

/// The tools of Halter's own that a session in the `os` setting offers when the model can start
/// background jobs.
pub(crate) fn tool_specs_with_jobs() -> Vec<ToolSpec> {
    let shell = shell_spec_in_sandbox(JOBS_BESIDE_THE_JOB_TOOL);
    in_one_order(vec![shell, edit_spec(), job_spec()])
}

fn in_one_order(mut specs: Vec<ToolSpec>) -> Vec<ToolSpec> {
    for spec in &mut specs {
        // The specs' bytes are part of a request's hash, so their fields have one order.
        spec.input_schema.sort_all_objects();
    }
    specs
}

fn shell_spec(sandbox: SandboxSetting) -> ToolSpec {
    match sandbox {
        SandboxSetting::Os => shell_spec_in_sandbox(JOBS_IN_SANDBOX),
        SandboxSetting::Outside => ToolSpec {
            name: "shell".to_owned(),
            description: format!("{SHELL_START} {JOBS_OUTSIDE} {SHELL_END}"),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string"},
                    "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 3600}
                },
                "required": ["command"],
                "additionalProperties": false
            }),
        },
    }
}

/// The shell tool in the `os` setting, whose description says `about_jobs`.
fn shell_spec_in_sandbox(about_jobs: &str) -> ToolSpec {
    ToolSpec {
        name: "shell".to_owned(),
        description: format!("{SHELL_START} {about_jobs} {GRANTS_IN_SANDBOX} {SHELL_END}"),
        input_schema: json!({
            "type": "object",
            "properties": {
                "command": {"type": "string"},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 3600},
                "grants": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["command"],
            "additionalProperties": false
        }),
    }
}

fn edit_spec() -> ToolSpec {
    ToolSpec {
        name: EDIT_TOOL.to_owned(),
        description: "Replace one exact piece of text in a file. old_text must appear in the \
            file exactly once, so include enough surrounding lines to make it unique. To create \
            a file, give a path that does not exist and leave old_text empty."
            .to_owned(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "old_text": {"type": "string"},
                "new_text": {"type": "string"}
            },
            "required": ["path", "old_text", "new_text"],
            "additionalProperties": false
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256::sha256_hex;

    // Line 0 stores the specs, and a provider's prompt cache and reasoning checks depend on them
    // staying the same. A change to a tool's wording is an experiment, so this makes it a
    // deliberate one: put the new hash here when the specs change.
    #[test]
    fn the_tool_specs_are_pinned() {
        let json = serde_json::to_vec(&tool_specs(SandboxSetting::Outside)).unwrap();
        assert_eq!(
            sha256_hex(&json),
            "a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c"
        );
    }

    #[test]
    fn the_tool_specs_in_the_sandbox_are_pinned() {
        let json = serde_json::to_vec(&tool_specs(SandboxSetting::Os)).unwrap();
        assert_eq!(
            sha256_hex(&json),
            "2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3"
        );
    }
}
