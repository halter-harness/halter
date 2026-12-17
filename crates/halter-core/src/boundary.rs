//! The boundary around a session's commands, as line 0 of the record describes it.
//!
//! These are plain records of what a session ran under. The policy reader, the sandbox and the
//! proxy fill them in; a reader of the record learns from them how a run was contained.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The boundary a session's commands ran under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Boundary {
    /// Which sandbox holds the commands.
    pub sandbox: SandboxSetting,
    /// What happens to a call that needs a decision.
    pub when_asked: WhenAsked,
    /// The sandbox program and its version, or none in the `outside` setting.
    pub sandbox_tool: Option<SandboxTool>,
    /// The folders a command may write, after links are followed.
    pub writable: Vec<String>,
    /// The paths inside the writable folders that a command may read and may not write.
    pub protected: Vec<String>,
    /// The paths a command can neither read nor write.
    pub hidden: Vec<String>,
    /// The hosts a command may reach through the proxy, each an exact name or `*.` and a domain.
    pub allowed_hosts: Vec<String>,
    /// The user's and the project's rules, each with the file it came from.
    pub rules: Vec<BoundaryRule>,
    /// The policy files that were read, each with its SHA-256.
    pub policy_files: Vec<PolicyFile>,
    /// The names of the environment variables a command starts with, held back and granted.
    pub environment: EnvironmentNames,
}

/// Which sandbox holds a session's commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SandboxSetting {
    /// The operating system's sandbox, the proxy and a clean environment.
    Os,
    /// A container or a virtual machine around Halter is the boundary, so Halter adds none.
    Outside,
}

/// What happens to a call that needs a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WhenAsked {
    /// A person at the terminal is asked.
    Ask,
    /// The process writes the question and exits, and a resume carries the decision.
    Wait,
    /// The call is refused and the run goes on, as a benchmark run has nobody to ask.
    Refuse,
}

/// The program that builds the sandbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SandboxTool {
    /// Its name, such as `bubblewrap` or `sandbox-exec`.
    pub name: String,
    /// Its version as the program reports it, or `unknown` when it reports none.
    pub version: String,
}

/// One of the user's or the project's rules, and the file it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BoundaryRule {
    /// What the rule does.
    #[serde(flatten)]
    pub rule: Rule,
    /// The policy file that holds the rule.
    pub from: String,
}

/// What a rule does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "rule", rename_all = "snake_case")]
pub enum Rule {
    /// A path inside the workspace that commands and edits may not write.
    Frozen {
        /// The path, after links are followed.
        path: String,
    },
    /// A host the proxy refuses, even when the allowed hosts name it.
    RefusedHost {
        /// The host, an exact name or `*.` and a domain.
        host: String,
    },
    /// A command that starts with these words is refused with no question.
    Refuse {
        /// The first words of the command.
        words: Vec<String>,
    },
    /// A command that starts with these words needs a decision.
    Ask {
        /// The first words of the command.
        words: Vec<String>,
    },
}

/// A policy file that was read when the session started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyFile {
    /// Its path.
    pub path: String,
    /// The SHA-256 of its bytes, in lowercase hex.
    pub sha256: String,
}

/// The names of the environment variables a command starts with, and of those held back.
///
/// Only names are kept, never values, since a held-back variable may hold a secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EnvironmentNames {
    /// The variables passed to every command, granted ones left out.
    pub passed: Vec<String>,
    /// The variables in Halter's environment that no command receives.
    pub held_back: Vec<String>,
    /// The credentials the user granted to the session by name.
    pub granted: Vec<String>,
}
