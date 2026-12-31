//! What Shift+Tab does: it switches the open session between the modes ask and allow.

use halter_core::profile::ModelSettings;
use halter_core::reviewer::reviewer_retired;
use halter_core::when_asked::WhenAsked;

use crate::only_local::why_prompts_wait;
use crate::ui::settings_page::InForce;
use crate::ui::state::{Action, State};

/// The reviewer model that answers in the mode allow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadyReviewer {
    /// The model.
    pub(crate) model: ModelSettings,
    /// What the user should know before it answers, a sentence or two each.
    pub(crate) warnings: Vec<String>,
}

/// Who answers a call that needs a decision now, in a session that began with `in_force`.
pub(crate) fn who_answers_now(state: &State, in_force: &InForce) -> WhenAsked {
    state.who_answers_switched().unwrap_or(in_force.when_asked)
}

/// Switches the session, which goes by `in_force`, to the other of the two modes and says so on
/// the screen. Returns what tells the session, or none when no reviewer can answer. From a setting
/// that is neither of the two it goes to ask, but from the mode bypass, which stays.
///
/// Ask mode takes in the question that the reviewer has right now. In allow mode a question that the
/// user has stays with them.
pub(crate) fn switch_mode(state: &mut State, in_force: &InForce) -> Option<Action> {
    match in_force.when_asked {
        WhenAsked::Ask | WhenAsked::Wait => {}
        // It was chosen on the command line for as long as Halter runs, and could not be chosen again.
        WhenAsked::Bypass => {
            state.note = Some(
                "Bypass mode stays on until you close Halter. Start it without --mode bypass to be \
                 asked."
                    .to_owned(),
            );
            return None;
        }
        WhenAsked::Review | WhenAsked::Refuse | WhenAsked::Allow => {
            state.note = Some("Ask mode. You answer every question.".to_owned());
            return Some(state.switch_who_answers(WhenAsked::Ask));
        }
    }
    let ready = in_force.reviewer_to_ask.clone().and_then(|ready| {
        let why = why_prompts_wait(in_force.only_local, &ready.model);
        why.map_or(Ok(ready), Err)
    });
    let ready = match ready {
        Ok(ready) => ready,
        Err(why) => {
            state.say(format!("Allow mode can't start: {why}."));
            return None;
        }
    };
    let said = if reviewer_retired(state.lines()) {
        "Allow mode. The reviewer said no too often in this session, so you still answer."
    } else {
        "Allow mode. The reviewer model answers, and you answer what it doesn't."
    };
    state.note = Some(said.to_owned());
    // Those of a reviewer that answered from the start were said then.
    if state.who_answers_switched().is_none() {
        for warning in ready.warnings {
            state.say(warning);
        }
    }
    Some(state.switch_who_answers(WhenAsked::Review))
}

#[cfg(test)]
mod tests {
    use halter_core::policy::OnlyLocal;

    use super::*;
    use crate::ui::settings_page::tests::in_force;

    fn asking(when_asked: WhenAsked) -> InForce {
        InForce {
            when_asked,
            reviewer_to_ask: Ok(ReadyReviewer {
                model: ModelSettings {
                    base_url: Some("https://models.example/v1".to_owned()),
                    ..crate::model_choices::new_profile().model
                },
                warnings: vec!["It is sent your scripts.".to_owned()],
            }),
            ..in_force()
        }
    }

    /// Presses the key in a session that began with `in_force`, and returns whom the session is told
    /// of.
    fn switched_to(state: &mut State, in_force: &InForce) -> Option<WhenAsked> {
        let now = InForce {
            when_asked: who_answers_now(state, in_force),
            ..in_force.clone()
        };
        match switch_mode(state, &now)? {
            Action::Change(change) => change.when_asked,
            other => panic!("the session is asked for {other:?}"),
        }
    }

    fn said_on_the_start_screen(state: &State) -> Vec<&str> {
        state.start_says.iter().map(String::as_str).collect()
    }

    #[test]
    fn the_key_goes_from_ask_to_allow_and_back() {
        let mut state = State::new();
        let began = asking(WhenAsked::Ask);
        assert_eq!(switched_to(&mut state, &began), Some(WhenAsked::Review));
        let said = state.note.take().unwrap();
        assert!(
            said.starts_with("Allow mode. The reviewer model answers"),
            "{said}"
        );
        assert_eq!(switched_to(&mut state, &began), Some(WhenAsked::Ask));
        assert_eq!(
            state.note.take().unwrap(),
            "Ask mode. You answer every question."
        );
        assert_eq!(switched_to(&mut state, &began), Some(WhenAsked::Review));
        assert_eq!(
            said_on_the_start_screen(&state),
            ["It is sent your scripts."],
            "said once"
        );
    }

    #[test]
    fn a_reviewer_that_is_ready_answers_only_where_it_is_set_to() {
        let reviewing = asking(WhenAsked::Review);
        let model = &reviewing.reviewer_to_ask.as_ref().unwrap().model;
        assert_eq!(reviewing.answering_reviewer(), Some(model));
        assert_eq!(asking(WhenAsked::Ask).answering_reviewer(), None);
    }

    #[test]
    fn from_a_setting_that_is_neither_mode_the_key_goes_to_ask() {
        for when_asked in [WhenAsked::Review, WhenAsked::Refuse, WhenAsked::Allow] {
            let mut state = State::new();
            assert_eq!(
                switched_to(&mut state, &asking(when_asked)),
                Some(WhenAsked::Ask)
            );
            assert_eq!(said_on_the_start_screen(&state), [""; 0]);
        }
    }

    #[test]
    fn the_key_does_not_leave_bypass() {
        let mut state = State::new();
        assert_eq!(switched_to(&mut state, &asking(WhenAsked::Bypass)), None);
        let said = state.note.clone().unwrap_or_default();
        assert!(said.starts_with("Bypass mode stays on"), "{said}");
        assert_eq!(state.who_answers_switched(), None);
    }

    #[test]
    fn without_a_reviewer_that_may_answer_the_session_stays_as_it_is() {
        let none = InForce {
            reviewer_to_ask: Err("no reviewer is named".to_owned()),
            ..asking(WhenAsked::Ask)
        };
        let elsewhere = InForce {
            only_local: OnlyLocal {
                by_user: true,
                by_project: false,
            },
            ..asking(WhenAsked::Ask)
        };
        for (in_force, why) in [
            (none, "no reviewer is named"),
            (elsewhere, "runs elsewhere"),
        ] {
            let mut state = State::new();
            assert_eq!(switched_to(&mut state, &in_force), None);
            assert_eq!(state.who_answers_switched(), None);
            let said = said_on_the_start_screen(&state).concat();
            assert!(said.starts_with("Allow mode can't start: "), "{said}");
            assert!(said.contains(why), "{said}");
        }
    }
}
