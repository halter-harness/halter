//! Which sessions get the tool that installs a program with Homebrew.

use std::path::{Path, PathBuf};

use halter_core::added_tool::AddedTool;
use halter_core::brew::{BREW_INSTALL, Brew, Homebrew, USUAL_PLACE};
use halter_core::clock::SystemClock;
use halter_core::resume::{ResumeDecision, StoppedSession, allows_an_open_call};
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::halter_home::home_folder;
use crate::thin_wall_setup::BehindTheWall;
use crate::yes_to_own_step::YesToOwnStep;

/// The tool for a new session whose commands run in `sandbox`, or none when Halter adds no
/// sandbox, no yes to an install can come, or the machine has no Homebrew that
/// commands can't change.
pub(crate) fn brew_for_a_new_session(
    sandbox: Option<&SessionSandbox>,
    sessions_dir: &Path,
    yes: YesToOwnStep,
) -> Option<AddedTool> {
    let sandbox = sandbox.filter(|_| yes.can_come())?;
    on_this_machine(sandbox, sessions_dir)
}

/// The tool that the session `stopped` can still use when it goes on with `decision`. One that began
/// without it gets none, since its model was never told of it.
pub(crate) fn brew_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    stopped: &StoppedSession,
    sessions_dir: &Path,
    yes: YesToOwnStep,
    decision: Option<&ResumeDecision>,
) -> Option<AddedTool> {
    let manifest = stopped.manifest();
    let had_it = manifest.tools.iter().any(|spec| spec.name == BREW_INSTALL);
    let is_used = yes.can_come() || allows_an_open_call(BREW_INSTALL, stopped.lines(), decision);
    let sandbox = sandbox.filter(|_| had_it && is_used)?;
    on_this_machine(sandbox, sessions_dir)
}

/// The variable that names Homebrew's program when it is installed somewhere else.
const HOMEBREW_VARIABLE: &str = "HALTER_BREW";

/// The tool with the Homebrew of this machine, when what it installs can't change Halter's home,
/// `sessions_dir` and the files that Halter goes by.
fn on_this_machine(sandbox: &SessionSandbox, sessions_dir: &Path) -> Option<AddedTool> {
    let named = std::env::var_os(HOMEBREW_VARIABLE).map(PathBuf::from);
    let program = named.unwrap_or_else(|| USUAL_PLACE.into());
    let homebrew = Homebrew::at(&program, &home_folder()?).filter(|_| program.is_absolute())?;
    // Who changes it has their own program start outside the sandbox.
    if homebrew
        .folders()
        .iter()
        .any(|folder| sandbox.is_open_around(folder))
    {
        return None;
    }
    let brew = kept_from(homebrew, &BehindTheWall::of(sandbox, sessions_dir)?)?;
    Some(brew.tool())
}

/// `homebrew` behind the wall round `kept`.
#[cfg(target_os = "linux")]
fn kept_from(homebrew: Homebrew, kept: &BehindTheWall) -> Option<Brew<SystemClock>> {
    let wall = kept.wall()?;
    let variables: Vec<_> = std::env::vars_os().collect();
    Some(Brew::new(homebrew, Some(wall), &variables, SystemClock))
}

/// `homebrew` as it is, when its own sandbox keeps what is `kept` from being changed.
#[cfg(not(target_os = "linux"))]
fn kept_from(homebrew: Homebrew, kept: &BehindTheWall) -> Option<Brew<SystemClock>> {
    let mut places = kept.closed.iter().chain(&kept.kept);
    if places.any(|place| homebrew.may_let_packages_change(place)) {
        return None;
    }
    let variables: Vec<_> = std::env::vars_os().collect();
    Some(Brew::new(homebrew, None, &variables, SystemClock))
}
