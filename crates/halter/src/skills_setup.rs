//! Which of the user's skills a new session gets, and the copy of them that it reads.

use std::path::Path;

use halter_core::extensions::OfferedSkill;
use halter_core::pins::{PinChange, Pins};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::skills::{
    FoundSkill, FoundSkills, MOST_SKILL_LIST_BYTES, MOST_SKILLS_LISTED, Skill, copy_skills,
    find_skills, split_at_limit, waiting_copy,
};

use crate::halter_home::{home_folder, pins_path};
use crate::ui::gate_question::shown_in_order;

/// The most names one sentence lists.
const MOST_NAMES_SAID: usize = 5;

/// The skills of a new session, and a sentence for each thing the user should know about them.
#[derive(Debug, Default)]
pub(crate) struct SkillsSetup {
    /// The ones the model is told of, in that order.
    pub(crate) chosen: Vec<Skill>,
    /// What the user should know.
    pub(crate) notices: Vec<String>,
}

/// The skills for a new session in `workspace`, whose links are followed already.
///
/// Only a skill whose files are byte for byte what the user approved is among them. A session with
/// no sandbox of Halter's gets none, as it is offered no extension of any kind.
pub(crate) fn skills_setup(workspace: &Path, sandbox: SandboxSetting) -> SkillsSetup {
    let found = find_skills(workspace, home_folder().as_deref());
    // With no home folder for Halter there is nowhere a yes could have been kept.
    let pins = pins_path().map_or_else(
        |_| Ok(Pins::default()),
        |path| Pins::read(&path).map_err(|error| error.to_string()),
    );
    match pins {
        Ok(pins) => choose(&found, &pins, sandbox),
        Err(_) if found.skills.is_empty() => SkillsSetup::default(),
        Err(error) => SkillsSetup {
            chosen: Vec::new(),
            notices: vec![format!("Halter leaves out every skill: {error}.")],
        },
    }
}

/// Writes the session's copy of `chosen` to where its record picks it up. Returns the skills as
/// line 0 has them, or none and a sentence on why when the copy could not be made.
pub(crate) fn copied(
    chosen: &[Skill],
    sessions_dir: &Path,
    session_id: &str,
) -> (Vec<OfferedSkill>, Option<String>) {
    if chosen.is_empty() {
        return (Vec::new(), None);
    }
    match copy_skills(chosen, &waiting_copy(sessions_dir, session_id)) {
        Ok(()) => (chosen.iter().map(Skill::offered).collect(), None),
        Err(error) => {
            let why = format!(
                "Halter leaves out every skill, because it can't copy them for this session: \
                 {error}."
            );
            (Vec::new(), Some(why))
        }
    }
}

/// Of the skills that were `found`, those that `pins` approve and that fit in the list.
fn choose(found: &FoundSkills, pins: &Pins, sandbox: SandboxSetting) -> SkillsSetup {
    let is_approved = |skill: &FoundSkill| pins.skills.contains_key(&skill.approval_name());
    if sandbox == SandboxSetting::Outside {
        let off = "Your skills are off, because Halter adds no sandbox here.";
        let approved = found.skills.iter().any(is_approved);
        return SkillsSetup {
            chosen: Vec::new(),
            notices: approved.then(|| off.to_owned()).into_iter().collect(),
        };
    }
    let mut notices: Vec<String> = found
        .unreadable
        .iter()
        .map(|(folder, error)| {
            let folder = shown_in_order(&folder.to_string_lossy());
            format!("Halter leaves out the skills in {folder}, because {error}.")
        })
        .collect();
    for own in found.replaced.iter().filter(|own| is_approved(own)) {
        notices.push(format!(
            "Halter leaves out your own skill {0}, because this project has one named {0}.",
            shown_in_order(&own.name)
        ));
    }
    let mut waiting = Vec::new();
    let mut approved = Vec::new();
    for skill in &found.skills {
        match pins.skills.get(&skill.approval_name()) {
            // What nobody approved is not even read.
            None => waiting.push(skill.name.as_str()),
            Some(yes) => match Skill::read(skill) {
                Err(why) => notices.push(left_out(&[&skill.name], &why.to_string())),
                Ok(read) => match read.pin().changes_since(&yes.pin).as_slice() {
                    [] => approved.push(read),
                    changes => notices.push(left_out(&[&skill.name], &changed(changes))),
                },
            },
        }
    }
    if !waiting.is_empty() {
        let them = if waiting.len() == 1 { "it" } else { "them" };
        notices.push(left_out(&waiting, &format!("you have not approved {them}")));
    }
    let (chosen, past) = split_at_limit(approved);
    if !past.is_empty() {
        let names: Vec<&str> = past.iter().map(|skill| skill.name.as_str()).collect();
        let limit = format!(
            "a session gets at most {MOST_SKILLS_LISTED} skills and {} KiB of their descriptions",
            MOST_SKILL_LIST_BYTES / 1024
        );
        notices.push(left_out(&names, &limit));
    }
    SkillsSetup { chosen, notices }
}

