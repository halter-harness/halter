//! Which sessions get the tool that runs a failed command again outside the sandbox.

use std::path::Path;

use halter_core::added_tool::AddedTool;
use halter_core::clock::SystemClock;
use halter_core::policy::Policy;
use halter_core::run_outside::OutsideCommands;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::when_asked::WhenAsked;

use crate::hosted_servers::refused_hosts;
use crate::thin_wall_setup::BehindTheWall;

/// What the user is told when the model has the tool.
const COMMANDS_CAN_RUN_OUTSIDE: &str = "In bypass mode a command that failed in the sandbox can run again \
    outside it, with your files, your logins and your network. Only Halter's own folders, the project's \
    rules and the files that you froze stay closed to it. What it leaves in your files, such as a \
    program on your PATH, can read Halter's folders when it is started later.";

/// What the user is told too when the policy refuses hosts.
const NO_HOST_IS_REFUSED: &str = "The hosts that your policy refuses are not refused there.";

/// The tool for a session and what its user is told of it.
#[derive(Default)]
pub(crate) struct Outside {
    pub(crate) tool: Option<AddedTool>,
    pub(crate) notice: Option<String>,
}

/// The tool for a session in `workspace` whose commands run in `sandbox` and whose questions `when_asked`
/// answers. The commands get this process's variables but for those named in `hidden`. None in any mode but
/// bypass, without a sandbox, where the workspace may not be changed and where no wall can keep Halter's
/// folders closed, which the user is told.
pub(crate) fn outside_commands(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    when_asked: WhenAsked,
    (workspace, sessions_dir): (&Path, &Path),
    hidden: &[String],
) -> Outside {
    let fits = |sandbox: &&SessionSandbox| {
        when_asked == WhenAsked::Bypass && sandbox.lets_the_workspace_change()
    };
    let Some(behind) = sandbox
        .filter(fits)
        .and_then(|sandbox| BehindTheWall::of(sandbox, sessions_dir))
    else {
        return Outside::default();
    };
    let wall = match behind.wall() {
        Ok(wall) => wall,
        Err(why) => {
            return Outside {
                tool: None,
                notice: Some(format!(
                    "No command can run again outside the sandbox in this session, since Halter can't \
                     keep its own files from it there: {why}."
                )),
            };
        }
    };
    let variables = std::env::vars_os();
    let commands = OutsideCommands::new(wall, workspace, variables, hidden, SystemClock);
    let mut notice = COMMANDS_CAN_RUN_OUTSIDE.to_owned();
    if !refused_hosts(policy).is_empty() {
        notice = format!("{notice} {NO_HOST_IS_REFUSED}");
    }
    Outside {
        tool: Some(commands.tool()),
        notice: Some(notice),
    }
}
