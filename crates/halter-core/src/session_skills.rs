//! Which skills a session has on, as its record says, and what the model is told when that changes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::event::{Entry, Line};
use crate::extensions::OfferedSkill;
use crate::skills::list_line;

/// The line that opens what the model is told about skills that were switched since it last heard
/// of them.
pub(crate) const SKILLS_CHANGED_OPEN: &str = "<skills_changed>\nYour skills changed.\n";

/// The start of the line that names the skills that are off now.
pub(crate) const SKILLS_NOW_OFF: &str = "Off now, so their files are gone and you can't use them:";

/// The line above the skills that are on now.
pub(crate) const SKILLS_NOW_ON: &str = "On now. When a task matches one, read its SKILL.md with \
    the shell before you start. The paths in a skill are relative to its folder.\n";

/// The line that closes it, followed by the blank line before the user's words.
pub(crate) const SKILLS_CHANGED_CLOSE: &str = "</skills_changed>\n\n";

/// A skill that a session has been given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSkill {
    /// The skill, in the version the session got last.
    pub skill: OfferedSkill,
    /// Whether commands can read it.
    pub is_on: bool,
}

/// The skills that the session of `lines` has been given, by name, with whether each is on after
/// them. A rewind changes nothing about them.
pub fn recorded_skills(lines: &[Line]) -> BTreeMap<String, SessionSkill> {
    let mut skills = BTreeMap::new();
    for line in lines {
        take_in(&mut skills, &line.entry);
    }
    skills
}

/// The skills that the user switched off in the session of `lines`, by name, and did not switch on
/// again. A rewind changes nothing about them.
pub fn recorded_skills_off(lines: &[Line]) -> BTreeSet<String> {
    let changes = lines.iter().filter_map(|line| match &line.entry {
        Entry::SessionChanged(change) => Some(&change.skills),
        _ => None,
    });
    let mut last = BTreeMap::new();
    last.extend(changes.flatten().map(|one| (&one.skill.name, one.on)));
    let off = last.into_iter().filter(|(_, is_on)| !is_on);
    off.map(|(name, _)| name.clone()).collect()
}

/// Takes in what `entry` says of the session's skills.
fn take_in(skills: &mut BTreeMap<String, SessionSkill>, entry: &Entry) {
    let given: Vec<(&OfferedSkill, bool)> = match entry {
        Entry::SessionStarted(manifest) => {
            let offered = manifest.extensions.iter().flat_map(|given| &given.skills);
            offered.map(|skill| (skill, true)).collect()
        }
        Entry::SessionChanged(change) => {
            let switched = change.skills.iter();
            switched.map(|one| (&one.skill, one.on)).collect()
        }
        Entry::SessionResumed { skills: usable, .. } => {
            for (name, skill) in skills {
                // A process that names none can read them all, or it takes no prompt.
                let is_usable =
                    |usable: &Vec<OfferedSkill>| usable.iter().any(|one| one.name == *name);
                skill.is_on = usable.as_ref().is_none_or(is_usable);
            }
            return;
        }
        _ => return,
    };
    for (skill, is_on) in given {
        let skill = skill.clone();
        skills.insert(skill.name.clone(), SessionSkill { skill, is_on });
    }
}

/// What the model is told of the session's skills above each prompt and message of the user on
/// `path`, by its line, where they are not as it heard last. `lines` is the whole record, since a
/// switch holds whatever a rewind takes back, and `path` is its active path.
pub(crate) fn told_before_words(lines: &[Line], path: &[&Line]) -> BTreeMap<u64, String> {
    let mut told = BTreeMap::new();
    let mut now = BTreeMap::new();
    let mut heard = None;
    let mut words = path
        .iter()
        .filter(|line| {
            matches!(
                line.entry,
                Entry::PromptStarted { .. } | Entry::UserMessage { .. }
            )
        })
        .map(|line| line.seq)
        .peekable();
    for line in lines {
        take_in(&mut now, &line.entry);
        // The first message lists the skills of the first line.
        let heard = heard.get_or_insert_with(|| now.clone());
        if words.next_if_eq(&line.seq).is_some() {
            if let Some(text) = difference(heard, &now) {
                told.insert(line.seq, text);
            }
            heard.clone_from(&now);
        }
    }
    told
}

/// What a model that `heard` of the session's skills is told now, or none where nothing changed.
fn difference(
    heard: &BTreeMap<String, SessionSkill>,
    now: &BTreeMap<String, SessionSkill>,
) -> Option<String> {
    let changed = now.iter().filter(|(name, skill)| match heard.get(*name) {
        Some(before) => before != *skill,
        None => skill.is_on,
    });
    let (on, off): (Vec<_>, Vec<_>) = changed
        .map(|(_, skill)| skill)
        .partition(|skill| skill.is_on);
    if on.is_empty() && off.is_empty() {
        return None;
    }
    let mut text = SKILLS_CHANGED_OPEN.to_owned();
    if !off.is_empty() {
        let names: Vec<&str> = off.iter().map(|skill| skill.skill.name.as_str()).collect();
        // Writing to a String cannot fail.
        let _ = writeln!(text, "{SKILLS_NOW_OFF} {}.", names.join(", "));
    }
    if !on.is_empty() {
        text.push_str(SKILLS_NOW_ON);
        let lines = on
            .iter()
            .map(|skill| list_line(&skill.skill.name, &skill.skill.description));
        text.extend(lines);
    }
    text.push_str(SKILLS_CHANGED_CLOSE);
    Some(text)
}
