//! Which sessions get the tool that runs a failed command again outside the sandbox.

use std::path::Path;

use halter_core::added_tool::AddedTool;
#[cfg(target_os = "linux")]
use halter_core::clock::SystemClock;
#[cfg(target_os = "linux")]
use halter_core::run_outside::OutsideCommands;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::when_asked::WhenAsked;

#[cfg(target_os = "linux")]
use crate::thin_wall_setup::BehindTheWall;

/// What the user is told when the model has the tool.
pub(crate) const COMMANDS_CAN_RUN_OUTSIDE: &str = "In bypass mode a command that failed in the sandbox can \
    run again outside it, with your files, your logins and your network. Only Halter's own folders stay \
    closed to it.";

/// The tool for a session in `workspace` whose commands run in `sandbox` and whose questions `when_asked`
/// answers. The commands get this process's variables but for those named in `hidden`. None in any mode but
/// bypass, without a sandbox, where the workspace may not be changed and where no wall can keep Halter's
/// folders closed.
pub(crate) fn outside_commands(
    sandbox: Option<&SessionSandbox>,
    when_asked: WhenAsked,
    workspace: &Path,
    sessions_dir: &Path,
    hidden: &[String],
) -> Option<AddedTool> {
    let sandbox = sandbox?;
    if when_asked != WhenAsked::Bypass || !sandbox.lets_the_workspace_change() {
        return None;
    }
    behind_the_wall(sandbox, workspace, sessions_dir, hidden)
}

#[cfg(target_os = "linux")]
fn behind_the_wall(
    sandbox: &SessionSandbox,
    workspace: &Path,
    sessions_dir: &Path,
    hidden: &[String],
) -> Option<AddedTool> {
    let wall = BehindTheWall::of(sandbox, sessions_dir)?.wall()?;
    let variables = std::env::vars_os();
    Some(OutsideCommands::new(wall, workspace, variables, hidden, SystemClock).tool())
}

/// None: what such a command could do to Halter's folders on this system is not settled.
#[cfg(not(target_os = "linux"))]
fn behind_the_wall(
    _sandbox: &SessionSandbox,
    _workspace: &Path,
    _sessions_dir: &Path,
    _hidden: &[String],
) -> Option<AddedTool> {
    None
}
