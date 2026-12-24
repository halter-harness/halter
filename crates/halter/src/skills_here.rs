//! Switches skills on and off in the session on the screen, while it runs.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::slice;

use halter_core::extensions::OfferedSkill;
use halter_core::pins::Pins;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::skills::{FoundSkills, Skill, find_skills, fitting_in_the_list};

use crate::halter_home::{home_folder, pins_path};
use crate::skill_commands::{SkillCommand, skill_commands};
use crate::skill_copies::Copies;
use crate::skills_setup::{Standing, changed, past_the_limit, shows_too_much, standings};

/// The place that an open session has for skills.
#[derive(Clone)]
pub(crate) struct SkillsHere {
    sandbox: SessionSandbox,
    workspace: PathBuf,
    copies: Copies,
}

/// A skill that the open session was just given.
#[derive(Debug)]
pub(crate) struct NewHere {
    /// The skill, for the session's record.
    pub(crate) skill: OfferedSkill,
    /// What the user can call it by, or none when they can't.
    pub(crate) command: Option<SkillCommand>,
    /// A sentence on why they can't, where they can't.
    pub(crate) notices: Vec<String>,
}

impl SkillsHere {
    /// The place that the session in `workspace` has, whose own folder is `session_folder`. None
    /// when it runs without a sandbox, or began when the user had approved no skill.
    pub(crate) fn of_session(
        sandbox: Option<&SessionSandbox>,
        workspace: &Path,
        session_folder: &Path,
    ) -> Option<SkillsHere> {
        let sandbox = sandbox.filter(|sandbox| sandbox.has_a_place_for_skills())?;
        Some(SkillsHere {
            sandbox: sandbox.clone(),
            workspace: workspace.to_owned(),
            copies: Copies::in_session(session_folder),
        })
    }

    /// Takes the skill `name` out of the reach of the session's commands, or says why it can't.
    pub(crate) fn turn_off(&self, name: &str) -> Result<(), String> {
        let closed = self.copies.close(name);
        closed.map_err(|error| format!("its copy can't be moved: {error}"))
    }

    /// Gives the session the skill `name` as the user approved it, beside those it has `on`, or
    /// says why it can't. Its files are read again, so the session gets the version that was
    /// approved last.
    pub(crate) fn turn_on(&self, name: &str, on: &[&OfferedSkill]) -> Result<NewHere, String> {
        let pins = Pins::read(&pins_path()?).map_err(|error| error.to_string())?;
        let found = find_skills(&self.workspace, home_folder().as_deref()).with_built_in();
        let skill = self.approved(name, found, &pins)?;
        let listed = on.iter().map(|on| (&*on.name, &*on.description));
        let listed = listed.chain([(&*skill.name, &*skill.description)]);
        if fitting_in_the_list(listed) <= on.len() {
            return Err(past_the_limit());
        }
        let copied = self.copies.put(&skill);
        copied.map_err(|error| format!("it can't be copied for this session: {error}"))?;
        let offered = skill.offered();
        let granted = self.sandbox.granted_values();
        let (commands, notices) =
            skill_commands(slice::from_ref(&offered), self.copies.in_reach(), &granted);
        Ok(NewHere {
            skill: offered,
            command: commands.into_iter().next(),
            notices,
        })
    }

    /// The skill `name` among those that were `found`, when `pins` approve it and this session may
    /// see all of it.
    fn approved(&self, name: &str, mut found: FoundSkills, pins: &Pins) -> Result<Skill, String> {
        found.skills.retain(|skill| skill.name == name);
        let granted = self.sandbox.granted_values();
        let refusal = |skill: &Skill| shows_too_much(skill, &self.sandbox, &granted);
        let mut why = "its folder is gone".to_owned();
        for standing in standings(&found, pins, &BTreeSet::new(), refusal) {
            why = match standing {
                Standing::On(skill) => return Ok(skill),
                Standing::NotApproved => "you have not approved it".to_owned(),
                Standing::Changed(changes) => {
                    format!("it changed since you approved it: {}", changed(&changes))
                }
                Standing::Unusable(why) => why,
                // Nothing comes before the first one, and none was named as off.
                Standing::BehindAnother | Standing::PastTheLimit | Standing::Off(_) => continue,
            };
        }
        // A folder or a file can be named after a credential.
        Err(granted.masked(&why))
    }
}
