//! Which sessions get the tool that copies a file out of the project.

use std::path::Path;

use halter_core::added_tool::AddedTool;
use halter_core::clock::SystemClock;
use halter_core::copy_out::{COPY_OUT, copy_tool};
use halter_core::resume::{ResumeDecision, StoppedSession, allows_an_open_call};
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
/// `decision`. One that began without it gets none, since its model was never told of it.
pub(crate) fn copy_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    stopped: &StoppedSession,
    session_folder: &Path,
    yes: YesToOwnStep,
    decision: Option<&ResumeDecision>,
) -> Option<AddedTool> {
    let manifest = stopped.manifest();
    let had_it = manifest.tools.iter().any(|spec| spec.name == COPY_OUT);
    let is_used = yes.can_come() || allows_an_open_call(COPY_OUT, stopped.lines(), decision);
    let sandbox = sandbox.filter(|_| had_it && is_used)?;
    let workspace = Path::new(&manifest.workspace);
    Some(copy_tool(sandbox, workspace, session_folder, SystemClock))
}
