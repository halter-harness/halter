//! The boundary around a session's commands, as line 0 of the record describes it.
//!
//! These are plain records of what a session ran under. The policy reader, the sandbox and the
//! proxy fill them in; a reader of the record learns from them how a run was contained.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::credential_files::CredentialFiles;
use crate::sandbox_setting::SandboxSetting;
use crate::when_asked::WhenAsked;

/// The boundary a session's commands ran under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Boundary {
    /// Which sandbox holds the commands.
    pub sandbox: SandboxSetting,
    /// Who answers a call that needs a decision. None only in a record written before the
    /// setting was recorded.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WhenAsked")]
    pub when_asked: Option<WhenAsked>,
    /// Whether nothing in the workspace could be changed, as `--read-only` asks. False in a
    /// record written before the setting existed.
    // Left out of the line when false, so a line written before the setting existed is
    // written back byte for byte.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// The sandbox program and its version, or none in the `outside` setting.
    pub sandbox_tool: Option<SandboxTool>,
    /// The folders a command may write, after links are followed.
    pub writable: Vec<String>,
    /// The paths inside the writable folders that a command may read and may not write.
    pub protected: Vec<String>,
    /// The paths a command can neither read nor write.
    pub hidden: Vec<String>,
    /// The hosts a command may reach through the proxy, as the policy wrote them.
    pub allowed_hosts: Vec<String>,
    /// Whether commands may reach the machine's own local ports directly, as a project table
    /// can allow. An allowed host named exactly may still lead there through the proxy.
    pub loopback: bool,
    /// The user's and the project's rules, each with the file it came from.
    pub rules: Vec<BoundaryRule>,
    /// The policy files that were read, each with its SHA-256.
    pub policy_files: Vec<PolicyFile>,
    /// The names of the environment variables a command starts with, held back and granted.
    pub environment: EnvironmentNames,
    /// The files in the workspace whose names usually mean they hold credentials, found when
    /// the session started. Empty in a record written before the search existed.
    #[serde(default)]
    pub credential_files: CredentialFiles,
    /// The reviewer that answers under the `review` setting, or none when no reviewer was set
    /// up for the session.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BoundaryReviewer")]
    pub reviewer: Option<BoundaryReviewer>,
}

impl Boundary {
    /// Halter's home, which the session's temporary folder in it gives away, or none when no
    /// sandbox gave the session `session_id` such a folder.
    #[must_use]
    pub fn halter_home(&self, session_id: &str) -> Option<&Path> {
        let temporary = Path::new("temp").join(session_id);
        self.writable
            .iter()
            .map(Path::new)
            .find(|folder| folder.ends_with(&temporary))
            .and_then(|folder| folder.ancestors().nth(2))
    }

    /// The folder where commands of the session `session_id` write the files of pages, or none when
    /// they have none.
    #[must_use]
    pub fn pages_folder(&self, session_id: &str) -> Option<&String> {
        let pages = self.halter_home(session_id)?.join("pages");
        self.writable
            .iter()
            .find(|folder| Path::new(folder).starts_with(&pages))
    }
}

/// The reviewer a session was set up with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BoundaryReviewer {
    /// The reviewer's profile file, as the policy names it.
    pub profile: String,
    /// The model the profile names.
    pub model: String,
    /// Whether it is the session's own model, which reviews its own commands less well.
    pub session_model: bool,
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
        /// The path, relative to the workspace.
        path: String,
    },
    /// A host the proxy refuses, even when the allowed hosts name it.
    RefusedHost {
        /// The host, as the policy wrote it.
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
    /// Those of them that commands get themselves. The others get a stand-in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handed_over: Vec<String>,
}
