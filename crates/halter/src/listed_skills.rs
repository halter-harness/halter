//! What the settings page shows of each skill in the project and of the open session's.

use std::path::Path;

use halter_core::pins::Pins;
use halter_core::policy::Policy;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::session_skills::SessionSkill;
use halter_core::skills::{FoundSkill, FoundSkills, find_skills, place_of};

use crate::halter_home::{home_folder, pins_path};
use crate::listed_servers::NEW_SESSIONS_ARE_OUTSIDE;
use crate::skills_list::hidden_by_the_policy;
use crate::skills_setup::{Standing, changed, past_the_limit, standings};

/// A skill of the project, of the user or of the open session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedSkill {
    /// Its name and its folder, which is gone when only the open session has it.
    pub(crate) found: FoundSkill,
    /// What it says it is for, or none where the user has not approved it as it is now.
    pub(crate) description: Option<String>,
    /// Whether the policy file leaves it on.
    pub(crate) is_on: bool,
    /// Whether the table of a folder above the project has it off there.
    pub(crate) is_off_above: bool,
    /// Why new sessions can't use it, where they can't.
    pub(crate) problem: Option<SkillProblem>,
}

/// Why new sessions can't use a skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SkillProblem {
    /// The user has not approved it.
    NotApproved,
    /// It is not what the user approved, and this is the difference.
    Changed(String),
    /// This reason, which no review of it would put right.
    CanNotBeUsed(String),
}

/// The skills there are for a session in `workspace`, which `policy` is for, in the order of their
/// names with Halter's own last, and then those of `in_session` that are gone from their folders.
pub(crate) fn listed_skills(
    policy: &Policy,
    workspace: &Path,
    in_session: &[SessionSkill],
) -> Vec<ListedSkill> {
    let home = home_folder();
    let pins = pins_path().and_then(|path| Pins::read(&path).map_err(|error| error.to_string()));
    let found = find_skills(workspace, home.as_deref()).with_built_in();
    let mut listed = in_folders(found, policy, workspace, &pins);
    add_those_gone(&mut listed, policy, workspace, home.as_deref(), in_session);
    listed
}

/// Adds to the skills `listed` those of `in_session` that are gone from their folders in
/// `workspace` and in `home`.
fn add_those_gone(
    listed: &mut Vec<ListedSkill>,
    policy: &Policy,
    workspace: &Path,
    home: Option<&Path>,
    in_session: &[SessionSkill],
) {
    let places = in_session.iter().filter_map(|here| {
        let place = place_of(&here.skill, workspace, home)?;
        Some((place, &here.skill.description))
    });
    let gone: Vec<_> = places
        .filter(|(place, _)| listed.iter().all(|listed| listed.found != *place))
        .map(|(found, description)| ListedSkill {
            description: Some(description.clone()),
            is_on: !policy.extensions.skills_off.contains(&found.name),
            is_off_above: policy.extensions.skills_off_above.contains(&found.name),
            found,
            problem: Some(SkillProblem::CanNotBeUsed("its folder is gone".to_owned())),
        })
        .collect();
    listed.extend(gone);
}

fn in_folders(
    found: FoundSkills,
    policy: &Policy,
    workspace: &Path,
    pins: &Result<Pins, String>,
) -> Vec<ListedSkill> {
    let off = &policy.extensions.skills_off;
    let refusal = hidden_by_the_policy(policy, workspace);
    let for_each = |why: &str| {
        let problem = SkillProblem::CanNotBeUsed(why.to_owned());
        vec![(None, Some(problem)); found.skills.len()]
    };
    let known: Vec<(Option<String>, Option<SkillProblem>)> = match pins {
        _ if policy.sandbox == Some(SandboxSetting::Outside) => for_each(NEW_SESSIONS_ARE_OUTSIDE),
        Err(why) => for_each(why),
        Ok(pins) => {
            let standings = standings(&found, pins, off, refusal);
            let known = standings.iter();
            known.map(|one| (description(one), problem(one))).collect()
        }
    };
    let skills = found.skills.into_iter().zip(known);
    skills
        .map(|(found, (description, problem))| ListedSkill {
            description,
            is_on: !off.contains(&found.name),
            is_off_above: policy.extensions.skills_off_above.contains(&found.name),
            found,
            problem,
        })
        .collect()
}

/// What a skill with this standing says it is for, where the user has approved it.
fn description(standing: &Standing) -> Option<String> {
    let skill = standing.unless_off().skill();
    skill.map(|skill| skill.description.clone())
}

/// Why a skill with this standing can't be used, whether or not it is turned off.
fn problem(standing: &Standing) -> Option<SkillProblem> {
    match standing {
        Standing::On(_) => None,
        Standing::NotApproved => Some(SkillProblem::NotApproved),
        Standing::Changed(changes) => Some(SkillProblem::Changed(changed(changes))),
        Standing::Unusable(why) => Some(SkillProblem::CanNotBeUsed(why.clone())),
        Standing::BehindAnother => Some(SkillProblem::CanNotBeUsed(
            "another skill of the same name goes before it".to_owned(),
        )),
        Standing::PastTheLimit => Some(SkillProblem::CanNotBeUsed(past_the_limit())),
        Standing::Off(otherwise) => problem(otherwise),
    }
}

