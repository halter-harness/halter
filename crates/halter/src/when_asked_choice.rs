//! The `--when-asked` flag, and who answers a gated call's question in a session.

use clap::ValueEnum;
use halter_core::policy::Policy;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::when_asked::WhenAsked;

use crate::exit::Outcome;

/// Who `--when-asked` can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum WhenAskedChoice {
    /// The person at the terminal answers.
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

/// Whether a person can answer at a terminal while the session runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answering {
    /// The terminal UI, where the person answers as the question comes.
    AtTheTerminal,
    /// A run or a resume, where the person answers later.
    Later,
    /// An editor, which is asked nothing: what would be asked is refused.
    InAnEditor,
}

/// Who answers in a session: the flag's choice, else the policy's, else the person. The person
/// answers at the terminal in the UI and later in a run, whichever of `ask` and `wait` names
/// them, and in an editor's session both mean refuse. Fails when the flag names a way the
/// session can't answer.
pub(crate) fn when_asked_setting(
    flag: Option<WhenAskedChoice>,
    policy: &Policy,
    answering: Answering,
) -> Result<WhenAsked, Outcome> {
    let setting = match flag {
        Some(WhenAskedChoice::Ask) if answering == Answering::Later => {
            return Err(Outcome::CannotRun(
                "--when-asked ask needs the terminal UI; a run with nobody at the terminal \
                 waits with --when-asked wait"
                    .to_owned(),
            ));
        }
        Some(WhenAskedChoice::Wait) if answering == Answering::AtTheTerminal => {
            return Err(Outcome::CannotRun(
                "--when-asked wait is for a run with nobody at the terminal; the terminal UI \
                 asks with --when-asked ask"
                    .to_owned(),
            ));
        }
        Some(WhenAskedChoice::Ask | WhenAskedChoice::Wait)
            if answering == Answering::InAnEditor =>
        {
            return Err(Outcome::CannotRun(
                "halter acp can't ask anyone; give --when-asked refuse, allow, review or \
                 review,refuse"
                    .to_owned(),
            ));
        }
        Some(WhenAskedChoice::Ask | WhenAskedChoice::Wait) => WhenAsked::Ask,
        None => policy.when_asked.unwrap_or(WhenAsked::Ask),
        Some(WhenAskedChoice::Refuse) => WhenAsked::Refuse,
        Some(WhenAskedChoice::Allow) => WhenAsked::Allow,
        Some(WhenAskedChoice::Review | WhenAskedChoice::ReviewRefuse) => WhenAsked::Review,
    };
    Ok(match (setting, answering) {
        (WhenAsked::Ask | WhenAsked::Wait, Answering::AtTheTerminal) => WhenAsked::Ask,
        (WhenAsked::Ask | WhenAsked::Wait, Answering::Later) => WhenAsked::Wait,
        (WhenAsked::Ask | WhenAsked::Wait, Answering::InAnEditor) => WhenAsked::Refuse,
        (WhenAsked::Refuse | WhenAsked::Review | WhenAsked::Allow, _) => setting,
    })
}

