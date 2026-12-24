//! Which skills of an earlier session its commands may still read when it is opened again.

use std::io;
use std::path::Path;

use halter_core::extensions::OfferedSkill;
use halter_core::pins::Pins;
use halter_core::policy::Policy;
use halter_core::resume::StoppedSession;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session_skills::recorded_skills_off;
use halter_core::skills::{Skill, place_of};

use crate::halter_home::{home_folder, pins_path};
use crate::skill_copies::Copies;
use crate::skills_setup::{holds_a_hidden_file, left_out, sandbox_with, skills_in};

/// The skills of a session that is opened again.
#[derive(Debug, Default)]
pub(crate) struct ResumedSkills {
    /// The skills that commands can read, when they can't read all the session was given.
    pub(crate) usable: Option<Vec<OfferedSkill>>,
    /// A sentence for the user about each skill that is off and that they did not turn off.
    pub(crate) notices: Vec<String>,
}

/// Checks each skill that the session `stopped` was given against what the user approves now, and
/// takes the ones that no yes covers any more out of its commands' reach. One that is approved
/// again comes back. One that `policy` has off, or that the user switched off in the session, is
/// taken away without a word. The next prompt tells the model of each. So is a copy that the
/// record does not name.
///
/// It moves folders of the session, so the caller holds the session's lock. The `sandbox` comes back
/// as the skills that commands can read need it. Fails when a skill can't be taken away.
pub(crate) fn skills_for_a_resume(
    stopped: &StoppedSession,
    policy: &Policy,
    sessions_dir: &Path,
    sandbox: Option<SessionSandbox>,
) -> Result<(ResumedSkills, Option<SessionSandbox>), String> {
    let skills = checked_skills(stopped, policy, sessions_dir, sandbox.as_ref())?;
    let offered = skills_in(stopped.manifest().extensions.as_ref());
    let sandbox = sandbox_with(skills.usable.as_deref().unwrap_or(offered), sandbox);
    Ok((skills, sandbox))
}

fn checked_skills(
    stopped: &StoppedSession,
    policy: &Policy,
    sessions_dir: &Path,
    sandbox: Option<&SessionSandbox>,
) -> Result<ResumedSkills, String> {
    let manifest = stopped.manifest();
    let offered = skills_in(manifest.extensions.as_ref());
    // Without a sandbox no skill was offered.
    let Some(sandbox) = sandbox else {
        return Ok(ResumedSkills::default());
    };
    let copies = Copies::in_session(&sessions_dir.join(&manifest.session_id));
    // A Halter that was killed after it copied a skill in may have left no line that names it.
    let named: Vec<&str> = offered.iter().map(|skill| &*skill.name).collect();
    let closed = copies.close_all_but(&named);
    closed.map_err(|error| format!("can't move a skill that the record does not name: {error}"))?;
    if offered.is_empty() {
        return Ok(ResumedSkills::default());
    }
    // With no home folder for Halter there is no yes either.
    let pins = pins_path().and_then(|path| Pins::read(&path).map_err(|error| error.to_string()));
    let switched_off = recorded_skills_off(stopped.lines());
    let is_off = |name| switched_off.contains(name) || policy.extensions.skills_off.contains(name);
    let mut usable = Vec::new();
    let mut notices = Vec::new();
    if let Err(error) = &pins {
        notices.push(format!("Halter leaves out every skill: {error}."));
    }
    for skill in offered {
        let moved = |error: io::Error| format!("can't move the skill {}: {error}", skill.name);
        if is_off(&skill.name) {
            copies.close(&skill.name).map_err(moved)?;
            continue;
        }
        copies.open(&skill.name).map_err(moved)?;
        if let Ok(pins) = &pins {
            let workspace = Path::new(&manifest.workspace);
            match why_off(skill, pins, workspace, copies.in_reach(), |path| {
                sandbox.hides(path)
            }) {
                None => {
                    usable.push(skill.clone());
                    continue;
                }
                Some(why) => notices.push(left_out(std::slice::from_ref(&skill.name), &why)),
            }
        }
        copies.close(&skill.name).map_err(moved)?;
    }
    let granted = sandbox.granted_values();
    Ok(ResumedSkills {
        usable: (usable.len() < offered.len()).then_some(usable),
        // A file can be named after a credential, and a CI log keeps what is printed.
        notices: notices.iter().map(|one| granted.masked(one)).collect(),
    })
}

/// Why commands may not read the session's `copy` of the skill it was `offered`, or none when they
/// may.
fn why_off(
    offered: &OfferedSkill,
    pins: &Pins,
    workspace: &Path,
    copy: &Path,
    is_hidden: impl Fn(&Path) -> bool,
) -> Option<String> {
    let place = place_of(offered, workspace, home_folder().as_deref());
    let approved = place.and_then(|place| {
        let yes = pins.skills.get(&place.approval_name())?;
        Some((place, yes))
    });
    let Some((place, yes)) = approved else {
        return Some("you no longer approve it".to_owned());
    };
    if yes.pin.sha256() != offered.pin_sha256 {
        let why = "you have approved another version of it since. A new session gets that version";
        return Some(why.to_owned());
    }
    match Skill::read_from_copy(offered, copy) {
        Err(error) => Some(error.to_string()),
        // The policy names the files where they came from.
        Ok(skill) => {
            let folder = place.folder;
            holds_a_hidden_file(&Skill { folder, ..skill }, is_hidden)
        }
    }
}
