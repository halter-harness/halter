//! Which sessions get the tool that copies a file out of the project.

use std::path::Path;

use halter_core::added_tool::AddedTool;
use halter_core::clock::SystemClock;
use halter_core::copy_out::{COPY_OUT, copy_tool};
use halter_core::person_at::PersonAt;
use halter_core::resume::{ResumeDecision, StoppedSession, allows_an_open_call};
use halter_core::sandbox::session_sandbox::SessionSandbox;

/// The tool for a new session in `session_folder` whose commands start in `workspace`, or none when
/// Halter adds no sandbox or nobody is there who can be asked about a copy.
pub(crate) fn copy_for_a_new_session(
    sandbox: Option<&SessionSandbox>,
    workspace: &Path,
    session_folder: &Path,
    person: &PersonAt,
) -> Option<AddedTool> {
    let sandbox = sandbox.filter(|_| can_be_asked(person))?;
    Some(copy_tool(sandbox, workspace, session_folder, SystemClock))
}

/// The tool that the session `stopped` in `session_folder` can still use when it goes on with
/// `decision`. One that began without it gets none, since its model was never told of it.
pub(crate) fn copy_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    stopped: &StoppedSession,
    session_folder: &Path,
    person: &PersonAt,
    decision: Option<&ResumeDecision>,
) -> Option<AddedTool> {
    let manifest = stopped.manifest();
    let had_it = manifest.tools.iter().any(|spec| spec.name == COPY_OUT);
    let is_used = can_be_asked(person) || allows_an_open_call(COPY_OUT, stopped.lines(), decision);
    let sandbox = sandbox.filter(|_| had_it && is_used)?;
    let workspace = Path::new(&manifest.workspace);
    Some(copy_tool(sandbox, workspace, session_folder, SystemClock))
}

/// Whether `person` can be shown a question about a copy.
fn can_be_asked(person: &PersonAt) -> bool {
    match person {
        PersonAt::Terminal | PersonAt::Editor(_) => true,
        PersonAt::Nowhere | PersonAt::PerhapsEditor(_) => false,
    }
}
