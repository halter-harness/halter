//! Which sessions get the tool that installs a program with Homebrew.

use std::path::{Path, PathBuf};

use halter_core::added_tool::AddedTool;
use halter_core::brew::{BREW_INSTALL, Brew, Homebrew, USUAL_PLACE};
use halter_core::clock::SystemClock;
use halter_core::person_at::PersonAt;
use halter_core::policy::USER_POLICY_FILE;
use halter_core::resume::{ResumeDecision, StoppedSession, allows_an_open_call};
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::halter_home::{halter_home, home_folder};

/// The tool for a new session whose commands run in `sandbox`, or none when Halter adds no
/// sandbox, nobody is there who can be asked about an install, or the machine has no Homebrew. Fails
/// with a sentence for the user when it has one that Halter must leave alone.
pub(crate) fn brew_for_a_new_session(
    sandbox: Option<&SessionSandbox>,
    sessions_dir: &Path,
    person: &PersonAt,
) -> Result<Option<AddedTool>, String> {
    match sandbox.filter(|_| can_be_asked(person)) {
        Some(sandbox) => on_this_machine(sandbox, sessions_dir),
        None => Ok(None),
    }
}

/// The tool that the session `stopped` can still use when it goes on with `decision`. One that began
/// without it gets none, since its model was never told of it. Fails as [`brew_for_a_new_session`] does.
pub(crate) fn brew_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    stopped: &StoppedSession,
    sessions_dir: &Path,
    person: &PersonAt,
    decision: Option<&ResumeDecision>,
) -> Result<Option<AddedTool>, String> {
    let manifest = stopped.manifest();
    let had_it = manifest.tools.iter().any(|spec| spec.name == BREW_INSTALL);
    let is_used =
        can_be_asked(person) || allows_an_open_call(BREW_INSTALL, stopped.lines(), decision);
    match sandbox.filter(|_| had_it && is_used) {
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
    let Ok(halter_home) = halter_home() else {
        return Ok(None);
    };
    // It may be a link to a file elsewhere.
    let policy = halter_home.join(USER_POLICY_FILE);
    let kept = sandbox.relied_on().iter().cloned().chain([policy]);
    let kept: Vec<PathBuf> = kept
        .filter(|file| file.exists() && !homebrew.installed(file))
        .collect();
    let closed = [halter_home, sessions_dir.to_owned()];
    let brew = kept_from(homebrew, &closed, &kept).map_err(|why| left_alone(&why))?;
    Ok(Some(brew.tool()))
}

/// What the user reads of a Homebrew that the session doesn't use, for the reason `why`.
fn left_alone(why: &str) -> String {
    format!("Halter installs nothing with Homebrew in this session: {why}.")
}

/// `homebrew` behind a wall round the folders `closed`, which also keeps the files `kept`.
#[cfg(target_os = "linux")]
fn kept_from(
    homebrew: Homebrew,
    closed: &[PathBuf],
    kept: &[PathBuf],
) -> Result<Brew<SystemClock>, String> {
    use crate::os_sandbox::installed_bubblewrap;
    use halter_core::sandbox::thin_wall::ThinWall;

    let no_wall = |error: &dyn std::fmt::Display| {
        format!("it can't be kept from the files that Halter goes by, since {error}")
    };
    let bubblewrap = installed_bubblewrap().map_err(|error| no_wall(&error))?;
    let wall = ThinWall::of_bubblewrap(&bubblewrap, closed, kept);
    let wall = wall.map_err(|error| no_wall(&error))?;
    let variables: Vec<_> = std::env::vars_os().collect();
    Ok(Brew::new(homebrew, Some(wall), &variables, SystemClock))
}

/// `homebrew` as it is, when its own sandbox keeps the folders `closed` and the files `kept` from
/// being changed.
#[cfg(not(target_os = "linux"))]
fn kept_from(
    homebrew: Homebrew,
    closed: &[PathBuf],
    kept: &[PathBuf],
) -> Result<Brew<SystemClock>, String> {
    let mut places = closed.iter().chain(kept);
    if let Some(place) = places.find(|place| homebrew.may_let_packages_change(place)) {
        return Err(format!(
            "a package could change {}, which Halter goes by",
            place.display()
        ));
    }
    let variables: Vec<_> = std::env::vars_os().collect();
    Ok(Brew::new(homebrew, None, &variables, SystemClock))
}

/// Whether `person` can be shown a question about an install.
fn can_be_asked(person: &PersonAt) -> bool {
    match person {
        PersonAt::Terminal | PersonAt::Editor(_) => true,
        PersonAt::Nowhere | PersonAt::PerhapsEditor(_) => false,
    }
}