/// Fails for an editor's session outside Halter's sandbox when neither `flag` nor `policy` says
/// how a question is answered. The refuse setting runs a command the gate can't read, since a
/// sandbox or the user's own choice stands behind it, and here there would be neither.
pub(crate) fn check_unread_commands_have_an_answer(
    flag: Option<WhenAskedChoice>,
    policy: &Policy,
    answering: Answering,
    sandbox: SandboxSetting,
) -> Result<(), Outcome> {
    let nobody_chose = flag.is_none()
        && matches!(
            policy.when_asked,
            None | Some(WhenAsked::Ask | WhenAsked::Wait)
        );
    let in_an_editor = answering == Answering::InAnEditor;
    if in_an_editor && nobody_chose && sandbox == SandboxSetting::Outside {
        return Err(Outcome::CannotRun(
            "with the sandbox outside, halter acp can't ask about a command it can't read \
             before it runs; give --when-asked review,refuse to have a reviewer decide, or \
             refuse or allow, which both run it"
                .to_owned(),
        ));
    }
    Ok(())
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

    #[test]
    fn a_flag_naming_the_person_wins_over_the_policy() {
        assert_eq!(
            when_asked_setting(
                Some(WhenAskedChoice::Wait),
                &policy(Some(WhenAsked::Refuse)),
                Answering::Later
            )
            .ok(),
            Some(WhenAsked::Wait)
        );
        assert_eq!(
            when_asked_setting(
                Some(WhenAskedChoice::Ask),
                &policy(Some(WhenAsked::Review)),
                Answering::AtTheTerminal
            )
            .ok(),
            Some(WhenAsked::Ask)
        );
    }

    #[test]
    fn the_flag_wins_over_the_policy() {
        let refuse = policy(Some(WhenAsked::Refuse));
        assert_eq!(
            when_asked_setting(Some(WhenAskedChoice::Allow), &refuse, Answering::Later).ok(),
            Some(WhenAsked::Allow)
        );
        assert_eq!(
            when_asked_setting(None, &refuse, Answering::AtTheTerminal).ok(),
            Some(WhenAsked::Refuse)
        );
    }

    #[test]
    fn the_person_answers_at_the_terminal_in_the_ui_and_later_elsewhere() {
        for written in [None, Some(WhenAsked::Ask), Some(WhenAsked::Wait)] {
            let policy = policy(written);
            assert_eq!(
                when_asked_setting(None, &policy, Answering::AtTheTerminal).ok(),
                Some(WhenAsked::Ask)
            );
            assert_eq!(
                when_asked_setting(None, &policy, Answering::Later).ok(),
                Some(WhenAsked::Wait)
            );
        }
        assert_eq!(
            when_asked_setting(Some(WhenAskedChoice::Wait), &policy(None), Answering::Later).ok(),
            Some(WhenAsked::Wait)
        );
    }

    #[test]
    fn an_editors_session_refuses_what_a_person_would_be_asked() {
        for written in [None, Some(WhenAsked::Ask), Some(WhenAsked::Wait)] {
            assert_eq!(
                when_asked_setting(None, &policy(written), Answering::InAnEditor).ok(),
                Some(WhenAsked::Refuse)
            );
        }
        for flag in [WhenAskedChoice::Ask, WhenAskedChoice::Wait] {
            let setting = when_asked_setting(Some(flag), &policy(None), Answering::InAnEditor);
            assert!(setting.is_err());
        }
        let allow = policy(Some(WhenAsked::Allow));
        assert_eq!(
            when_asked_setting(None, &allow, Answering::InAnEditor).ok(),
            Some(WhenAsked::Allow)
        );
    }

    #[test]
    fn an_editors_session_with_no_sandbox_needs_a_choice_about_unread_commands() {
        let check = check_unread_commands_have_an_answer;
        let outside = SandboxSetting::Outside;
        for written in [None, Some(WhenAsked::Ask), Some(WhenAsked::Wait)] {
            let policy = policy(written);
            assert!(check(None, &policy, Answering::InAnEditor, outside).is_err());
            assert!(check(None, &policy, Answering::InAnEditor, SandboxSetting::Os).is_ok());
            assert!(check(None, &policy, Answering::AtTheTerminal, outside).is_ok());
            assert!(check(None, &policy, Answering::Later, outside).is_ok());
            let flag = Some(WhenAskedChoice::Refuse);
            assert!(check(flag, &policy, Answering::InAnEditor, outside).is_ok());
        }
        for written in [WhenAsked::Refuse, WhenAsked::Allow, WhenAsked::Review] {
            let policy = policy(Some(written));
            assert!(check(None, &policy, Answering::InAnEditor, outside).is_ok());
        }
    }

    #[test]
    fn both_review_flags_set_review_anywhere() {
        for flag in [WhenAskedChoice::Review, WhenAskedChoice::ReviewRefuse] {
            for answering in [
                Answering::AtTheTerminal,
                Answering::Later,
                Answering::InAnEditor,
            ] {
                assert_eq!(
                    when_asked_setting(Some(flag), &policy(Some(WhenAsked::Refuse)), answering)
                        .ok(),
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
            when_asked_setting(Some(WhenAskedChoice::Ask), &policy(None), Answering::Later)
                .is_err()
        );
        assert!(
            when_asked_setting(
                Some(WhenAskedChoice::Wait),
                &policy(None),
                Answering::AtTheTerminal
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
