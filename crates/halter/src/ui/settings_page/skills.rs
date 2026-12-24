//! The settings page's list of skills, each with its switch.

use halter_core::policy::PolicyChange;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::skills::BROWSER_CHECK;
use halter_core::unseen_characters::with_unseen_written_out;

use super::hooks::how_many;
use super::servers::{here_and_in_new_sessions, on_or_off, saved_switch};
use super::{InForce, OnReturn, Row, Sheet, Table, ToReview};
use crate::listed_skills::{ListedSkill, SkillProblem, is_the_same};
use crate::skill_page::{in_one_row, place_words};
use crate::skills_setup::comes_with_halter;
use crate::ui::step_lines::cut;

/// The most columns a skill's name takes.
const LONGEST_NAME: usize = 30;

/// The most columns shown of what a skill says it is for, which can be a thousand characters.
const LONGEST_DESCRIPTION: usize = 160;

/// The row that opens the list.
pub(super) fn settings_row(skills: &[ListedSkill], in_force: &InForce) -> Row {
    let on = skills.iter().filter(|skill| here(skill, in_force)).count();
    let need_review = skills.iter().filter(|skill| {
        skill.is_on && needs_review(skill) && !waits_to_be_added(skill) && !here(skill, in_force)
    });
    let has_none = skills.iter().all(waits_to_be_added);
    let mut about = vec![
        "Folders with instructions for one kind of task. The model reads one when a task matches \
         it, and / with its name calls it."
            .to_owned(),
    ];
    if has_none {
        about.push(
            "To add one, put its folder in .agents/skills in the project, or in ~/.agents/skills \
             for all your projects."
                .to_owned(),
        );
    }
    let then = if skills.is_empty() {
        OnReturn::Nothing
    } else {
        OnReturn::Open(Sheet::Skills)
    };
    Row {
        name: "Skills".to_owned(),
        value: how_many(has_none, on, need_review.count()),
        more: Vec::new(),
        about,
        does: "open the skills".to_owned(),
        then,
        removes: None,
    }
}

/// The list of skills. There is at least one.
pub(super) fn skills_table(skills: &[ListedSkill], in_force: &InForce) -> Table {
    let rows = skills.iter().map(|skill| switch_row(skill, in_force));
    Table {
        headings: vec!["Skill", "Status", "Source"],
        rows: rows.collect(),
    }
}

/// Whether the skill is on in the open session.
fn here(skill: &ListedSkill, in_force: &InForce) -> bool {
    let mut skills = in_force.skills.iter();
    skills.any(|here| here.is_on && is_the_same(here, &skill.found))
}

/// Whether the skill comes with Halter and the user never added it.
fn waits_to_be_added(skill: &ListedSkill) -> bool {
    comes_with_halter(&skill.found) && skill.problem == Some(SkillProblem::NotApproved)
}

fn needs_review(skill: &ListedSkill) -> bool {
    match &skill.problem {
        Some(SkillProblem::NotApproved | SkillProblem::Changed(_)) => true,
        Some(SkillProblem::CanNotBeUsed(_)) | None => false,
    }
}

