//! The settings page's switch for the advisor, a stronger model that the session's model can ask.

use halter_core::advisor::ASK_ADVISOR;
use halter_core::policy::{Policy, PolicyChange};

use super::InForce;
use super::tool_switch::ToolSwitch;
use crate::additions::Addition;

/// The switch, for the advisor that `policy` names.
pub(super) fn advisor(policy: &Policy, in_force: &InForce) -> ToolSwitch {
    let named = policy.advisor.as_ref();
    let who = named.map_or_else(String::new, |advisor| {
        format!(" Its profile is {}.", advisor.profile.display())
    });
    let only_local = policy.only_local.is_on() || in_force.only_local.is_on();
    let why_not_here = "This session runs without Halter's sandbox, so it can be given no more \
                        tools. New sessions get it.";
    ToolSwitch {
        tool: ASK_ADVISOR,
        addition: Addition::Advisor,
        row: "Advisor",
        brings: "questions to the advisor",
        lets: "ask the advisor",
        about: format!(
            "Lets the model ask a stronger one for advice, three times a prompt at most. The \
             advisor's provider gets your messages, what ran and a diff of what changed.{who}"
        ),
        needs_sandbox: false,
        in_file: named.is_some_and(|advisor| advisor.enabled),
        cannot_be_on: if named.is_none() {
            Some(
                "the policy file names none. Add [advisor] with profile = \"~/.halter/advisor.toml\" to it",
            )
        } else if only_local && in_force.can_ask_the_advisor() {
            Some("Local only is on, and only a new session looks at where the advisor runs")
        } else {
            None
        },
        why_not_here: (!in_force.can_be_given_tools()).then_some(why_not_here),
        change: PolicyChange::Advisor,
    }
}

#[cfg(test)]
mod tests {
    use halter_core::policy::OnlyLocal;
    use halter_core::sandbox_setting::SandboxSetting;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use super::super::{Asked, SettingsPage, words_for_a_tool};
    use super::*;

    const ON: &str = "[advisor]\nprofile = \"/srv/advisor.toml\"\n";

    const OFF: &str = "[advisor]\nprofile = \"/srv/advisor.toml\"\nenabled = false\n";

    /// What the page shows of the row for a policy file with `written`, and what Return asks for.
    fn row(written: &str, session: InForce) -> (String, Asked) {
        let mut page = SettingsPage::new(file(written), session);
        press_all(&mut page, &[KeyCode::Down; 12]);
        let shown = text(&page);
        let shown: Vec<&str> = shown.split_whitespace().collect();
        (shown.join(" "), press(&mut page, KeyCode::Enter))
    }

    fn started_with_it() -> InForce {
        InForce {
            tools: words_for_a_tool(ASK_ADVISOR, true),
            ..in_force()
        }
    }

    #[test]
    fn the_row_names_the_advisor_and_switches_it() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        for (written, session, value, says, on) in [
            (OFF, in_force(), "Off", "from the next prompt on", true),
            (OFF, outside, "Off", "can be given no more tools", true),
            (ON, started_with_it(), "On", "refuses every call", false),
        ] {
            let (shown, asked) = row(written, session);
            assert!(shown.contains(&format!("Advisor {value} Lets")), "{shown}");
            assert!(
                shown.contains("Its profile is /srv/advisor.toml."),
                "{shown}"
            );
            assert!(shown.contains(says), "{shown}");
            assert!(
                matches!(&asked, Asked::Change(_, change) if *change == PolicyChange::Advisor(on)),
                "{asked:?}"
            );
        }
    }

    #[test]
    fn new_sessions_without_a_sandbox_can_have_an_advisor() {
        let written = format!("sandbox = \"outside\"\n{ON}");
        let (shown, _) = row(&written, started_with_it());
        assert!(!shown.contains("New sessions can't use it"), "{shown}");
    }

    #[test]
    fn an_advisor_that_nobody_named_or_that_may_run_elsewhere_cannot_be_turned_on_here() {
        let (shown, asked) = row("", in_force());
        assert!(shown.contains("It can't be turned on: the policy file names none."));
        assert_eq!(asked, Asked::Nothing);

        let session = InForce {
            only_local: OnlyLocal {
                by_user: true,
                ..OnlyLocal::default()
            },
            tools: words_for_a_tool(ASK_ADVISOR, false),
            ..in_force()
        };
        let (shown, asked) = row(ON, session);
        assert!(shown.contains("only a new session looks at where the advisor runs"));
        assert_eq!(asked, Asked::Nothing);
        let (_, asked) = row(&format!("[rules]\nlocal_only = true\n{OFF}"), in_force());
        assert!(
            matches!(&asked, Asked::Change(_, PolicyChange::Advisor(true))),
            "{asked:?}"
        );

        let only_local = InForce {
            only_local: OnlyLocal {
                by_user: true,
                ..OnlyLocal::default()
            },
            ..started_with_it()
        };
        let (_, asked) = row(ON, only_local);
        assert!(
            matches!(&asked, Asked::Change(_, PolicyChange::Advisor(false))),
            "{asked:?}"
        );
    }

    #[test]
    fn the_page_says_where_the_model_can_ask_it_now() {
        let there = started_with_it();
        let switch = advisor(&Policy::default(), &there);
        let saved = switch.saved(true, &there);
        assert!(saved.contains("can ask the advisor in this session and in new ones"));
        assert_eq!(
            switch.switched_here(false, &there),
            "Questions to the advisor are off in this session now."
        );
    }
}
