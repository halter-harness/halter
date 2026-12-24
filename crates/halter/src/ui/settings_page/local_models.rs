//! The settings page's switch that allows only models on this machine.

use halter_core::policy::{Policy, PolicyChange};

use super::servers::{here_and_in_new_sessions, on_or_off};
use super::{InForce, OnReturn, Question, Row, Sheet};

/// The switch. Return acts on the user's own file, and on the open session with it. Letting hosted
/// models in again asks first.
pub(super) fn settings_row(policy: &Policy, in_force: &InForce) -> Row {
    let turns_on = !policy.only_local.by_user;
    let mut about = vec![
        "Allows only models that run on this machine, for the reviewer and the advisor \
         too, and turns web search off. Commands and MCP servers still reach the hosts you approved."
            .to_owned(),
    ];
    about.push(if policy.only_local.by_project {
        "This project's own policy file has it on, so it stays on here whatever you choose.".into()
    } else if turns_on {
        "If this session's model runs elsewhere, Halter takes no prompt until you pick a local \
         one with /model."
            .into()
    } else if in_force.only_local.is_on() {
        "Turning it off lets you pick hosted models again. Web search stays off in this session \
         until you turn it on."
            .to_owned()
    } else {
        "This session began before it was on. /new starts one that goes by it.".to_owned()
    });
    Row {
        name: "Local only".to_owned(),
        value: here_and_in_new_sessions(
            in_force.only_local.is_on(),
            policy.only_local.is_on(),
            true,
        )
        .to_owned(),
        more: Vec::new(),
        about,
        does: format!("turn it {}", on_or_off(turns_on)),
        then: if turns_on {
            OnReturn::Change(PolicyChange::OnlyLocal(true))
        } else {
            OnReturn::Open(Sheet::Question(Question::HostedModels))
        },
        removes: None,
    }
}

/// What a yes to hosted models makes possible.
pub(super) fn what_hosted_models_mean(policy: &Policy) -> String {
    let here = if policy.only_local.by_project {
        " This project's own policy file still allows only local ones."
    } else {
        ""
    };
    format!(
        "You can then pick a provider's model, which is sent the whole conversation, with the \
         files and the command output in it.{here}"
    )
}

/// What the page says once the user's file has it on or off, and the open session goes by
/// `in_force`.
pub(super) fn saved_only_local(on: bool, in_force: &InForce) -> String {
    let now = match (on, in_force.only_local.by_project) {
        (true, _) => {
            "Only local models are allowed, in this session and in new ones, and web search is \
             off. Other sessions that are open go on as they are."
        }
        (false, true) => {
            "Hosted models are allowed in your other projects. This project allows only local ones."
        }
        (false, false) => "Hosted models are allowed again.",
    };
    format!("Saved to policy.toml. {now}")
}

#[cfg(test)]
mod tests {
    use halter_core::policy::OnlyLocal;
    use ratatui::crossterm::event::KeyCode;

    use super::super::tests::{file, in_force, press, press_all, text};
    use super::super::{Asked, SettingsPage};
    use super::*;

    const ON: &str = "[rules]\nlocal_only = true\n";

    fn session(by_user: bool, by_project: bool) -> InForce {
        InForce {
            only_local: OnlyLocal {
                by_user,
                by_project,
            },
            ..in_force()
        }
    }

    /// The page on its last row, and its words, wherever its rows break.
    fn page(written: &str, session: InForce) -> (SettingsPage, String) {
        let mut page = SettingsPage::new(file(written), session);
        press_all(&mut page, &[KeyCode::Down; 10]);
        let words = one_row(&page);
        (page, words)
    }

    fn one_row(page: &SettingsPage) -> String {
        let shown = text(page);
        shown.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn it_is_turned_on_at_once_and_off_only_after_a_yes() {
        let (mut off, words) = page("", session(false, false));
        assert!(words.contains("Local only Off"), "{words}");
        assert!(
            words.contains("still reach the hosts you approved"),
            "{words}"
        );
        assert!(words.contains("takes no prompt until"), "{words}");
        let asked = press(&mut off, KeyCode::Enter);
        assert!(
            matches!(asked, Asked::Change(_, PolicyChange::OnlyLocal(true))),
            "{asked:?}"
        );

        let (mut on, words) = page(ON, session(true, false));
        assert!(words.contains("Local only On "), "{words}");
        assert_eq!(press(&mut on, KeyCode::Enter), Asked::Nothing);
        let question = one_row(&on);
        assert!(question.contains("Allow hosted models?"), "{question}");
        assert!(
            question.contains("sent the whole conversation"),
            "{question}"
        );
        assert!(!question.contains("own policy file"), "{question}");
        let asked = press(&mut on, KeyCode::Char('y'));
        assert!(
            matches!(asked, Asked::Change(_, PolicyChange::OnlyLocal(false))),
            "{asked:?}"
        );
    }

    #[test]
    fn it_says_where_it_holds_whatever_the_user_chooses() {
        let mut set_by_both = file(ON);
        let policy = set_by_both.policy.as_mut().unwrap();
        policy.only_local.by_project = true;
        let mut page_of_both = SettingsPage::new(set_by_both, session(true, true));
        press_all(&mut page_of_both, &[KeyCode::Down; 10]);
        let words = one_row(&page_of_both);
        assert!(words.contains("so it stays on here"), "{words}");
        assert_eq!(press(&mut page_of_both, KeyCode::Enter), Asked::Nothing);
        let question = one_row(&page_of_both);
        assert!(
            question.contains("still allows only local ones"),
            "{question}"
        );

        let (_, before) = page(ON, session(false, false));
        assert!(before.contains("Off here. On in new sessions."), "{before}");
        assert!(before.contains("began before it was on"), "{before}");
        let (_, on) = page(ON, session(true, false));
        assert!(on.contains("Web search stays off in this session"), "{on}");
    }

    #[test]
    fn what_was_saved_is_said_for_this_session_and_new_ones() {
        for (on, by_project, says) in [
            (true, false, "in this session and in new ones"),
            (true, true, "in this session and in new ones"),
            (false, false, "Hosted models are allowed again."),
            (false, true, "This project allows only local ones."),
        ] {
            let said = saved_only_local(on, &session(on, by_project));
            assert!(said.starts_with("Saved to policy.toml. "), "{said}");
            assert!(said.contains(says), "{said}");
        }
    }
}
