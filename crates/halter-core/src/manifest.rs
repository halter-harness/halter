//! The run manifest: everything needed to know which code, settings and prompt a session used.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::boundary::Boundary;
use crate::checkpoints::Checkpoints;
use crate::event::SCHEMA_VERSION;
use crate::extensions::Extensions;
use crate::limits::Limits;
use crate::profile::{Profile, ProfileError, is_amount};
use crate::project_instructions::ProjectInstructions;
use crate::prompt::system_prompt;
use crate::sandbox::file_rules::WorkspaceAccess;
use crate::sandbox_setting::SandboxSetting;
use crate::tool::{ToolSpec, tool_specs, tool_specs_with_jobs};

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
    /// What became of the workspace's AGENTS.md, or none when it has none. Every request in the
    /// session uses this copy, so a file changed on disk does not change a resumed session.
    // Left out of the line when absent, so a session without the file writes line 0 as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProjectInstructions")]
    pub project_instructions: Option<ProjectInstructions>,
    /// The settings the profile left out that Halter filled from a catalog of models, or none
    /// when it filled nothing. The profile above holds the values used.
    // Left out of the line when absent, so a session that filled nothing writes line 0 as
    // before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfileDefaults")]
    pub profile_defaults: Option<ProfileDefaults>,
    /// The boundary the session's commands run under, or none for a session started before
    /// Halter had one.
    // Left out of the line when absent, so a record written before the field existed reads and
    // writes the same bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Boundary")]
    pub boundary: Option<Boundary>,
    /// Whether the process that started the session takes checkpoints of the workspace, or none
    /// when it did not say, as in a session from before Halter had them.
    // Left out of the line when absent, so a record written before the field existed reads and
    // writes the same bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Checkpoints")]
    pub checkpoints: Option<Checkpoints>,
    /// What the session has beyond the two built-in tools, or none when nothing is set up.
    // Left out of the line when absent, so a session with nothing set up writes line 0 as
    // before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Extensions")]
    pub extensions: Option<Extensions>,
}

/// Settings a profile left out, which Halter filled from a catalog of models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileDefaults {
    /// The catalog, such as `models.dev, built into Halter`.
    pub catalog: String,
    /// The day the catalog was taken, as `YYYY-MM-DD`.
    pub catalog_date: String,
    /// The settings it filled, by their names in the profile, such as `model.window_tokens`.
    pub filled: Vec<String>,
    /// Why a newer catalog could not be downloaded, when Halter tried and failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub download_failed: Option<String>,
}

/// Whom the model is told to credit in commits and pull requests, beside the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Credit {
    /// Nobody: the prompt says nothing of it.
    #[default]
    Nobody,
    /// Halter, as a co-author.
    Halter,
}

/// What the prompt in the `os` setting says about a session beyond the sandbox itself. The
/// `outside` setting's prompt ignores it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptFacts {
    /// The names of the credentials of the user that commands can get themselves.
    pub handed_over: Vec<String>,
    /// The names of those that commands can get a stand-in for.
    pub stood_in_for: Vec<String>,
    /// Whether commands and edits may change the workspace.
    pub workspace_access: WorkspaceAccess,
    /// Whom commits and pull requests credit beside the user. A read-only session is not told,
    /// since it makes no commit.
    pub credit: Credit,
    /// Whether the session has tools beyond the shell, the edit tool, the job tool and the one that
    /// asks an explorer.
    pub has_added_tools: bool,
    /// Whether the session has the tool that asks an explorer.
    pub has_explorer: bool,
    /// Whether the session has the job tool.
    pub has_job_tool: bool,
}

/// Why a session's manifest could not be built.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    /// The profile was refused.
    #[error(transparent)]
    Profile(#[from] ProfileError),
    /// The cost cap is negative or not a number.
    #[error("the cost cap must be a number, 0 or more")]
    BadCostCap,
    /// A cost cap was asked for, but the profile has no prices to count cost with.
    #[error("a cost cap needs prices in the profile, or the cost cannot be counted")]
    CostCapWithoutPrices,
}

impl Manifest {
    /// Builds a new session's manifest, with this build's prompt and tools for a session in
    /// `sandbox`. In the `os` setting the prompt also tells the model `facts`, and the job tool is
    /// among the tools where they name it. Its mode is headless; a session that stays open sets
    /// `mode` afterwards.
    ///
    /// The profile is checked again, since a flag may have replaced one of its values, and its
    /// hash is taken as it is now.
    pub fn new(
        session_id: String,
        halter: BuildInfo,
        profile: Profile,
        limits: Limits,
        workspace: String,
        sandbox: SandboxSetting,
        facts: &PromptFacts,
    ) -> Result<Manifest, ManifestError> {
        profile.check()?;
        check_cost_cap(&profile, &limits)?;
        let tools = match sandbox {
            SandboxSetting::Os if facts.has_job_tool => tool_specs_with_jobs(),
            SandboxSetting::Os | SandboxSetting::Outside => tool_specs(sandbox),
        };
        Ok(Manifest {
            schema_version: SCHEMA_VERSION,
            session_id,
            mode: Mode::Headless,
            halter,
            profile_sha256: profile.sha256(),
            profile,
            prompt: system_prompt(sandbox, facts),
            tools,
            limits,
            workspace,
            project_instructions: None,
            profile_defaults: None,
            boundary: None,
            checkpoints: None,
            extensions: None,
        })
    }
}

/// Checks that a cost cap, if any, is an amount and has prices to count against.
pub(crate) fn check_cost_cap(profile: &Profile, limits: &Limits) -> Result<(), ManifestError> {
    if let Some(cap) = limits.max_cost_usd {
        if !is_amount(cap) {
            return Err(ManifestError::BadCostCap);
        }
        if profile.price_usd_per_million_tokens.is_none() {
            return Err(ManifestError::CostCapWithoutPrices);
        }
    }
    Ok(())
}

/// How a session is run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Nobody is watching: the session runs to its end on its own.
    Headless,
    /// The session stays open and takes prompts one after another, from the terminal or an editor.
    Interactive,
    /// Its one prompt is an inspection of finished work. It can't be resumed.
    Inspection,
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
