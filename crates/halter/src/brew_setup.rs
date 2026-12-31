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
/// sandbox, nobody is there who can be asked about an install, or the machine has no Homebrew that
/// commands can't change.
pub(crate) fn brew_for_a_new_session(
    sandbox: Option<&SessionSandbox>,
    sessions_dir: &Path,
    person: &PersonAt,
) -> Option<AddedTool> {
    let sandbox = sandbox.filter(|_| can_be_asked(person))?;
    on_this_machine(sandbox, sessions_dir)
}

/// The tool that the session `stopped` can still use when it goes on with `decision`. One that began
/// without it gets none, since its model was never told of it.
pub(crate) fn brew_for_a_resume(
    sandbox: Option<&SessionSandbox>,
    stopped: &StoppedSession,
    sessions_dir: &Path,
    person: &PersonAt,
    decision: Option<&ResumeDecision>,
) -> Option<AddedTool> {
    let manifest = stopped.manifest();
    let had_it = manifest.tools.iter().any(|spec| spec.name == BREW_INSTALL);
    let is_used =
        can_be_asked(person) || allows_an_open_call(BREW_INSTALL, stopped.lines(), decision);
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
    let halter_home = halter_home().ok()?;
    // It may be a link to a file elsewhere.
    let policy = halter_home.join(USER_POLICY_FILE);
    let kept = sandbox.relied_on().iter().cloned().chain([policy]);
    let kept: Vec<PathBuf> = kept.filter(|file| file.exists()).collect();
    let closed = [halter_home, sessions_dir.to_owned()];
    let brew = kept_from(homebrew, &closed, &kept)?;
    Some(brew.tool())
}

/// `homebrew` behind a wall round the folders `closed`, which also keeps the files `kept`.
#[cfg(target_os = "linux")]
fn kept_from(
    homebrew: Homebrew,
    closed: &[PathBuf],
    kept: &[PathBuf],
) -> Option<Brew<SystemClock>> {
    use crate::os_sandbox::installed_bubblewrap;
    use halter_core::sandbox::thin_wall::ThinWall;

    let wall = ThinWall::of_bubblewrap(&installed_bubblewrap().ok()?, closed, kept).ok()?;
    let variables: Vec<_> = std::env::vars_os().collect();
    Some(Brew::new(homebrew, Some(wall), &variables, SystemClock))
}

/// `homebrew` as it is, when its own sandbox keeps the folders `closed` and the files `kept` from
/// being changed.
#[cfg(not(target_os = "linux"))]
fn kept_from(
    homebrew: Homebrew,
    closed: &[PathBuf],
    kept: &[PathBuf],
) -> Option<Brew<SystemClock>> {
    let mut places = closed.iter().chain(kept);
    if places.any(|place| homebrew.may_let_packages_change(place)) {
        return None;
    }
    let variables: Vec<_> = std::env::vars_os().collect();
    Some(Brew::new(homebrew, None, &variables, SystemClock))
}

/// Whether `person` can be shown a question about an install.
fn can_be_asked(person: &PersonAt) -> bool {
    match person {
        PersonAt::Terminal | PersonAt::Editor(_) => true,
        PersonAt::Nowhere | PersonAt::PerhapsEditor(_) => false,
    }
}
