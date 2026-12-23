//! The `--when-asked` flag, and who answers a gated call's question in a session.

use clap::ValueEnum;
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::when_asked::WhenAsked;

use crate::exit::Outcome;

/// Who `--when-asked` can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum WhenAskedChoice {
    /// The person at the terminal or in the editor answers.
    Ask,
    /// The run stops until `halter resume` gives the answer.
    Wait,
    /// Nobody answers, and the call is refused.
    Refuse,
    /// Nobody answers, and the call runs.
    Allow,
    /// The reviewer the policy names answers, and the person answers what it doesn't.
    Review,
    /// The reviewer the policy names answers, and a question it doesn't answer is refused.
    #[value(name = "review,refuse")]
    ReviewRefuse,
}

/// Who answers in a session: the flag's choice, else the policy's, else the person. The person
/// answers as the question comes where they are at the terminal or in an editor, and later in a run,
/// whichever of `ask` and `wait` names them. Fails when the flag names a way the session can't
/// answer.
pub(crate) fn when_asked_setting(
    flag: Option<WhenAskedChoice>,
    policy: &Policy,
    person: &PersonAt,
) -> Result<WhenAsked, Outcome> {
    let setting = match flag {
        Some(WhenAskedChoice::Ask) if *person == PersonAt::Nowhere => {
            return Err(Outcome::CannotRun(
                "--when-asked ask needs the terminal UI; a run with nobody at the terminal \
                 waits with --when-asked wait"
                    .to_owned(),
            ));
        }
        Some(WhenAskedChoice::Wait) if *person != PersonAt::Nowhere => {
            return Err(Outcome::CannotRun(
                "--when-asked wait is for halter run, where nobody can answer until later; the \
                 terminal UI and halter acp ask with --when-asked ask"
                    .to_owned(),
            ));
        }
        Some(WhenAskedChoice::Ask | WhenAskedChoice::Wait) => WhenAsked::Ask,
        None => policy.when_asked.unwrap_or(WhenAsked::Ask),
        Some(WhenAskedChoice::Refuse) => WhenAsked::Refuse,
        Some(WhenAskedChoice::Allow) => WhenAsked::Allow,
        Some(WhenAskedChoice::Review | WhenAskedChoice::ReviewRefuse) => WhenAsked::Review,
    };
    Ok(match (setting, person) {
        (WhenAsked::Ask | WhenAsked::Wait, PersonAt::Nowhere) => WhenAsked::Wait,
        (
            WhenAsked::Ask | WhenAsked::Wait,
            PersonAt::Terminal | PersonAt::Editor(_) | PersonAt::PerhapsEditor(_),
        ) => WhenAsked::Ask,
        (WhenAsked::Refuse | WhenAsked::Review | WhenAsked::Allow, _) => setting,
    })
}

/// What the `allow` setting gives up, said before the session starts, or none for any other
/// setting.
pub(crate) fn allow_warning(
    when_asked: WhenAsked,
    sandbox: SandboxSetting,
) -> Option<&'static str> {
    match (when_asked, sandbox) {
        (WhenAsked::Allow, SandboxSetting::Os) => Some(
            "--when-asked allow: no command the gate stops will ask first; the sandbox, \
             the hidden files and the refuse rules still apply",
        ),
        (WhenAsked::Allow, SandboxSetting::Outside) => Some(
            "--when-asked allow: no command the gate stops will ask first, and the \
             sandbox is outside, so only the refuse rules are left",
        ),
        (WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Refuse | WhenAsked::Review, _) => None,
    }
}

