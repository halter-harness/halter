//! The settings page's switch for the notes that the model proposes.

use std::collections::BTreeMap;

use halter_core::notes::PROPOSE_NOTE;
use halter_core::policy::{Policy, PolicyChange};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool_word::ToolWord;

use super::joining::{ON_FROM_THE_NEXT_PROMPT, from_the_next_prompt};
use super::servers::{here_and_in_new_sessions, on_or_off};
use super::{InForce, OnReturn, Row};
use crate::additions::Addition;
use crate::listed_servers::NEW_SESSIONS_ARE_OUTSIDE;

/// The word that lets the model of an open session propose notes or keeps it from it, by the name
/// of its tool.
pub(crate) fn words_for_proposals(on: bool) -> BTreeMap<String, ToolWord> {
    let word = if on { ToolWord::Read } else { ToolWord::Off };
    [(PROPOSE_NOTE.to_owned(), word)].into()
}

/// The switch. Return acts on the open session where that has the tool, and on new ones alone
/// where it doesn't. Where new ones could not use it, it is turned on in this session alone.
pub(super) fn settings_row(policy: &Policy, in_force: &InForce) -> Row {
    let word = in_force.tools.get(PROPOSE_NOTE);
    let here = word.is_some_and(|word| *word != ToolWord::Off);
    let in_file = policy.extensions.notes.propose;
    let is_usable = policy.sandbox != Some(SandboxSetting::Outside);
    let is_getting_it = in_force.is_getting(&Addition::ProposedNotes);
    let turns_on = !(if word.is_some() {
        here
    } else if why_not_here(in_force).is_none() && is_usable {
        is_getting_it
    } else {
        in_file
    });
    let not_for_new_ones = turns_on && !in_file && !is_usable;
    let is_blocked = not_for_new_ones && !in_force.can_propose_notes();
    let mut about = vec![
        "Lets the model propose notes about the project. You keep or discard each one in /notes, \
         and no session is sent it before you keep it."
            .to_owned(),
    ];
    if is_blocked {
        about.push(format!(
            "It can't be turned on: {NEW_SESSIONS_ARE_OUTSIDE}."
        ));
    } else {
        if !is_usable && (in_file || turns_on) {
            about.push(format!(
                "New sessions can't use it: {NEW_SESSIONS_ARE_OUTSIDE}."
            ));
        }
        about.push(effect(turns_on, in_force));
    }
    Row {
        name: "Notes".to_owned(),
        value: if is_getting_it {
            ON_FROM_THE_NEXT_PROMPT
        } else {
            here_and_in_new_sessions(here, in_file, is_usable)
        }
        .to_owned(),
        more: Vec::new(),
        about,
        does: format!("turn proposed notes {}", on_or_off(turns_on)),
        then: if is_blocked {
            OnReturn::Nothing
        } else if in_file == turns_on || not_for_new_ones {
            OnReturn::SwitchProposals(turns_on)
        } else {
            OnReturn::Change(PolicyChange::NoteProposals(turns_on))
        },
        removes: None,
    }
}

/// What the switch does in the open session, and what it costs.
fn effect(turns_on: bool, in_force: &InForce) -> String {
    let effect = match (turns_on, in_force.can_propose_notes()) {
        (true, true) => {
            "Turning it on takes effect now and costs nothing. The tool is still in the prompt."
        }
        (true, false) => {
            let is_in_the_prompt = in_force.told_of.contains(PROPOSE_NOTE);
            return why_not_here(in_force).map_or_else(
                || from_the_next_prompt(is_in_the_prompt, in_force),
                str::to_owned,
            );
        }
        (false, true) => {
            "Turning it off takes effect now and costs nothing. Halter refuses every call to the \
             tool, which stays in the prompt so the cache still hits."
        }
        (false, false) => "This session goes on without it, and new sessions start without it.",
    };
    effect.to_owned()
}

