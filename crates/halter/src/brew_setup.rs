//! Which sessions get the tool that installs a program with Homebrew.

use std::path::{Path, PathBuf};

use halter_core::added_tool::AddedTool;
use halter_core::brew::{BREW_INSTALL, Brew, Homebrew, USUAL_PLACE};
use halter_core::clock::SystemClock;
use halter_core::resume::{ResumeDecision, StoppedSession};
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::halter_home::home_folder;
use crate::thin_wall_setup::BehindTheWall;
use crate::yes_to_own_step::YesToOwnStep;

/// The tool for a new session whose commands run in `sandbox`, or none when Halter adds no
/// sandbox, no yes to an install can come, or the machine has no Homebrew. Fails with a sentence for the
/// user when it has one that Halter must leave alone.
pub(crate) fn brew_for_a_new_session(
    sandbox: Option<&SessionSandbox>,
    sessions_dir: &Path,
    yes: YesToOwnStep,
) -> Result<Option<AddedTool>, String> {
    match sandbox.filter(|_| yes.can_come()) {
        Some(sandbox) => on_this_machine(sandbox, sessions_dir),
        None => Ok(None),
    }
}

/// The tool that the session `stopped` can still use when it goes on with `decision`. Fails as
/// [`brew_for_a_new_session`] does.
pub(crate) fn brew_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    stopped: &StoppedSession,
    sessions_dir: &Path,
    yes: YesToOwnStep,
    decision: Option<&ResumeDecision>,
) -> Result<Option<AddedTool>, String> {
    match sandbox.filter(|_| yes.keeps_the_tool(BREW_INSTALL, stopped, decision)) {
        Some(sandbox) => on_this_machine(sandbox, sessions_dir),
        None => Ok(None),
    }
}

/// The variable that names Homebrew's program when it is installed somewhere else.
const HOMEBREW_VARIABLE: &str = "HALTER_BREW";

/// The tool with the Homebrew of this machine, when what it installs can't change Halter's home,
/// `sessions_dir` and the files that Halter goes by. Fails with a sentence for the user when it can.
fn on_this_machine(
    sandbox: &SessionSandbox,
    sessions_dir: &Path,
) -> Result<Option<AddedTool>, String> {
    let named = std::env::var_os(HOMEBREW_VARIABLE).map(PathBuf::from);
    let program = named.unwrap_or_else(|| USUAL_PLACE.into());
    let homebrew = home_folder().and_then(|home| Homebrew::at(&program, &home));
    let Some(homebrew) = homebrew.filter(|_| program.is_absolute()) else {
        return Ok(None);
    };
    // Who changes it has their own program start outside the sandbox.
    let mut folders = homebrew.folders().iter();
    if let Some(open) = folders.find(|folder| sandbox.is_open_around(folder)) {
        return Err(left_alone(&format!(
            "commands can write in {}, which Homebrew goes by",
            open.display()
        )));
    }
    let Some(mut behind) = BehindTheWall::of(sandbox, sessions_dir) else {
        return Ok(None);
    };
    behind.kept.retain(|file| !homebrew.installed(file));
    let brew = kept_from(homebrew, &behind).map_err(|why| left_alone(&why))?;
    Ok(Some(brew.tool()))
}

/// What the user reads of a Homebrew that the session doesn't use, for the reason `why`.
fn left_alone(why: &str) -> String {
    format!("Halter installs nothing with Homebrew in this session: {why}.")
}

/// `homebrew` behind the wall round `kept`.
#[cfg(target_os = "linux")]
fn kept_from(homebrew: Homebrew, kept: &BehindTheWall) -> Result<Brew<SystemClock>, String> {
    let wall = kept.wall().map_err(|error| {
        format!("it can't be kept from the files that Halter goes by, since {error}")
    })?;
    let variables: Vec<_> = std::env::vars_os().collect();
    Ok(Brew::new(homebrew, Some(wall), &variables, SystemClock))
}

/// `homebrew` as it is, when its own sandbox keeps what is `kept` from being changed.
#[cfg(not(target_os = "linux"))]
fn kept_from(homebrew: Homebrew, kept: &BehindTheWall) -> Result<Brew<SystemClock>, String> {
    let mut places = kept.closed.iter().chain(&kept.kept);
    if let Some(place) = places.find(|place| homebrew.may_let_packages_change(place)) {
        return Err(format!(
            "a package could change {}, which Halter goes by",
            place.display()
        ));
    }
    let variables: Vec<_> = std::env::vars_os().collect();
    Ok(Brew::new(homebrew, None, &variables, SystemClock))
}
