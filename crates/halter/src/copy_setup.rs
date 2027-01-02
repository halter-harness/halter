//! Which sessions get the tool that copies a file out of the project.

use std::path::Path;

use halter_core::added_tool::AddedTool;
use halter_core::clock::SystemClock;
use halter_core::copy_out::{COPY_OUT, copy_tool};
use halter_core::resume::{ResumeDecision, StoppedSession};
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::yes_to_own_step::YesToOwnStep;

/// The tool for a new session in `session_folder` whose commands start in `workspace`, or none when
/// Halter adds no sandbox or no yes to a copy can come.
pub(crate) fn copy_for_a_new_session(
    sandbox: Option<&SessionSandbox>,
    workspace: &Path,
    session_folder: &Path,
    yes: YesToOwnStep,
) -> Option<AddedTool> {
    let sandbox = sandbox.filter(|_| yes.can_come())?;
    Some(copy_tool(sandbox, workspace, session_folder, SystemClock))
}

/// The tool that the session `stopped` in `session_folder` can still use when it goes on with
/// `decision`.
pub(crate) fn copy_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    stopped: &StoppedSession,
    session_folder: &Path,
    yes: YesToOwnStep,
    decision: Option<&ResumeDecision>,
) -> Option<AddedTool> {
    let sandbox = sandbox.filter(|_| yes.keeps_the_tool(COPY_OUT, stopped, decision))?;
    let workspace = Path::new(&stopped.manifest().workspace);
    Some(copy_tool(sandbox, workspace, session_folder, SystemClock))
}
