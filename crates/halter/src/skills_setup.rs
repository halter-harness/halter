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