/// A skill with its switch. Return turns it off where the open session has it, or where new ones
/// alone do and this one can't get it, and on everywhere else.
fn switch_row(skill: &ListedSkill, in_force: &InForce) -> Row {
    let name = shown_name(&skill.found.name);
    let here = here(skill, in_force);
    let turns_on = !here && (!skill.is_on || in_force.may_get_skills);
    let is_held_off = turns_on && skill.is_off_above;
    // Also where this session can't get it, since the next one can.
    let is_reviewed = !here && !skill.is_off_above && needs_review(skill);
    let then = if is_reviewed {
        OnReturn::Review(ToReview::Skill(skill.found.clone()))
    } else if is_held_off || (!here && skill.problem.is_some()) {
        OnReturn::Nothing
    } else if skill.is_on == turns_on {
        OnReturn::SwitchSkill(skill.found.name.clone(), turns_on)
    } else {
        OnReturn::Change(PolicyChange::Skill {
            name: skill.found.name.clone(),
            on: turns_on,
        })
    };
    let description = skill.description.as_deref();
    let description = description.map(|text| cut(&in_one_row(text), LONGEST_DESCRIPTION));
    let mut about: Vec<String> = description.into_iter().collect();
    about.extend(why_not(skill, &name, here));
    if is_held_off {
        about.push(format!(
            "A [[project]] table for a folder above this one has {name} off. To turn it on here, \
             take it out of that table."
        ));
    }
    if !matches!(then, OnReturn::Nothing | OnReturn::Review(_)) {
        about.push(effect(&name, turns_on, here, in_force));
    }
    if turns_on && comes_with_halter(&skill.found) && skill.found.name == BROWSER_CHECK {
        about.push(NEW_SESSION_ON_A_MAC.to_owned());
    }
    Row {
        value: status(skill, here).to_owned(),
        more: vec![place_words(skill.found.from).to_owned()],
        about,
        does: if is_reviewed {
            format!("review {name}")
        } else {
            format!("turn {name} {}", on_or_off(turns_on))
        },
        name,
        then,
        removes: None,
    }
}

/// A folder's name, which can be anything, as one short row.
pub(super) fn shown_name(name: &str) -> String {
    cut(&in_one_row(name), LONGEST_NAME)
}

/// Whether the skill is on in the open session, and in new ones where that differs.
fn status(skill: &ListedSkill, here: bool) -> &'static str {
    match (needs_review(skill) && skill.is_on, here) {
        (true, false) if waits_to_be_added(skill) => "Not added",
        (true, true) => "On here. Needs review.",
        (true, false) => "Needs review",
        (false, _) => here_and_in_new_sessions(here, skill.is_on, skill.problem.is_none()),
    }
}

/// Why new sessions can't use the skill, or why this one can't get it either.
fn why_not(skill: &ListedSkill, name: &str, here: bool) -> Option<String> {
    Some(match skill.problem.as_ref()? {
        SkillProblem::NotApproved if comes_with_halter(&skill.found) => format!(
            "{name} comes with Halter, and no session uses it before you add it. A review shows \
             you all of it first."
        ),
        SkillProblem::NotApproved => format!(
            "You have not approved {name}, so no session uses it. A review shows you all of it \
             first."
        ),
        SkillProblem::Changed(change) => {
            let change = with_unseen_written_out(change);
            let then = if here {
                "This session keeps the version you approved. Turn it off to review the new one."
            } else {
                "A review shows you all of it as it is now."
            };
            format!("{name} changed since you approved it: {change}. {then}")
        }
        SkillProblem::CanNotBeUsed(why) => {
            let why = with_unseen_written_out(why);
            if here {
                format!("New sessions can't use {name}: {why}.")
            } else {
                format!("{name} can't be used: {why}.")
            }
        }
    })
}

/// What the skill for a browser needs on a Mac, where a session's sandbox can't change.
const NEW_SESSION_ON_A_MAC: &str =
    "On macOS the browser itself starts only in a session that begins with this skill on.";

/// What a yes to a skill that the user was just shown means.
pub(super) const APPROVE_WORDS: &str = "The model will follow the text you were just shown, and \
    it can run the skill's files as commands in Halter's sandbox. Approve it only if you trust \
    all of it. Your yes covers these files as they were shown. When one of them changes, Halter \
    asks you again.";

/// What the switch does in the open session, which has the skill on `here` or not.
fn effect(name: &str, turns_on: bool, here: bool, in_force: &InForce) -> String {
    match (turns_on, here) {
        (true, _) if in_force.may_get_skills => format!(
            "Turning {name} on takes effect now. /{name} works at once, and your next prompt tells \
             the model about it in one line."
        ),
        (true, _) => new_sessions_only(in_force),
        (false, true) => format!(
            "Turning {name} off takes effect now. Commands can't read its files any more, /{name} \
             is gone, and your next prompt tells the model in one line."
        ),
        (false, false) => {
            format!("This session goes on without {name}, and new sessions start without it.")
        }
    }
}