/// Why the open session, which goes without the proposals, can't be given them, or none when it
/// can.
fn why_not_here(in_force: &InForce) -> Option<&'static str> {
    if !in_force.can_be_given_tools() {
        Some(
            "This session runs without Halter's sandbox, so its model proposes no notes. Sessions \
             with the sandbox get it.",
        )
    } else if in_force.has_outside_text {
        Some(
            "This session has read text from the web or an MCP server, so its model proposes no \
             notes. New sessions get it.",
        )
    } else {
        None
    }
}

/// What the page says once the policy file has the proposals on or off, and the open session goes
/// by `in_force`.
pub(super) fn saved_proposals(on: bool, in_force: &InForce) -> String {
    let now = match (on, in_force.can_propose_notes()) {
        (true, true) => "The model can propose notes in this session and in new ones.".to_owned(),
        (true, false) => match why_not_here(in_force) {
            Some(why) => format!("Proposed notes are on. {why}"),
            None => "The model can propose notes in new sessions, and in this one from the next \
                     prompt on."
                .to_owned(),
        },
        (false, true) => {
            "The model can't propose notes in this session or in new ones. Other sessions that \
             are open go on as they are."
                .to_owned()
        }
        (false, false) => "New sessions start without proposed notes.".to_owned(),
    };
    format!("Saved to policy.toml. {now}")
}

