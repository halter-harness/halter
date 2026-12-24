//! The settings page's switch for the notes that the model proposes.

use halter_core::notes::PROPOSE_NOTE;
use halter_core::policy::PolicyChange;

use super::InForce;
use super::tool_switch::ToolSwitch;
use crate::additions::Addition;

/// The switch, for a policy file that has it as `in_file` says.
pub(super) fn note_proposals(in_file: bool, in_force: &InForce) -> ToolSwitch {
    ToolSwitch {
        tool: PROPOSE_NOTE,
        addition: Addition::ProposedNotes,
        row: "Notes",
        brings: "proposed notes",
        lets: "propose notes",
        about: "Lets the model propose notes about the project. You keep or discard each one in \
                /notes, and no session is sent it before you keep it."
            .to_owned(),
        needs_sandbox: true,
        cannot_be_on: None,
        in_file,
        why_not_here: why_not_here(in_force),
        change: PolicyChange::NoteProposals,
    }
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

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use halter_core::sandbox_setting::SandboxSetting;

    use super::super::{Asked, SettingsPage, words_for_a_tool};
    use super::*;

    const OFF: &str = "[notes]\npropose = false\n";
    const OUTSIDE: &str = "sandbox = \"outside\"\n";

    /// A session that started with the tool, which is on or off in it now.
    fn started_with_it(on: bool) -> InForce {
        InForce {
            tools: words_for_a_tool(PROPOSE_NOTE, on),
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
        press_all(&mut page, &[KeyCode::Down; 5]);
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
                Asked::SwitchHere(PolicyChange::NoteProposals(on)) => HereAlone(on),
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
        let saved = note_proposals(true, &after_outside_text()).saved(true, &after_outside_text());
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
            let saved = note_proposals(on, &session).saved(on, &session);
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
            assert_eq!(
                note_proposals(true, &session).switched_here(on, &session),
                said
            );
        }
    }
}