/// Why a skill that is turned on now is there in new sessions only.
pub(crate) fn new_sessions_only(in_force: &InForce) -> String {
    match in_force.sandbox {
        SandboxSetting::Os => {
            "This session started without any skill you had approved, so it can't get one now. New \
             sessions get it, such as the one /new starts."
        }
        SandboxSetting::Outside => {
            "This session runs without Halter's sandbox, so it gets no skill. Sessions with the \
             sandbox get it."
        }
    }
    .to_owned()
}

/// What the page says once the policy file has the skill `name` on or off, and the open session goes
/// by `in_force`. That was
/// switched with it where it could be.
pub(super) fn saved_skill(name: &str, on: bool, in_force: &InForce) -> String {
    let is_switched = in_force
        .skills
        .iter()
        .any(|here| here.skill.name == name && here.is_on == on);
    let name = shown_name(name);
    saved_switch(&name, on, is_switched, || {
        format!("{name} is on. {}", new_sessions_only(in_force))
    })
}

/// What the page says once the skill `name` is switched in the open session alone.
pub(crate) fn skill_switched_here(name: &str, on: bool) -> String {
    super::switched_here(&shown_name(name), on)
}

/// What the page says when the skill `name` could not be switched `on` or off in the open session
/// for the reason `why`.
pub(crate) fn skill_not_switched(name: &str, on: bool, why: &str) -> String {
    format!(
        "{} stays {} in this session: {}.",
        shown_name(name),
        on_or_off(!on),
        with_unseen_written_out(why)
    )
}