/// What the page says once the proposals are switched in the open session alone, since the policy
/// file has them that way already.
pub(crate) fn proposals_switched_here(on: bool, in_force: &InForce) -> String {
    match (in_force.can_propose_notes(), on) {
        (true, _) => format!("Proposed notes are {} in this session now.", on_or_off(on)),
        (false, true) => {
            "Proposed notes are on in this session from the next prompt on.".to_owned()
        }
        (false, false) => "Proposed notes stay off in this session.".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use super::super::{Asked, SettingsPage};
    use super::*;

    const OFF: &str = "[notes]\npropose = false\n";
    const OUTSIDE: &str = "sandbox = \"outside\"\n";

    /// A session that started with the tool, which is on or off in it now.
    fn started_with_it(on: bool) -> InForce {
        InForce {
            tools: words_for_proposals(on),
            ..in_force()
        }
    }

    /// A session that gets it with its next prompt.
    fn about_to() -> InForce {
        InForce {
            joining: [Addition::ProposedNotes].into(),
            ..in_force()
        }
    }

    /// A session without it that has used the web search.
    fn after_outside_text() -> InForce {
        InForce {
            has_outside_text: true,
            ..in_force()
        }
    }

    /// The page on the row of the proposals.
    fn page(written: &str, in_force: InForce) -> SettingsPage {
        let mut page = SettingsPage::new(file(written), in_force);
        press_all(&mut page, &[KeyCode::Down; 4]);
        page
    }

    fn in_one_row(shown: &str) -> String {
        shown.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// What Return changed: the policy file, or the open session alone.
    #[derive(Debug, PartialEq)]
    enum Switched {
        InTheFile(bool),
        HereAlone(bool),
        Nothing,
    }

    #[test]
    fn return_switches_the_proposals_where_they_are_not_that_way_yet() {
        use Switched::{HereAlone, InTheFile, Nothing};

        let off_and_outside = [OUTSIDE, OFF].concat();
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        let (on, off) = (|| started_with_it(true), || started_with_it(false));
        for (written, session, value, says, switched) in [
            ("", on(), "On", "refuses every call", InTheFile(false)),
            (
                "",
                off(),
                "Off here. On in new sessions.",
                "still in the prompt",
                HereAlone(true),
            ),
            (
                "",
                in_force(),
                "Off here. On in new sessions.",
                "gets it from the next prompt on",
                HereAlone(true),
            ),
            (
                "",
                about_to(),
                "On from the next prompt",
                "new sessions start without it",
                InTheFile(false),
            ),
            (
                OFF,
                about_to(),
                "On from the next prompt",
                "This session goes on without it",
                HereAlone(false),
            ),
            (
                OFF,
                on(),
                "On. Off in new sessions.",
                "refuses every call",
                HereAlone(false),
            ),
            (OFF, off(), "Off", "still in the prompt", InTheFile(true)),
            (
                OFF,
                in_force(),
                "Off",
                "gets it from the next prompt on",
                InTheFile(true),
            ),
            (
                OFF,
                outside,
                "Off",
                "This session runs without Halter's sandbox",
                InTheFile(true),
            ),
            (
                OUTSIDE,
                on(),
                "On. New sessions can't use it.",
                "New sessions can't use it: sandbox is \"outside\"",
                InTheFile(false),
            ),
            (
                &off_and_outside,
                off(),
                "Off",
                "New sessions can't use it: sandbox is \"outside\"",
                HereAlone(true),
            ),
            (
                &off_and_outside,
                in_force(),
                "Off",
                "It can't be turned on: sandbox is \"outside\"",
                Nothing,
            ),
        ] {
            let mut page = page(written, session);

            let shown = in_one_row(&text(&page));
            let row = format!("Notes {value} Checkpoints");
            assert!(shown.contains(&row), "{shown}");
            assert!(shown.contains(says), "{shown}");
            let switched_now = match press(&mut page, KeyCode::Enter) {
                Asked::Change(_, PolicyChange::NoteProposals(on)) => InTheFile(on),
                Asked::SwitchProposals(on) => HereAlone(on),
                Asked::Nothing => Nothing,
                other => panic!("{other:?}"),
            };
            assert_eq!(switched_now, switched, "{shown}");
        }
    }

    #[test]
    fn a_session_that_has_read_text_from_outside_is_promised_no_proposals() {
        for (written, value, says, turns_on) in [
            (OFF, "Off", "This session has read text from the web", true),
            (
                "",
                "Off here. On in new sessions.",
                "new sessions start without it",
                false,
            ),
        ] {
            let mut page = page(written, after_outside_text());

            let shown = in_one_row(&text(&page));
            assert!(
                shown.contains(&format!("Notes {value} Checkpoints")),
                "{shown}"
            );
            assert!(shown.contains(says), "{shown}");
            let asked = press(&mut page, KeyCode::Enter);
            assert!(
                matches!(asked, Asked::Change(_, PolicyChange::NoteProposals(on)) if on == turns_on),
                "{asked:?}"
            );
        }
        let saved = saved_proposals(true, &after_outside_text());
        assert!(saved.contains("New sessions get it."), "{saved}");
        assert!(!after_outside_text().can_get(&Addition::ProposedNotes));
        assert!(after_outside_text().can_get(&Addition::WebSearch));
    }

    #[test]
    fn what_the_model_was_told_of_before_costs_nothing_to_turn_on_again() {
        let costly = InForce {
            uncached_once: Some("50K tokens".to_owned()),
            ..in_force()
        };
        let told_of = InForce {
            told_of: [PROPOSE_NOTE.to_owned()].into(),
            ..costly.clone()
        };
        for (session, costs, says) in [
            (costly, true, "without the cache: 50K tokens."),
            (
                told_of,
                false,
                "It costs nothing, since its tools are still",
            ),
        ] {
            let shown = in_one_row(&text(&page(OFF, session)));
            assert!(shown.contains(says), "{shown}");
            assert_eq!(shown.contains("50K tokens"), costs, "{shown}");
        }
    }

    #[test]
    fn what_the_switch_came_to_is_said_for_this_session_and_new_ones() {
        for (on, session, said) in [
            (true, started_with_it(true), "in this session and in new"),
            (true, in_force(), "and in this one from the next prompt on."),
            (false, started_with_it(false), "can't propose notes in this"),
            (false, in_force(), "New sessions start without proposed"),
        ] {
            let saved = saved_proposals(on, &session);
            assert!(saved.starts_with("Saved to policy.toml. "), "{saved}");
            assert!(saved.contains(said), "{saved}");
        }
        for (session, on, said) in [
            (
                started_with_it(true),
                true,
                "Proposed notes are on in this session now.",
            ),
            (
                in_force(),
                true,
                "Proposed notes are on in this session from the next prompt on.",
            ),
            (
                in_force(),
                false,
                "Proposed notes stay off in this session.",
            ),
        ] {
            assert_eq!(proposals_switched_here(on, &session), said);
        }
    }
}
