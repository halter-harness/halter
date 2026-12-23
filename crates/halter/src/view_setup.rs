//! Which sessions get the tool that shows the model pictures and PDFs.

use std::path::Path;

use halter_core::added_tool::AddedTool;
use halter_core::clock::SystemClock;
use halter_core::manifest::Manifest;
use halter_core::policy::Policy;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::view_tool::{ViewPlace, is_offered, view_tool};

use crate::exit::Outcome;

/// The tool for a new session in `session_folder` whose commands start in `workspace`. A session
/// in Halter's sandbox always has it. One without gets it only when the policy says so, since a
/// benchmark runs there and its requests are to stay as they are.
pub(crate) fn view_for_a_new_session(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    workspace: &Path,
    session_folder: &Path,
) -> Result<Option<AddedTool>, Outcome> {
    let entry;
    let place = match sandbox {
        Some(sandbox) => ViewPlace::Sandbox(sandbox),
        None if policy.view_in_container => {
            entry = std::env::current_exe().map_err(|error| {
                Outcome::CannotRun(format!("cannot find the halter binary: {error}"))
            })?;
            ViewPlace::Outside(&entry)
        }
        None => return Ok(None),
    };
    Ok(Some(view_tool(
        place,
        workspace,
        session_folder,
        SystemClock,
    )))
}

/// The tool that a session which began as `manifest` says can still use. One that began without it
/// gets none, since its model was never told of it.
pub(crate) fn view_for_a_resume(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    manifest: &Manifest,
    session_folder: &Path,
) -> Result<Option<AddedTool>, Outcome> {
    if !is_offered(manifest) {
        return Ok(None);
    }
    let workspace = Path::new(&manifest.workspace);
    view_for_a_new_session(policy, sandbox, workspace, session_folder)
}