/// What the page says when the skill `name` can't be shown for the reason `why`.
pub(crate) fn skill_not_shown(name: &str, why: &str) -> String {
    format!(
        "{} can't be shown: {}.",
        shown_name(name),
        with_unseen_written_out(why)
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use halter_core::extensions::{OfferedSkill, SkillPlace};
    use halter_core::pins::Pin;
    use halter_core::session_skills::SessionSkill;
    use halter_core::skills::FoundSkill;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{LOOK, file, in_force, press, press_all, text};
    use super::super::{Asked, PolicyFile, Reviewed, SettingsPage};
    use super::*;
    use crate::skills_review::ReadSkill;

    const RETURN: KeyCode = KeyCode::Enter;

    /// A made-up skill that the user has approved, on or off in the policy file.
    pub(crate) fn skill(name: &str, from: SkillPlace, is_on: bool) -> ListedSkill {
        let around = match from {
            SkillPlace::Workspace => "/home/dev/code/dates",
            SkillPlace::Home => "/home/dev",
            SkillPlace::Halter => return built_in(name, is_on),
        };
        ListedSkill {
            found: FoundSkill {
                name: name.to_owned(),
                folder: Path::new(around).join(".agents/skills").join(name),
                from,
            },
            description: Some(format!("Does {name}.")),
            is_on,
            is_off_above: false,
            problem: None,
        }
    }

    fn built_in(name: &str, is_on: bool) -> ListedSkill {
        ListedSkill {
            found: FoundSkill {
                name: name.to_owned(),
                folder: format!("halter:{name}").into(),
                from: SkillPlace::Halter,
            },
            ..skill(name, SkillPlace::Home, is_on)
        }
    }

    /// What a session goes by that was given `skills`, each the way the policy file has it.
    pub(crate) fn session_with(skills: &[&ListedSkill]) -> InForce {
        let given = skills.iter().map(|skill| SessionSkill {
            skill: OfferedSkill {
                name: skill.found.name.clone(),
                description: "Any.".to_owned(),
                from: skill.found.from,
                pin_sha256: "77aa".to_owned(),
            },
            is_on: skill.is_on,
        });
        InForce {
            skills: given.collect(),
            ..in_force()
        }
    }

    fn pdf(is_on: bool) -> ListedSkill {
        skill("pdf", SkillPlace::Workspace, is_on)
    }

    fn with(problem: SkillProblem, is_on: bool) -> ListedSkill {
        ListedSkill {
            description: None,
            problem: Some(problem),
            ..pdf(is_on)
        }
    }

    /// The page on its list of skills, with the first one chosen.
    fn page(skills: Vec<ListedSkill>, in_force: InForce) -> SettingsPage {
        let mut page = SettingsPage::new(PolicyFile { skills, ..file("") }, in_force);
        press_all(&mut page, &[KeyCode::Down, RETURN]);
        page
    }

    fn in_one_line(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// What Return came to.
    #[derive(Debug, PartialEq)]
    enum Switched {
        InTheFile(bool),
        HereAlone(bool),
        IsReviewed,
        Nothing,
    }
    use Switched::{HereAlone, InTheFile, IsReviewed, Nothing};

    /// Checks the row of `skill` in this session, and what Return on it comes to.
    fn assert_row(
        (skill, session, status, says, switched): (ListedSkill, InForce, &str, &str, Switched),
    ) {
        let mut page = page(vec![skill], session);
        let shown = in_one_line(&text(&page));
        let row = format!("pdf {status} .agents/skills in this project");
        assert!(shown.contains(&row), "{shown}");
        assert!(shown.contains(says), "{shown}");
        let switched_now = match press(&mut page, RETURN) {
            Asked::Change(_, PolicyChange::Skill { on, .. }) => InTheFile(on),
            Asked::SwitchSkill(_, on) => HereAlone(on),
            Asked::Review(ToReview::Skill(found)) if found == pdf(true).found => IsReviewed,
            Asked::Nothing => Nothing,
            other => panic!("{other:?}"),
        };
        assert_eq!(switched_now, switched, "{shown}");
    }

    #[test]
    fn return_switches_a_skill_where_it_is_not_that_way_yet() {
        let here = |is_on| session_with(&[&pdf(is_on)]);
        let placeless = |sandbox| InForce {
            may_get_skills: false,
            sandbox,
            ..in_force()
        };
        let off_above = || ListedSkill {
            is_off_above: true,
            ..pdf(false)
        };
        let goes = "Commands can't read its files any more, /pdf is gone, and your next prompt";
        let comes = "/pdf works at once, and your next prompt tells the model";
        for row in [
            (pdf(true), here(true), "On", goes, InTheFile(false)),
            (pdf(false), here(false), "Off", comes, InTheFile(true)),
            (pdf(false), in_force(), "Off", comes, InTheFile(true)),
            (
                pdf(true),
                here(false),
                "Off here. On in new sessions.",
                comes,
                HereAlone(true),
            ),
            (
                pdf(false),
                here(true),
                "On. Off in new sessions.",
                goes,
                HereAlone(false),
            ),
            (
                pdf(true),
                placeless(SandboxSetting::Os),
                "Off here. On in new sessions.",
                "This session goes on without pdf",
                InTheFile(false),
            ),
            (
                pdf(false),
                placeless(SandboxSetting::Os),
                "Off",
                "such as the one /new starts",
                InTheFile(true),
            ),
            (
                pdf(false),
                placeless(SandboxSetting::Outside),
                "Off",
                "so it gets no skill",
                InTheFile(true),
            ),
            (
                off_above(),
                here(false),
                "Off",
                "has pdf off. To turn it on here, take it out of that table.",
                Nothing,
            ),
            (
                off_above(),
                here(true),
                "On. Off in new sessions.",
                goes,
                HereAlone(false),
            ),
        ] {
            assert_row(row);
        }
    }

    #[test]
    fn a_skill_that_new_sessions_can_not_use_is_only_turned_off_where_it_is_on() {
        let here = || session_with(&[&pdf(true)]);
        let changed = || SkillProblem::Changed("the file fill\u{202e}.py was added".to_owned());
        let gone = || SkillProblem::CanNotBeUsed("its folder is gone".to_owned());
        let review = "You have not approved pdf, so no session uses it. A review shows you all of";
        let off_above = |skill| ListedSkill {
            is_off_above: true,
            ..skill
        };
        for row in [
            (
                with(SkillProblem::NotApproved, true),
                in_force(),
                "Needs review",
                review,
                IsReviewed,
            ),
            (
                with(SkillProblem::NotApproved, false),
                in_force(),
                "Off",
                review,
                IsReviewed,
            ),
            // It comes with the next session.
            (
                with(SkillProblem::NotApproved, true),
                InForce {
                    may_get_skills: false,
                    ..in_force()
                },
                "Needs review",
                review,
                IsReviewed,
            ),
            (
                off_above(with(SkillProblem::NotApproved, false)),
                in_force(),
                "Off",
                "has pdf off. To turn it on here, take it out of that table.",
                Nothing,
            ),
            (
                with(changed(), true),
                in_force(),
                "Needs review",
                "was added. A review shows you all of it as it is now.",
                IsReviewed,
            ),
            (
                with(changed(), true),
                here(),
                "On here. Needs review.",
                "pdf changed since you approved it: the file fill\\u{202e}.py was added. This session \
                 keeps the version you approved. Turn it off to review the new one.",
                InTheFile(false),
            ),
            (
                with(gone(), true),
                here(),
                "On. New sessions can't use it.",
                "New sessions can't use pdf: its folder is gone.",
                InTheFile(false),
            ),
            (
                with(gone(), false),
                here(),
                "On. Off in new sessions.",
                "New sessions can't use pdf: its folder is gone.",
                HereAlone(false),
            ),
            (
                with(gone(), true),
                in_force(),
                "Can't be used",
                "pdf can't be used: its folder is gone.",
                Nothing,
            ),
        ] {
            assert_row(row);
        }
    }

    #[test]
    fn a_skill_says_first_what_it_is_for_in_a_few_rows() {
        let long = ListedSkill {
            description: Some(format!("Fills in\u{202e} forms{}", " and more".repeat(90))),
            ..pdf(true)
        };
        let shown = in_one_line(&text(&page(vec![long], in_force())));
        let start = shown.find("Fills in\\u{202e} forms and more").unwrap();
        let (words, effect) = shown[start..].split_once('…').unwrap();
        assert!(words.chars().count() < LONGEST_DESCRIPTION, "{shown}");
        assert!(
            effect.contains("Turning pdf on takes effect now."),
            "{shown}"
        );
    }

    #[test]
    fn the_users_own_skill_is_not_the_projects_of_that_name() {
        let own = skill("pdf", SkillPlace::Home, true);
        let shown = in_one_line(&text(&page(vec![own], session_with(&[&pdf(true)]))));
        let row = "pdf Off here. On in new sessions. ~/.agents/skills";
        assert!(shown.contains(row), "{shown}");
    }

    #[test]
    fn the_first_page_counts_the_skills_that_are_on_and_those_that_need_a_review() {
        let waiting = |is_on| with(SkillProblem::NotApproved, is_on);
        let none = in_force;
        let on = || session_with(&[&pdf(true)]);
        let own = || skill("notes", SkillPlace::Home, true);
        for (skills, session, value) in [
            (vec![], none(), "None"),
            (vec![pdf(true)], none(), "None on"),
            (vec![pdf(true), own()], on(), "1 on"),
            (vec![waiting(true)], none(), "1 needs review"),
            (vec![waiting(false)], none(), "None on"),
            (vec![waiting(true)], on(), "1 on"),
        ] {
            assert_eq!(settings_row(&skills, &session).value, value);
        }
    }

    #[test]
    fn skills_that_have_left_their_folders_and_the_session_close_their_sheet() {
        let mut page = page(vec![pdf(true)], in_force());
        assert!(!text(&page).contains("Appearance"));
        page.file_is(file(""), in_force(), None, LOOK);
        assert!(text(&page).contains("Appearance"));
        assert_eq!(press(&mut page, KeyCode::Char('d')), Asked::Nothing);
    }

    #[test]
    fn a_folder_with_any_name_at_all_takes_one_short_row() {
        let odd = skill(
            "a\nb\u{202e}-and-a-name-that-goes-on-and-on",
            SkillPlace::Home,
            true,
        );
        let shown = text(&page(vec![odd], in_force()));
        assert!(
            shown.contains("a\\nb\\u{202e}-and-a-name-that-…"),
            "{shown}"
        );
    }

    #[test]
    fn only_a_yes_to_the_question_after_a_review_approves_what_was_shown() {
        let new = with(SkillProblem::NotApproved, true);
        let read = Reviewed::Skill(Box::new(ReadSkill {
            found: new.found.clone(),
            pin: Pin::default(),
        }));
        let mut page = page(vec![new], in_force());
        page.ask_about(read.clone());
        let shown = in_one_line(&text(&page));
        assert!(
            shown.starts_with("Approve pdf? The model will follow"),
            "{shown}"
        );
        assert_eq!(page.escape(), "leave it out");

        let mut left = page.clone();
        assert_eq!(press(&mut left, RETURN), Asked::Nothing);
        assert_eq!(press(&mut left, KeyCode::Esc), Asked::Nothing);
        assert!(text(&left).contains("Needs review"));
        let approved = press(&mut page, KeyCode::Char('y'));
        assert_eq!(approved, Asked::Approve(read));
        assert!(text(&page).contains("Needs review"));
    }

    #[test]
    fn what_a_switch_came_to_is_said_for_this_session_and_new_ones() {
        let placeless = || InForce {
            may_get_skills: false,
            ..in_force()
        };
        for (on, session, said) in [
            (
                true,
                session_with(&[&pdf(true)]),
                "pdf is on in this session and in new",
            ),
            (true, placeless(), "pdf is on. This session started without"),
            (
                false,
                session_with(&[&pdf(false)]),
                "pdf is off in this session and in new",
            ),
            (false, placeless(), "New sessions start without pdf."),
            (
                false,
                session_with(&[&skill("charts", SkillPlace::Home, false)]),
                "New sessions start without pdf.",
            ),
        ] {
            let saved = saved_skill("pdf", on, &session);
            let expected = format!("Saved to policy.toml. {said}");
            assert!(saved.starts_with(&expected), "{saved}");
        }
        assert_eq!(
            skill_switched_here("pdf", false),
            "pdf is off in this session now."
        );
        assert_eq!(
            skill_not_switched("pdf", true, "it has no SKILL.md"),
            "pdf stays off in this session: it has no SKILL.md."
        );
        assert_eq!(
            skill_not_shown("pdf", "it has no SKILL.md"),
            "pdf can't be shown: it has no SKILL.md."
        );
    }

    #[test]
    fn the_skill_that_comes_with_halter_waits_to_be_added_and_is_no_review_to_do() {
        let added = skill("browser-check", SkillPlace::Halter, true);
        let not_added = || ListedSkill {
            description: None,
            problem: Some(SkillProblem::NotApproved),
            ..added.clone()
        };
        let row = |skills: &[ListedSkill]| settings_row(skills, &in_force());
        assert_eq!(row(&[not_added()]).value, "None");
        assert!(row(&[not_added()]).about.concat().contains("To add one"));
        assert_eq!(row(&[not_added(), pdf(false)]).value, "None on");
        assert!(!row(&[pdf(false)]).about.concat().contains("To add one"));

        let mut page = page(vec![not_added()], in_force());

        let shown = in_one_line(&text(&page));
        let on_the_page = "browser-check Not added Comes with Halter";
        assert!(shown.contains(on_the_page), "{shown}");
        let why = "comes with Halter, and no session uses it before you add it.";
        assert!(shown.contains(why), "{shown}");
        let Asked::Review(ToReview::Skill(found)) = press(&mut page, RETURN) else {
            panic!("{shown}");
        };
        assert_eq!(found, added.found);
    }

    #[test]
    fn a_browser_on_a_mac_is_said_to_need_a_new_session_only_where_the_skill_is_turned_on() {
        let words = "On macOS the browser itself starts only in a session that begins with";
        let says_so = |skill: ListedSkill, here: bool| {
            let session = session_with(&[&ListedSkill {
                is_on: here,
                ..skill.clone()
            }]);
            in_one_line(&text(&page(vec![skill], session))).contains(words)
        };
        let of_halter = |is_on| skill("browser-check", SkillPlace::Halter, is_on);

        assert!(says_so(of_halter(false), false));
        assert!(!says_so(of_halter(true), true));
        assert!(!says_so(
            skill("browser-check", SkillPlace::Home, false),
            false
        ));
    }
}
