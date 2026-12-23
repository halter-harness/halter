//! Which of the user's skills a new session gets, and the copy of them that it reads.

use std::path::Path;

use halter_core::extensions::{OfferedSkill, SkillPlace};
use halter_core::grant::GrantedValues;
use halter_core::pins::{ApprovedPin, PinChange, Pins};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::skills::{
    FoundSkill, FoundSkills, MOST_SKILL_LIST_BYTES, MOST_SKILLS_LISTED, Skill, copy_skills,
    find_skills, split_at_limit, waiting_copy,
};

use crate::halter_home::{home_folder, pins_path};
use crate::ui::gate_question::shown_in_order;

/// The most names one sentence lists.
const MOST_NAMES_SAID: usize = 5;

/// The skills there are for a new session, and what the user approved of them.
#[derive(Debug)]
pub(crate) struct FoundAndApproved {
    found: FoundSkills,
    pins: Result<Pins, String>,
}

impl FoundAndApproved {
    /// Looks for the skills of a session in `workspace`, whose links are followed already.
    pub(crate) fn in_workspace(workspace: &Path) -> FoundAndApproved {
        // With no home folder for Halter there is nowhere a yes could have been kept.
        let pins = pins_path().map_or_else(
            |_| Ok(Pins::default()),
            |path| Pins::read(&path).map_err(|error| error.to_string()),
        );
        FoundAndApproved {
            found: find_skills(workspace, home_folder().as_deref()),
            pins,
        }
    }

    /// Whether the user approved any of them, so the session may get a copy. Which ones it gets
    /// is known once its sandbox is.
    pub(crate) fn any_approved(&self) -> bool {
        let is_approved = |pins: &Pins| {
            let mut skills = self.found.skills.iter();
            skills.any(|skill| pins.skills.contains_key(&skill.approval_name()))
        };
        self.pins.as_ref().is_ok_and(is_approved)
    }
}

/// Picks the skills that session `session_id` gets, and writes its copy of them to where its
/// record picks it up. Returns them as line 0 has them, and a sentence for each thing the user
/// should know.
///
/// Only a skill whose files are byte for byte what the user approved is among them. A session
/// with no sandbox of Halter's gets none, as it is offered no extension of any kind, and when the
/// copy could not be made it gets none either.
pub(crate) fn skills_setup(
    skills: &FoundAndApproved,
    sandbox: Option<&SessionSandbox>,
    sessions_dir: &Path,
    session_id: &str,
) -> (Vec<OfferedSkill>, Vec<String>) {
    let pins = match &skills.pins {
        Ok(pins) => pins,
        Err(_) if skills.found.skills.is_empty() => return (Vec::new(), Vec::new()),
        Err(error) => {
            let why = format!("Halter leaves out every skill: {error}.");
            return (Vec::new(), vec![why]);
        }
    };
    let Some(sandbox) = sandbox else {
        let off = "Your skills are off, because Halter adds no sandbox here.".to_owned();
        let off = skills.any_approved().then_some(off);
        return (Vec::new(), off.into_iter().collect());
    };
    let granted = sandbox.granted_values();
    let refusal = |skill: &Skill| shows_too_much(skill, sandbox, &granted);
    let (chosen, mut notices) = choose(&skills.found, pins, refusal);
    let (offered, not_copied) = copied(&chosen, &waiting_copy(sessions_dir, session_id));
    notices.extend(not_copied);
    // A folder or a file can be named after a credential, and a CI log keeps what is printed.
    let masked = notices.iter().map(|notice| granted.masked(notice));
    (offered, masked.collect())
}

