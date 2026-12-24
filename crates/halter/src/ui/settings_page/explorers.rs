//! The settings page's switch for the explorers, which answer the model's questions about the code.

use halter_core::explorer::EXPLORE;
use halter_core::policy::PolicyChange;

use super::InForce;
use super::tool_switch::ToolSwitch;
use crate::additions::Addition;

/// The switch, for a policy file that has it as `in_file` says.
pub(super) fn explorers(in_file: bool, in_force: &InForce) -> ToolSwitch {
    let why_not_here = "This session runs without Halter's sandbox, which is what keeps an \
                        explorer from changing files. Sessions with the sandbox get it.";
    ToolSwitch {
        tool: EXPLORE,
        addition: Addition::Explorers,
        row: "Explorers",
        brings: "explorers",
        lets: "ask explorers",
        about: "Lets the model hand a question about the code to an explorer, which reads the \
                files and answers. Up to four run at once, and what their model calls cost counts \
                in the session's cost. /helpers lists them."
            .to_owned(),
        needs_sandbox: true,
        cannot_be_on: None,
        in_file,
        why_not_here: (!in_force.can_be_given_tools()).then_some(why_not_here),
        change: PolicyChange::Explorers,
    }
}

#[cfg(test)]
mod tests {
    use halter_core::sandbox_setting::SandboxSetting;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use super::super::{Asked, SettingsPage, words_for_a_tool};
    use super::*;

    const ON: &str = "[explore]\n";

    fn started_with_them() -> InForce {
        InForce {
            tools: words_for_a_tool(EXPLORE, true),
            ..in_force()
        }
    }

    #[test]
    fn the_row_switches_explorers_in_the_file_and_in_the_open_session() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        let change = |on| Asked::Change(Box::default(), PolicyChange::Explorers(on));
        let here = |on| Asked::SwitchHere(PolicyChange::Explorers(on));
        for (written, session, value, says, asked) in [
            (
                "",
                in_force(),
                "Off",
                "from the next prompt on",
                change(true),
            ),
            (
                "",
                outside,
                "Off",
                "This session runs without Halter's sandbox",
                change(true),
            ),
            (
                ON,
                started_with_them(),
                "On",
                "refuses every call",
                change(false),
            ),
            (
                "",
                started_with_them(),
                "On. Off in new sessions.",
                "refuses every call",
                here(false),
            ),
        ] {
            let mut page = SettingsPage::new(file(written), session);
            press_all(&mut page, &[KeyCode::Down; 11]);

            let shown = text(&page);
            let shown: Vec<&str> = shown.split_whitespace().collect();
            let shown = shown.join(" ");
            let row = format!("❯ Explorers {value} ");
            assert!(shown.contains(&row), "{shown}");
            assert!(shown.contains(says), "{shown}");
            let now = press(&mut page, KeyCode::Enter);
            match (&now, &asked) {
                (Asked::Change(_, now), Asked::Change(_, wanted)) => assert_eq!(now, wanted),
                _ => assert_eq!(now, asked),
            }
        }
    }

    #[test]
    fn the_page_says_where_the_model_can_ask_them_now() {
        let there = started_with_them();
        let saved = explorers(true, &there).saved(true, &there);
        assert!(saved.contains("can ask explorers in this session and in new ones"));
        let said = explorers(true, &there).switched_here(false, &there);
        assert_eq!(said, "Explorers are off in this session now.");
    }
}