/// Says `allow_warning`'s text on standard error, when there is one.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_of_allow(when_asked: WhenAsked, sandbox: SandboxSetting) {
    if let Some(warning) = allow_warning(when_asked, sandbox) {
        eprintln!("halter: {warning}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(when_asked: Option<WhenAsked>) -> Policy {
        Policy {
            when_asked,
            ..Policy::default()
        }
    }

    fn editors() -> [PersonAt; 2] {
        let name = "Zed".to_owned();
        [
            PersonAt::Editor(name.clone()),
            PersonAt::PerhapsEditor(name),
        ]
    }

    #[test]
    fn a_flag_naming_the_person_wins_over_the_policy() {
        assert_eq!(
            when_asked_setting(
                Some(WhenAskedChoice::Wait),
                &policy(Some(WhenAsked::Refuse)),
                &PersonAt::Nowhere
            )
            .ok(),
            Some(WhenAsked::Wait)
        );
        assert_eq!(
            when_asked_setting(
                Some(WhenAskedChoice::Ask),
                &policy(Some(WhenAsked::Review)),
                &PersonAt::Terminal
            )
            .ok(),
            Some(WhenAsked::Ask)
        );
    }

    #[test]
    fn the_flag_wins_over_the_policy() {
        let refuse = policy(Some(WhenAsked::Refuse));
        assert_eq!(
            when_asked_setting(Some(WhenAskedChoice::Allow), &refuse, &PersonAt::Nowhere).ok(),
            Some(WhenAsked::Allow)
        );
        assert_eq!(
            when_asked_setting(None, &refuse, &PersonAt::Terminal).ok(),
            Some(WhenAsked::Refuse)
        );
    }

    #[test]
    fn the_person_answers_at_the_terminal_in_the_ui_and_later_elsewhere() {
        for written in [None, Some(WhenAsked::Ask), Some(WhenAsked::Wait)] {
            let policy = policy(written);
            assert_eq!(
                when_asked_setting(None, &policy, &PersonAt::Terminal).ok(),
                Some(WhenAsked::Ask)
            );
            assert_eq!(
                when_asked_setting(None, &policy, &PersonAt::Nowhere).ok(),
                Some(WhenAsked::Wait)
            );
        }
        assert_eq!(
            when_asked_setting(
                Some(WhenAskedChoice::Wait),
                &policy(None),
                &PersonAt::Nowhere
            )
            .ok(),
            Some(WhenAsked::Wait)
        );
    }

    #[test]
    fn the_person_answers_in_an_editor_as_at_the_terminal() {
        for editor in editors() {
            for written in [None, Some(WhenAsked::Ask), Some(WhenAsked::Wait)] {
                assert_eq!(
                    when_asked_setting(None, &policy(written), &editor).ok(),
                    Some(WhenAsked::Ask)
                );
            }
            let given = |flag| when_asked_setting(Some(flag), &policy(None), &editor).ok();
            assert_eq!(given(WhenAskedChoice::Ask), Some(WhenAsked::Ask));
            assert_eq!(given(WhenAskedChoice::Wait), None);
            let refuse = policy(Some(WhenAsked::Refuse));
            assert_eq!(
                when_asked_setting(None, &refuse, &editor).ok(),
                Some(WhenAsked::Refuse)
            );
        }
    }

    #[test]
    fn both_review_flags_set_review_anywhere() {
        for flag in [WhenAskedChoice::Review, WhenAskedChoice::ReviewRefuse] {
            let [editor, perhaps] = editors();
            for person in [PersonAt::Terminal, PersonAt::Nowhere, editor, perhaps] {
                assert_eq!(
                    when_asked_setting(Some(flag), &policy(Some(WhenAsked::Refuse)), &person).ok(),
                    Some(WhenAsked::Review)
                );
            }
        }
        assert_eq!(
            WhenAskedChoice::from_str("review,refuse", false).ok(),
            Some(WhenAskedChoice::ReviewRefuse)
        );
    }

    #[test]
    fn a_flag_the_session_cant_answer_by_is_refused() {
        assert!(
            when_asked_setting(
                Some(WhenAskedChoice::Ask),
                &policy(None),
                &PersonAt::Nowhere
            )
            .is_err()
        );
        assert!(
            when_asked_setting(
                Some(WhenAskedChoice::Wait),
                &policy(None),
                &PersonAt::Terminal
            )
            .is_err()
        );
    }

    #[test]
    fn only_allow_warns_and_outside_says_what_is_left() {
        assert!(allow_warning(WhenAsked::Refuse, SandboxSetting::Outside).is_none());
        assert!(
            allow_warning(WhenAsked::Allow, SandboxSetting::Outside)
                .is_some_and(|text| text.contains("only the refuse rules are left"))
        );
        assert!(
            allow_warning(WhenAsked::Allow, SandboxSetting::Os)
                .is_some_and(|text| text.contains("the sandbox"))
        );
    }
}
