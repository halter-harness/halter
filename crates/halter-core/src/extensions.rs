//! What a session has beyond the two built-in tools, as line 0 of the record describes it.
//!
//! These are plain records of what the user set up and approved. The list is fixed when the
//! session starts, so the start of every request stays the same.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::tool_word::ToolWord;

/// The extensions of one session. Each list is left out of the line when it is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Extensions {
    /// The MCP servers whose tools the model is offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<OfferedServer>,
    /// The search service that answers the web tools, or none when they are not offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SearchService")]
    pub search: Option<SearchService>,
    /// The scripts that run before and after calls, in the order they run, without those that
    /// were switched off when the session started.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<SetHook>,
    /// The skills the user approved, as they were copied when the session started.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<OfferedSkill>,
    /// The notes sent with the first message, in the order they are sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<SentNote>,
}

impl Extensions {
    /// These, or none when nothing is set up, which is how line 0 has them.
    pub fn if_any(self) -> Option<Extensions> {
        (self != Extensions::default()).then_some(self)
    }
}

/// An MCP server and the tools it offers in the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfferedServer {
    /// The name the user gave it in the policy file.
    pub name: String,
    /// The SHA-256 of everything the user approved about it, in lowercase hex: its files, its
    /// settings and its tools' texts.
    pub pin_sha256: String,
    /// Its tools that the model is offered. Line 0's `tools` holds their texts.
    pub tools: Vec<OfferedTool>,
}

/// One tool of a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfferedTool {
    /// The name the model calls it by, such as `github__get_issue`.
    pub name: String,
    /// The server's own name for it, such as `get_issue`.
    pub tool: String,
    /// The user's word on it.
    pub word: ToolWord,
}

/// A service that answers `web_search` and `web_fetch`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchService {
    /// Parallel's public search server.
    #[default]
    Parallel,
}

/// A script the user set to run around calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetHook {
    /// When it runs.
    pub when: HookTime,
    /// The names of the tools whose calls it runs for.
    pub tools: Vec<String>,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// The SHA-256 of everything the user approved about it, in lowercase hex.
    pub pin_sha256: String,
}

/// When a hook runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HookTime {
    /// Before a call. The call runs only when the hook ends with exit status 0.
    BeforeCall,
    /// After a call has run.
    AfterCall,
}

/// How a hook ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HookEnding {
    /// It exited with this status.
    Exited {
        /// The exit status.
        code: i32,
    },
    /// A signal that Halter did not send stopped it.
    Signalled {
        /// The signal's number.
        signal: i32,
    },
    /// It ran past its time limit and was stopped.
    TimedOut,
    /// The prompt was cancelled while it ran, and it was stopped.
    Cancelled,
    /// It never ran.
    NotStarted {
        /// Why not, such as a file that is missing or no longer as the user approved it.
        reason: String,
    },
}

/// Follows the word "it", and ends without a full stop.
impl fmt::Display for HookEnding {
    fn fmt(&self, words: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HookEnding::Exited { code } => write!(words, "ended with exit status {code}"),
            HookEnding::Signalled { signal } => write!(words, "was ended by signal {signal}"),
            HookEnding::TimedOut => write!(words, "ran out of time"),
            HookEnding::Cancelled => write!(words, "was stopped"),
            HookEnding::NotStarted { reason } => write!(words, "could not run: {reason}"),
        }
    }
}

/// A skill the user approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfferedSkill {
    /// Its name, which is also its folder's name.
    pub name: String,
    /// What its author says it is for.
    pub description: String,
    /// Where it was found.
    pub from: SkillPlace,
    /// The SHA-256 of its whole folder, in lowercase hex.
    pub pin_sha256: String,
}

/// Where a skill was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SkillPlace {
    /// `.agents/skills/` in the workspace.
    Workspace,
    /// `~/.agents/skills/`, the user's own.
    Home,
    /// Inside the Halter binary.
    Halter,
}

/// A note about the project, as the model was sent it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentNote {
    /// The day it was written, as `YYYY-MM-DD`.
    pub date: String,
    /// The note, one line.
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_set_up_is_none_and_a_single_note_is_not() {
        assert_eq!(Extensions::default().if_any(), None);
        let one = Extensions {
            notes: vec![SentNote {
                date: "2027-01-10".to_owned(),
                text: "Use tabs.".to_owned(),
            }],
            ..Extensions::default()
        };
        assert_eq!(one.clone().if_any(), Some(one));
    }
}