/// The sentence that says the skills `names` are left out, and `why`.
fn left_out(names: &[&str], why: &str) -> String {
    let skills = if names.len() == 1 { "skill" } else { "skills" };
    let sentence = format!(
        "Halter leaves out the {skills} {}, because {why}.",
        names_in_words(names)
    );
    // The names, the paths in a skill and what its front part says are the author's own.
    shown_in_order(&sentence.replace('\n', " "))
}

/// The names as a sentence has them, such as `a, b and c`, and past a few how many more.
fn names_in_words(names: &[&str]) -> String {
    let mut words: Vec<String> = names
        .iter()
        .take(MOST_NAMES_SAID)
        .map(|name| (*name).to_owned())
        .collect();
    if names.len() > MOST_NAMES_SAID {
        words.push(format!("{} more", names.len() - MOST_NAMES_SAID));
    }
    match words.split_last() {
        Some((last, before)) if !before.is_empty() => format!("{} and {last}", before.join(", ")),
        _ => words.concat(),
    }
}

/// What changed in a skill since the user's yes: the first change, and how many more there are.
fn changed(changes: &[PinChange]) -> String {
    let first = changes.first().map(PinChange::to_string);
    let first = first.unwrap_or_default();
    match changes.len().saturating_sub(1) {
        0 => format!("it changed since you approved it: {first}"),
        more => format!("it changed since you approved it: {first}, and {more} more"),
    }
}

#[cfg(test)]
mod tests {
    use halter_core::pins::ApprovedPin;

    use super::*;

    /// A scratch folder with a project in it, removed when dropped.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let name = format!("halter-skills-setup-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            // Left over only if an earlier run was killed; a missing folder is fine.
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.join("project")).unwrap();
            Scratch(path.canonicalize().unwrap())
        }

        fn skill(&self, name: &str, description: &str) {
            let folder = self.0.join("project/.agents/skills").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            let text = format!("---\nname: {name}\ndescription: {description}\n---\n");
            std::fs::write(folder.join("SKILL.md"), text).unwrap();
        }

        fn found(&self) -> FoundSkills {
            find_skills(&self.0.join("project"), None)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A drop cannot report an error, and a folder left there harms nothing.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A yes to every skill in `found` as it is now.
    fn yes_to_all(found: &FoundSkills) -> Pins {
        let mut pins = Pins::default();
        for skill in &found.skills {
            let yes = ApprovedPin {
                approved_at: "2027-01-10T09:00:00Z".parse().unwrap(),
                pin: Skill::read(skill).unwrap().pin(),
            };
            pins.skills.insert(skill.approval_name(), yes);
        }
        pins
    }

    #[test]
    fn skills_past_the_limit_are_named_and_not_chosen() {
        let scratch = Scratch::new("limit");
        for number in 10..38 {
            scratch.skill(&format!("skill-{number}"), "Any.");
        }
        let found = scratch.found();

        let setup = choose(&found, &yes_to_all(&found), SandboxSetting::Os);

        assert_eq!(setup.chosen.len(), MOST_SKILLS_LISTED);
        assert_eq!(
            setup.notices,
            [
                "Halter leaves out the skills skill-30, skill-31, skill-32, skill-33, skill-34 and \
                 3 more, because a session gets at most 20 skills and 8 KiB of their descriptions."
            ]
        );
    }

    #[test]
    fn what_a_skill_calls_itself_cannot_write_to_the_terminal() {
        let scratch = Scratch::new("terminal");
        scratch.skill("form\u{1b}[2J\ns\u{202e}", "Any.");

        let setup = choose(&scratch.found(), &Pins::default(), SandboxSetting::Os);

        assert_eq!(
            setup.notices,
            [
                "Halter leaves out the skill form\\u{1b}[2J s\\u{202e}, because you have not \
                 approved it."
            ]
        );
    }

    #[test]
    fn a_copy_that_cannot_be_made_leaves_every_skill_out() {
        let scratch = Scratch::new("copy");
        scratch.skill("pdf", "Forms.");
        let found = scratch.found();
        let chosen = choose(&found, &yes_to_all(&found), SandboxSetting::Os).chosen;
        assert_eq!(chosen.len(), 1);
        let file = scratch.0.join("sessions");
        std::fs::write(&file, "").unwrap();

        let (offered, why) = copied(&chosen, &file, "example-session");

        assert_eq!(offered, []);
        let why = why.unwrap();
        assert!(
            why.starts_with(
                "Halter leaves out every skill, because it can't copy them for this session: "
            ),
            "{why}"
        );
    }
}