/// Writes the `copy` of the `chosen` skills. Returns them as line 0 has them, or none and a
/// sentence on why.
fn copied(chosen: &[Skill], copy: &Path) -> (Vec<OfferedSkill>, Option<String>) {
    if chosen.is_empty() {
        return (Vec::new(), None);
    }
    match copy_skills(chosen, copy) {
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

/// What in `skill` a session in `sandbox`, which was `granted` some credentials, must not see, or
/// none.
fn shows_too_much(
    skill: &Skill,
    sandbox: &SessionSandbox,
    granted: &GrantedValues,
) -> Option<String> {
    for (part, text) in [("name", &skill.name), ("description", &skill.description)] {
        if granted.are_in(text) {
            return Some(format!(
                "its {part} holds a credential this session was granted"
            ));
        }
    }
    skill
        .first_hidden(|path| sandbox.hides(path))
        .map(|file| format!("commands are not allowed to read its file {file}"))
}

/// Of the skills that were `found`, those that `pins` approve, that `refusal` gives no reason against
/// and that fit in the list, and a sentence for each thing the user should know.
fn choose(
    found: &FoundSkills,
    pins: &Pins,
    refusal: impl Fn(&Skill) -> Option<String>,
) -> (Vec<Skill>, Vec<String>) {
    let mut notices: Vec<String> = found
        .unreadable
        .iter()
        .map(|(folder, error)| {
            let folder = shown_in_order(&folder.to_string_lossy());
            format!("Halter leaves out the skills in {folder}, because {error}.")
        })
        .collect();
    let mut waiting = Vec::new();
    let mut usable: Vec<Skill> = Vec::new();
    for skill in &found.skills {
        let yes = pins.skills.get(&skill.approval_name());
        // The project's comes first. One that can't be used leaves the user's own in place.
        if usable.last().is_some_and(|used| used.name == skill.name) {
            if yes.is_some() {
                notices.push(format!(
                    "Halter leaves out your own skill {0}, because this project has one named {0}.",
                    shown_in_order(&skill.name)
                ));
            }
            continue;
        }
        let Some(yes) = yes else {
            // What nobody approved is not even read.
            waiting.push(name_among(skill, found));
            continue;
        };
        let read = as_approved(skill, yes);
        match read.and_then(|read| refusal(&read).map_or(Ok(read), Err)) {
            Ok(read) => usable.push(read),
            Err(why) => notices.push(left_out(&[name_among(skill, found)], &why)),
        }
    }
    if !waiting.is_empty() {
        let them = if waiting.len() == 1 { "it" } else { "them" };
        notices.push(left_out(&waiting, &format!("you have not approved {them}")));
    }
    let (chosen, past) = split_at_limit(usable);
    if !past.is_empty() {
        let names: Vec<String> = past.into_iter().map(|skill| skill.name).collect();
        let limit = format!(
            "a session gets at most {MOST_SKILLS_LISTED} skills and {} KiB of their descriptions",
            MOST_SKILL_LIST_BYTES / 1024
        );
        notices.push(left_out(&names, &limit));
    }
    (chosen, notices)
}

/// The skill, when its files are what the user said `yes` to, or why it can't be used.
fn as_approved(skill: &FoundSkill, yes: &ApprovedPin) -> Result<Skill, String> {
    let read = Skill::read(skill).map_err(|error| error.to_string())?;
    match read.pin().changes_since(&yes.pin).as_slice() {
        [] => Ok(read),
        changes => Err(changed(changes)),
    }
}

/// The skill's name, with whose it is when both places have one of that name.
fn name_among(skill: &FoundSkill, found: &FoundSkills) -> String {
    let same_name = |other: &&FoundSkill| other.name == skill.name;
    match skill.from {
        _ if found.skills.iter().filter(same_name).count() < 2 => skill.name.clone(),
        SkillPlace::Workspace => format!("{} (this project's)", skill.name),
        SkillPlace::Home => format!("{} (your own)", skill.name),
    }
}

/// The sentence that says the skills `names` are left out, and `why`.
fn left_out(names: &[String], why: &str) -> String {
    let skills = if names.len() == 1 { "skill" } else { "skills" };
    let sentence = format!(
        "Halter leaves out the {skills} {}, because {why}.",
        names_in_words(names)
    );
    // The names, the paths in a skill and what its front part says are the author's own.
    shown_in_order(&sentence.replace('\n', " "))
}

/// The names as a sentence has them, such as `a, b and c`, and past a few how many more.
fn names_in_words(names: &[String]) -> String {
    let mut words: Vec<String> = names.iter().take(MOST_NAMES_SAID).cloned().collect();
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

        fn skill(&self, place: &str, name: &str, description: &str) {
            let folder = self.0.join(place).join(".agents/skills").join(name);
            std::fs::create_dir_all(&folder).unwrap();
            let text = format!("---\nname: {name}\ndescription: {description}\n---\n");
            std::fs::write(folder.join("SKILL.md"), text).unwrap();
        }

        fn found(&self) -> FoundSkills {
            find_skills(&self.0.join("project"), Some(&self.0.join("home")))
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
    fn skills_past_the_limit_are_named_and_a_refused_one_takes_no_place() {
        let scratch = Scratch::new("limit");
        for number in 10..39 {
            scratch.skill("project", &format!("skill-{number}"), "Any.");
        }
        let found = scratch.found();

        let (chosen, notices) = choose(&found, &yes_to_all(&found), |skill| {
            (skill.name == "skill-10").then(|| "it is the first".to_owned())
        });

        assert_eq!(chosen.len(), MOST_SKILLS_LISTED);
        assert_eq!(chosen[0].name, "skill-11");
        assert_eq!(
            notices,
            [
                "Halter leaves out the skill skill-10, because it is the first.",
                "Halter leaves out the skills skill-31, skill-32, skill-33, skill-34, skill-35 and \
                 3 more, because a session gets at most 20 skills and 8 KiB of their descriptions."
            ]
        );
    }

    #[test]
    fn the_users_own_skill_stands_in_for_a_projects_one_that_can_not_be_used() {
        let scratch = Scratch::new("stand-in");
        scratch.skill("project", "pdf", "The project's.");
        scratch.skill("home", "pdf", "The user's own.");
        let found = scratch.found();
        let pins = yes_to_all(&found);

        let (refused, notices) = choose(&found, &pins, |skill| {
            (skill.from == SkillPlace::Workspace).then(|| "it is refused".to_owned())
        });
        assert_eq!(refused[0].description, "The user's own.");
        assert_eq!(
            notices,
            ["Halter leaves out the skill pdf (this project's), because it is refused."]
        );

        scratch.skill("project", "pdf", "Changed.");
        let (changed, notices) = choose(&found, &pins, |_| None);
        assert_eq!(changed[0].description, "The user's own.");
        assert_eq!(
            notices,
            [
                "Halter leaves out the skill pdf (this project's), because it changed since you \
                 approved it: the file SKILL.md has changed."
            ]
        );

        scratch.skill("home", "pdf", "Changed too.");
        let (none, notices) = choose(&found, &pins, |_| None);
        assert_eq!(none, []);
        assert_eq!(
            notices[1],
            "Halter leaves out the skill pdf (your own), because it changed since you approved \
             it: the file SKILL.md has changed."
        );
    }

    #[test]
    fn what_a_skill_calls_itself_cannot_write_to_the_terminal() {
        let scratch = Scratch::new("terminal");
        scratch.skill("project", "form\u{1b}[2J\ns\u{202e}", "Any.");

        let (_, notices) = choose(&scratch.found(), &Pins::default(), |_| None);

        assert_eq!(
            notices,
            [
                "Halter leaves out the skill form\\u{1b}[2J s\\u{202e}, because you have not \
                 approved it."
            ]
        );
    }

    #[test]
    fn a_copy_that_cannot_be_made_leaves_every_skill_out() {
        let scratch = Scratch::new("copy");
        scratch.skill("project", "pdf", "Forms.");
        let found = scratch.found();
        let (chosen, _) = choose(&found, &yes_to_all(&found), |_| None);
        assert_eq!(chosen.len(), 1);
        let file = scratch.0.join("sessions");
        std::fs::write(&file, "").unwrap();

        let (offered, why) = copied(&chosen, &waiting_copy(&file, "example-session"));

        assert_eq!(offered, []);
        let why = why.unwrap();
        assert!(
            why.starts_with(
                "Halter leaves out every skill, because it can't copy them for this session: "
            ),
            "{why}"
        );
    }
    /// What a session says of its skills when Halter adds no sandbox.
    fn without_a_sandbox(found: FoundSkills, pins: Result<Pins, String>) -> Vec<String> {
        let skills = FoundAndApproved { found, pins };
        let (offered, notices) = skills_setup(&skills, None, Path::new("/no-such-place"), "s1");
        assert_eq!(offered, []);
        notices
    }

    #[test]
    fn a_session_without_a_sandbox_says_so_only_when_that_costs_a_skill() {
        let scratch = Scratch::new("no-sandbox");
        scratch.skill("project", "pdf", "Fills in forms.");
        let approved = yes_to_all(&scratch.found());

        assert_eq!(
            without_a_sandbox(scratch.found(), Ok(approved)),
            ["Your skills are off, because Halter adds no sandbox here."]
        );
        let none = without_a_sandbox(scratch.found(), Ok(Pins::default()));
        assert_eq!(none, Vec::<String>::new());
    }

    #[test]
    fn approvals_that_can_not_be_read_are_told_only_when_there_are_skills() {
        let scratch = Scratch::new("unreadable");
        let problem = || Err("cannot read pins.json".to_owned());
        let none = without_a_sandbox(scratch.found(), problem());
        assert_eq!(none, Vec::<String>::new());

        scratch.skill("project", "pdf", "Fills in forms.");
        assert_eq!(
            without_a_sandbox(scratch.found(), problem()),
            ["Halter leaves out every skill: cannot read pins.json."]
        );
    }

    #[test]
    fn five_names_are_all_said_and_a_sixth_is_counted() {
        let names: Vec<String> = ('a'..='f').map(String::from).collect();
        assert_eq!(names_in_words(&names[..1]), "a");
        assert_eq!(names_in_words(&names[..5]), "a, b, c, d and e");
        assert_eq!(names_in_words(&names), "a, b, c, d, e and 1 more");
    }
}
