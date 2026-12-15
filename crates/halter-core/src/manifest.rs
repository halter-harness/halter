//! The run manifest: everything needed to know which code, settings and prompt a session used.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::limits::Limits;
use crate::profile::Profile;
use crate::tool::ToolSpec;

/// Line 0 of every session record.
///
/// It stores the profile, the system prompt and the tool specs in full, and every request in the
/// session is built from this copy, after a resume too. A newer build with a reworded prompt or
/// tool would otherwise change a history that some providers check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Manifest {
    /// The version of the record format the session was written in.
    pub schema_version: u32,
    /// The session's id.
    pub session_id: String,
    /// How the session is run.
    pub mode: Mode,
    /// The build that started the session.
    pub halter: BuildInfo,
    /// The SHA-256 of the profile as applied, in lowercase hex. Two sessions with the same hash
    /// ran with the same settings.
    pub profile_sha256: String,
    /// The profile as applied.
    pub profile: Profile,
    /// The system prompt.
    pub prompt: PromptCopy,
    /// The tools the model is offered.
    pub tools: Vec<ToolSpec>,
    /// The caps the session started with.
    pub limits: Limits,
    /// The folder the tools work in.
    pub workspace: String,
}

/// How a session is run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Nobody is watching: the session runs to its end on its own.
    Headless,
}

/// Which build of Halter wrote a line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BuildInfo {
    /// The crate version.
    pub version: String,
    /// The git commit the build came from, or "unknown".
    pub commit: String,
    /// Whether the source differed from that commit.
    pub dirty: bool,
}

/// The system prompt a session uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PromptCopy {
    /// The prompt's version number, raised with every change to its text.
    pub version: u32,
    /// The SHA-256 of the text, in lowercase hex.
    pub sha256: String,
    /// The prompt itself.
    pub text: String,
}
