//! Which of the user's skills a new session gets, and the copy of them that it reads.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use halter_core::extensions::{Extensions, OfferedSkill, SkillPlace};
use halter_core::grant::GrantedValues;
use halter_core::pins::{ApprovedPin, PinChange, Pins};
use halter_core::policy::Policy;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::skills::{
    BROWSER_CHECK, FoundSkill, FoundSkills, MOST_SKILL_LIST_BYTES, MOST_SKILLS_LISTED, Skill,
    copy_skills, find_skills, fitting_in_the_list, waiting_copy,
};

use crate::halter_home::{home_folder, pins_path};
use halter_core::unseen_characters::with_unseen_written_out;

/// The most names one sentence lists.
const MOST_NAMES_SAID: usize = 5;

/// The skills there are for a new session, and what the user approved and turned off of them.
#[derive(Debug)]
pub(crate) struct FoundAndApproved {
    found: FoundSkills,
    /// The names of those that the policy file has off.
    off: BTreeSet<String>,
    pins: Result<Pins, String>,
}

impl FoundAndApproved {
    /// Looks for the skills of a session in `workspace`, whose links are followed already, by the
    /// `policy` for it.
    pub(crate) fn in_workspace(workspace: &Path, policy: &Policy) -> FoundAndApproved {
        // With no home folder for Halter there is nowhere a yes could have been kept.
        let pins = pins_path().map_or_else(
            |_| Ok(Pins::default()),
            |path| Pins::read(&path).map_err(|error| error.to_string()),
        );
        FoundAndApproved {
            found: find_skills(workspace, home_folder().as_deref()).with_built_in(),
            off: policy.extensions.skills_off.clone(),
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
    let (chosen, mut notices) = choose(&skills.found, pins, &skills.off, refusal);
    let (offered, not_copied) = copied(&chosen, &waiting_copy(sessions_dir, session_id));
    notices.extend(not_copied);
    // A folder or a file can be named after a credential, and a CI log keeps what is printed.
    let masked = notices.iter().map(|notice| granted.masked(notice));
    (offered, masked.collect())
}

/// The `sandbox` for the commands of a session that has `skills`: with Halter's own skill for a
/// browser among them, they may start one. No other skill opens that, whatever its name.
pub(crate) fn sandbox_with(
    skills: &[OfferedSkill],
    sandbox: Option<SessionSandbox>,
) -> Option<SessionSandbox> {
    if skills.iter().any(starts_a_browser) {
        sandbox.map(SessionSandbox::with_test_browsers)
    } else {
        sandbox
    }
}

/// The skills among `extensions`.
pub(crate) fn skills_in(extensions: Option<&Extensions>) -> &[OfferedSkill] {
    extensions.map_or(&[], |extensions| &extensions.skills)
}

fn starts_a_browser(skill: &OfferedSkill) -> bool {
    skill.from == SkillPlace::Halter && skill.name == BROWSER_CHECK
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
pub(crate) fn shows_too_much(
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
    holds_a_hidden_file(skill, |path| sandbox.hides(path))
}

/// Why a skill is left out when `is_hidden` says that commands may not read one of its files. The
/// session's copy would show it to them.
pub(crate) fn holds_a_hidden_file(
    skill: &Skill,
    is_hidden: impl Fn(&Path) -> bool,
) -> Option<String> {
    skill
        .first_hidden(is_hidden)
        .map(|file| format!("commands are not allowed to read its file {file}"))
}

/// What becomes of one of the skills that were found.
#[derive(Debug)]
pub(crate) enum Standing {
    /// A session gets it: its files are what the user approved.
    On(Skill),
    /// The user has not approved it.
    NotApproved,
    /// It is not what the user approved, and these are the differences.
    Changed(Vec<PinChange>),
    /// The user approved it, and it can't be used for this reason.
    Unusable(String),
    /// A skill of the same name is on that goes before it: the project's before the user's own,
    /// and either before the one that comes with Halter.
    BehindAnother,
    /// The skills before it fill the list the model gets.
    PastTheLimit,
    /// The user turned it off in the policy file. This is what else there is to say of it.
    Off(Box<Standing>),
}

impl Standing {
    /// The skill, when a session gets it.
    pub(crate) fn skill(&self) -> Option<&Skill> {
        if let Standing::On(skill) = self {
            Some(skill)
        } else {
            None
        }
    }

    /// What it is with the user's switch left aside.
    pub(crate) fn unless_off(&self) -> &Standing {
        if let Standing::Off(otherwise) = self {
            otherwise
        } else {
            self
        }
    }
}

/// What becomes of each skill in `found`, in the same order, with what `pins` approve, with those
/// named in `off` turned off and when `refusal` gives a reason against some.
pub(crate) fn standings(
    found: &FoundSkills,
    pins: &Pins,
    off: &BTreeSet<String>,
    refusal: impl Fn(&Skill) -> Option<String>,
) -> Vec<Standing> {
    let mut standings: Vec<Standing> = Vec::new();
    for skill in &found.skills {
        // One that can't be used leaves the next of its name in place.
        let is_taken = standings
            .iter()
            .any(|before| matches!(before.unless_off(), Standing::On(on) if on.name == skill.name));
        let standing = match pins.skills.get(&skill.approval_name()) {
            _ if is_taken => Standing::BehindAnother,
            // What nobody approved is not even read.
            None => Standing::NotApproved,
            Some(yes) => as_approved(skill, yes, &refusal),
        };
        standings.push(if off.contains(&skill.name) {
            Standing::Off(Box::new(standing))
        } else {
            standing
        });
    }
    let listed = standings.iter().filter_map(Standing::skill);
    let fitting = fitting_in_the_list(listed.map(|on| (&*on.name, &*on.description)));
    let on = standings.iter_mut().filter(|one| one.skill().is_some());
    for past in on.skip(fitting) {
        *past = Standing::PastTheLimit;
    }
    standings
}

/// Of the skills that were `found`, those that `pins` approve, that are not named in `off`, that
/// `refusal` gives no reason against and that fit in the list, and a sentence for each thing the
/// user should know. One that is off is no news to them.
fn choose(
    found: &FoundSkills,
    pins: &Pins,
    off: &BTreeSet<String>,
    refusal: impl Fn(&Skill) -> Option<String>,
) -> (Vec<Skill>, Vec<String>) {
    let mut notices = unreadable_places(found);
    let mut waiting = Vec::new();
    let mut past = Vec::new();
    let mut chosen = Vec::new();
    for (skill, standing) in found
        .skills
        .iter()
        .zip(standings(found, pins, off, refusal))
    {
        let name = name_among(skill, found);
        match standing {
            Standing::On(skill) => chosen.push(skill),
            // Every Halter has it, so a user who never added it hears nothing of it.
            Standing::NotApproved if comes_with_halter(skill) => {}
            Standing::NotApproved => waiting.push(name),
            Standing::Changed(changes) => {
                let why = format!("it changed since you approved it: {}", changed(&changes));
                let left_out = left_out(&[name], &why);
                notices.push(format!("{left_out} {}", how_to_approve("it")));
            }
            Standing::Unusable(why) => notices.push(left_out(&[name], &why)),
            // Without a yes it would not be on either way.
            Standing::BehindAnother if pins.skills.contains_key(&skill.approval_name()) => {
                notices.push(behind_another(skill));
            }
            Standing::BehindAnother | Standing::Off(_) => {}
            Standing::PastTheLimit => past.push(skill.name.clone()),
        }
    }
    if !waiting.is_empty() {
        let them = if waiting.len() == 1 { "it" } else { "them" };
        let left_out = left_out(&waiting, &format!("you have not approved {them}"));
        notices.push(format!("{left_out} {}", how_to_approve(them)));
    }
    if !past.is_empty() {
        notices.push(left_out(&past, &past_the_limit()));
    }
    (chosen, notices)
}

/// A sentence for each place whose skills could not be looked for.
pub(crate) fn unreadable_places(found: &FoundSkills) -> Vec<String> {
    let sentence = |(folder, error): &(PathBuf, io::Error)| {
        let folder = with_unseen_written_out(&folder.to_string_lossy());
        format!("Halter leaves out the skills in {folder}, because {error}.")
    };
    found.unreadable.iter().map(sentence).collect()
}

/// The sentence for a `skill` when another of its name is on that goes before it.
pub(crate) fn behind_another(skill: &FoundSkill) -> String {
    let name = with_unseen_written_out(&skill.name);
    if comes_with_halter(skill) {
        format!(
            "Halter leaves out the skill {name} that comes with it, because another one named \
             {name} is on."
        )
    } else {
        format!(
            "Halter leaves out your own skill {name}, because this project has one named {name}."
        )
    }
}

/// Whether the skill is one that comes inside the Halter binary.
pub(crate) fn comes_with_halter(skill: &FoundSkill) -> bool {
    skill.from == SkillPlace::Halter
}

/// Why the skills past the end of the list are left out.
pub(crate) fn past_the_limit() -> String {
    format!(
        "a session gets at most {MOST_SKILLS_LISTED} skills and {} KB of their descriptions",
        MOST_SKILL_LIST_BYTES / 1024
    )
}

/// The sentence that says how the user can approve `them`, the skill or skills just named.
fn how_to_approve(them: &str) -> String {
    format!("To read and approve {them}, run halter skills review in a terminal.")
}

/// What becomes of a skill that the user said `yes` to.
fn as_approved(
    skill: &FoundSkill,
    yes: &ApprovedPin,
    refusal: impl Fn(&Skill) -> Option<String>,
) -> Standing {
    let read = match Skill::read(skill) {
        Ok(read) => read,
        Err(error) => return Standing::Unusable(error.to_string()),
    };
    let changes = read.pin().changes_since(&yes.pin);
    if !changes.is_empty() {
        return Standing::Changed(changes);
    }
    refusal(&read).map_or(Standing::On(read), Standing::Unusable)
}

/// The skill's name, with whose it is when more than one place has one of that name.
pub(crate) fn name_among(skill: &FoundSkill, found: &FoundSkills) -> String {
    let same_name = |other: &&FoundSkill| other.name == skill.name;
    match skill.from {
        _ if found.skills.iter().filter(same_name).count() < 2 => skill.name.clone(),
        SkillPlace::Workspace => format!("{} (this project's)", skill.name),
        SkillPlace::Home => format!("{} (your own)", skill.name),
        SkillPlace::Halter => format!("{} (comes with Halter)", skill.name),
    }
}

/// The sentence that says the skills `names` are left out, and `why`.
pub(crate) fn left_out(names: &[String], why: &str) -> String {
    let skills = if names.len() == 1 { "skill" } else { "skills" };
    let sentence = format!(
        "Halter leaves out the {skills} {}, because {why}.",
        names_in_words(names)
    );
    // The names, the paths in a skill and what its front part says are the author's own.
    with_unseen_written_out(&sentence.replace('\n', " "))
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

/// The first of the `changes` since the user's yes, and how many more there are.
pub(crate) fn changed(changes: &[PinChange]) -> String {
    let first = changes.first().map(PinChange::to_string);
    let first = first.unwrap_or_default();
    match changes.len().saturating_sub(1) {
        0 => first,
        more => format!("{first}, and {more} more"),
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

        let (chosen, notices) = choose(&found, &yes_to_all(&found), &BTreeSet::new(), |skill| {
            (skill.name == "skill-10").then(|| "it is the first".to_owned())
        });

        assert_eq!(chosen.len(), MOST_SKILLS_LISTED);
        assert_eq!(chosen[0].name, "skill-11");
        assert_eq!(
            notices,
            [
                "Halter leaves out the skill skill-10, because it is the first.",
                "Halter leaves out the skills skill-31, skill-32, skill-33, skill-34, skill-35 and \
                 3 more, because a session gets at most 20 skills and 8 KB of their descriptions."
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

        let (refused, notices) = choose(&found, &pins, &BTreeSet::new(), |skill| {
            (skill.from == SkillPlace::Workspace).then(|| "it is refused".to_owned())
        });
        assert_eq!(refused[0].description, "The user's own.");
        assert_eq!(
            notices,
            ["Halter leaves out the skill pdf (this project's), because it is refused."]
        );

        scratch.skill("project", "pdf", "Changed.");
        let (changed, notices) = choose(&found, &pins, &BTreeSet::new(), |_| None);
        assert_eq!(changed[0].description, "The user's own.");
        assert_eq!(
            notices,
            [
                "Halter leaves out the skill pdf (this project's), because it changed since you \
                 approved it: the file SKILL.md has changed. To read and approve it, run halter \
                 skills review in a terminal."
            ]
        );

        scratch.skill("home", "pdf", "Changed too.");
        let (none, notices) = choose(&found, &pins, &BTreeSet::new(), |_| None);
        assert_eq!(none, []);
        assert_eq!(
            notices[1],
            "Halter leaves out the skill pdf (your own), because it changed since you approved \
             it: the file SKILL.md has changed. To read and approve it, run halter skills review \
             in a terminal."
        );
    }

    #[test]
    fn the_users_own_skill_behind_a_projects_one_is_named_only_when_it_was_approved() {
        let scratch = Scratch::new("behind");
        scratch.skill("project", "pdf", "The project's.");
        scratch.skill("home", "pdf", "The user's own.");
        let found = scratch.found();
        let mut pins = yes_to_all(&found);

        let (chosen, notices) = choose(&found, &pins, &BTreeSet::new(), |_| None);
        assert_eq!(chosen[0].description, "The project's.");
        assert_eq!(
            notices,
            ["Halter leaves out your own skill pdf, because this project has one named pdf."]
        );

        let own = found.skills.iter().find(|one| one.from == SkillPlace::Home);
        pins.skills.remove(&own.unwrap().approval_name());
        let (_, notices) = choose(&found, &pins, &BTreeSet::new(), |_| None);
        assert_eq!(notices, Vec::<String>::new());
    }

    #[test]
    fn a_skill_that_is_off_takes_no_place_and_is_no_news() {
        let scratch = Scratch::new("off");
        for number in 10..31 {
            scratch.skill("project", &format!("skill-{number}"), "Any.");
        }
        scratch.skill("home", "skill-10", "The user's own.");
        scratch.skill("project", "unseen", "Nobody approved it.");
        let found = scratch.found();
        let mut pins = yes_to_all(&found);
        let unseen = found.skills.last().unwrap();
        pins.skills.remove(&unseen.approval_name());
        let off: BTreeSet<String> = ["skill-10", "unseen"].map(str::to_owned).into();

        let (chosen, notices) = choose(&found, &pins, &off, |_| None);

        assert_eq!(chosen.len(), MOST_SKILLS_LISTED);
        assert_eq!(chosen[0].name, "skill-11");
        assert_eq!(notices, Vec::<String>::new());
        let standings = standings(&found, &pins, &off, |_| None);
        let otherwise = [0, 1, 22].map(|place: usize| {
            assert!(matches!(standings[place], Standing::Off(_)), "{place}");
            standings[place].unless_off()
        });
        assert!(matches!(
            otherwise,
            [
                Standing::On(_),
                Standing::BehindAnother,
                Standing::NotApproved
            ]
        ));
    }

    #[test]
    fn a_place_that_can_not_be_looked_in_is_named_with_the_reason() {
        let scratch = Scratch::new("closed-place");
        std::fs::create_dir_all(scratch.0.join("project/.agents")).unwrap();
        std::fs::write(scratch.0.join("project/.agents/skills"), "A file.").unwrap();

        let (_, notices) = choose(&scratch.found(), &Pins::default(), &BTreeSet::new(), |_| {
            None
        });

        let place = scratch.0.join("project/.agents/skills");
        let start = format!(
            "Halter leaves out the skills in {}, because ",
            place.display()
        );
        assert_eq!(notices.len(), 1);
        assert!(notices[0].starts_with(&start), "{notices:?}");
    }

    #[test]
    fn what_a_skill_calls_itself_cannot_write_to_the_terminal() {
        let scratch = Scratch::new("terminal");
        scratch.skill("project", "form\u{1b}[2J\ns\u{202e}", "Any.");

        let (_, notices) = choose(&scratch.found(), &Pins::default(), &BTreeSet::new(), |_| {
            None
        });

        assert_eq!(
            notices,
            [
                "Halter leaves out the skill form\\u{1b}[2J s\\u{202e}, because you have not \
                 approved it. To read and approve it, run halter skills review in a terminal."
            ]
        );
    }

    #[test]
    fn a_copy_that_cannot_be_made_leaves_every_skill_out() {
        let scratch = Scratch::new("copy");
        scratch.skill("project", "pdf", "Forms.");
        let found = scratch.found();
        let (chosen, _) = choose(&found, &yes_to_all(&found), &BTreeSet::new(), |_| None);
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
        let skills = FoundAndApproved {
            found,
            off: BTreeSet::new(),
            pins,
        };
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
    fn approvals_that_can_not_be_read_are_told_also_when_the_only_skill_is_halters_own() {
        let scratch = Scratch::new("unreadable");
        let problem = Err("cannot read pins.json".to_owned());
        assert_eq!(
            without_a_sandbox(scratch.found().with_built_in(), problem),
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

    #[test]
    fn the_skill_that_comes_with_halter_waits_in_silence_and_goes_last_of_its_name() {
        let scratch = Scratch::new("built-in");
        let nothing_off = BTreeSet::new();
        let found = scratch.found().with_built_in();

        let (chosen, notices) = choose(&found, &Pins::default(), &nothing_off, |_| None);
        assert_eq!((chosen.len(), notices), (0, Vec::new()));

        scratch.skill("project", BROWSER_CHECK, "The project's.");
        scratch.skill("home", BROWSER_CHECK, "The user's own.");
        let found = scratch.found().with_built_in();
        let (chosen, notices) = choose(&found, &yes_to_all(&found), &nothing_off, |_| None);

        let chosen: Vec<_> = chosen.iter().map(|skill| &*skill.description).collect();
        assert_eq!(chosen, ["The project's."]);
        assert_eq!(
            notices,
            [
                "Halter leaves out your own skill browser-check, because this project has one \
                 named browser-check.",
                "Halter leaves out the skill browser-check that comes with it, because another \
                 one named browser-check is on.",
            ]
        );
        let (_, notices) = choose(&found, &yes_to_all(&found), &nothing_off, |_| {
            Some("it is refused".to_owned())
        });
        let last = notices.last().unwrap();
        assert!(last.contains("browser-check (comes with Halter)"), "{last}");
    }

    #[test]
    fn only_halters_own_skill_for_it_lets_commands_start_a_browser() {
        let found = FoundSkills::default().with_built_in();
        let halters = Skill::read(&found.skills[0]).unwrap().offered();
        let from_the_user = OfferedSkill {
            from: SkillPlace::Home,
            ..halters.clone()
        };
        let another = OfferedSkill {
            name: "another".to_owned(),
            ..halters.clone()
        };

        assert!(starts_a_browser(&halters));
        assert!(!starts_a_browser(&from_the_user));
        assert!(!starts_a_browser(&another));
    }
}