/// Whether the skill of the open session is this one.
pub(crate) fn is_the_same(here: &SessionSkill, listed: &FoundSkill) -> bool {
    here.skill.name == listed.name && here.skill.from == listed.from
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use halter_core::extensions::{OfferedSkill, SkillPlace};
    use halter_core::pins::ApprovedPin;
    use halter_core::skills::Skill;

    use super::*;

    /// A project with three skills, in a folder that is removed when dropped.
    struct Project(PathBuf);

    impl Project {
        fn new(about: &str) -> Project {
            let name = format!("halter-listed-skills-{about}-{}", std::process::id());
            let project = std::env::temp_dir().join(name);
            for skill in ["changed", "new", "ready"] {
                let folder = project.join(".agents/skills").join(skill);
                fs::create_dir_all(&folder).unwrap();
                let text = format!("---\nname: {skill}\ndescription: Any.\n---\n");
                fs::write(folder.join("SKILL.md"), text).unwrap();
            }
            Project(project.canonicalize().unwrap())
        }

        fn found(&self) -> FoundSkills {
            find_skills(&self.0, None)
        }

        /// A yes to `changed`, which is written to right after it, and to `ready`.
        fn pins(&self) -> Pins {
            let mut pins = Pins::default();
            for skill in self.found().skills {
                let yes = ApprovedPin {
                    approved_at: "2027-01-10T09:00:00Z".parse().unwrap(),
                    pin: Skill::read(&skill).unwrap().pin(),
                };
                if skill.name != "new" {
                    pins.skills.insert(skill.approval_name(), yes);
                }
            }
            let more = self.0.join(".agents/skills/changed/more.md");
            fs::write(more, "More.").unwrap();
            pins
        }

        /// The skills with `policy` and `pins`, in the order `changed`, `new`, `ready`.
        fn listed(&self, policy: &Policy, pins: &Result<Pins, String>) -> [ListedSkill; 3] {
            let listed = in_folders(self.found(), policy, &self.0, pins);
            listed.try_into().unwrap()
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            // A drop cannot report an error, and a folder left there harms nothing.
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn with_off(names: &[&str]) -> Policy {
        let mut policy = Policy::default();
        policy.extensions.skills_off = names.iter().map(|name| (*name).to_owned()).collect();
        policy
    }

    #[test]
    fn a_skill_keeps_its_problem_while_it_is_off() {
        let project = Project::new("problems");
        let pins = Ok(project.pins());

        let on = project.listed(&Policy::default(), &pins);
        let mut policy = with_off(&["changed", "ready"]);
        policy.extensions.skills_off_above = ["ready".to_owned()].into();
        let off = project.listed(&policy, &pins);

        let switches = |listed: &[ListedSkill; 3]| listed.each_ref().map(|skill| skill.is_on);
        assert_eq!(switches(&on), [true; 3]);
        assert_eq!(switches(&off), [false, true, false]);
        let above = off.each_ref().map(|skill| skill.is_off_above);
        assert_eq!(above, [false, false, true]);
        for listed in [on, off] {
            let said_to_be_for = listed.each_ref().map(|skill| skill.description.as_deref());
            let [changed, new, ready] = listed.each_ref().map(|skill| skill.problem.clone());
            assert!(
                matches!(&changed, Some(SkillProblem::Changed(what)) if what.contains("more.md")),
                "{changed:?}"
            );
            assert_eq!(new, Some(SkillProblem::NotApproved));
            assert_eq!(ready, None);
            assert_eq!(said_to_be_for, [None, None, Some("Any.")]);
        }
    }

    #[test]
    fn no_skill_can_be_used_without_the_approvals_or_the_sandbox() {
        let project = Project::new("none");
        let outside = Policy {
            sandbox: Some(SandboxSetting::Outside),
            ..Policy::default()
        };

        let unread = project.listed(&Policy::default(), &Err("it is damaged".to_owned()));
        let outside = project.listed(&outside, &Ok(project.pins()));

        for (listed, why) in [
            (unread, "it is damaged"),
            (outside, NEW_SESSIONS_ARE_OUTSIDE),
        ] {
            let because = Some(SkillProblem::CanNotBeUsed(why.to_owned()));
            assert!(
                listed.iter().all(|skill| skill.problem == because),
                "{listed:?}"
            );
        }
    }

    #[test]
    fn a_skill_of_the_session_that_is_gone_from_its_folder_comes_last() {
        let project = Project::new("gone");
        let here = |name: &str| SessionSkill {
            skill: OfferedSkill {
                name: name.to_owned(),
                description: "Any.".to_owned(),
                from: SkillPlace::Workspace,
                pin_sha256: "77aa".to_owned(),
            },
            is_on: true,
        };

        let in_session = [here("before"), here("ready")];
        let policy = with_off(&["before"]);
        let mut own = in_folders(project.found(), &policy, &project.0, &Ok(Pins::default()));
        add_those_gone(&mut own, &policy, &project.0, None, &in_session);

        assert_eq!(own.len(), 4);
        assert_eq!(own[3].found.name, "before");
        assert!(!own[3].is_on);
        let gone = SkillProblem::CanNotBeUsed("its folder is gone".to_owned());
        assert_eq!(own[3].problem, Some(gone));
        assert_eq!(own[3].description.as_deref(), Some("Any."));
    }
}
