//! The flags `--mode`, `--nobody-there` and `--when-asked`, and who answers a gated call's question in
//! a session.

use clap::{Args, ValueEnum};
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

/// The modes that `--mode` can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Mode {
    /// You answer.
    Ask,
    /// The reviewer model your policy file names answers, and you answer what it doesn't.
    Allow,
    /// Nothing is asked, and a folder or host opens when a command needs it. Your refuse rules and
    /// hooks still count. Best in a container or a virtual machine.
    Bypass,
}

/// What happens to a question for the person while nobody is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum NobodyThere {
    /// Halter stops and keeps the question until `halter resume` answers it.
    Wait,
    /// The answer is no, and the work goes on.
    Refuse,
}

/// The flags that say who answers in a session with a person at the terminal.
#[derive(Debug, Args)]
pub(crate) struct WhoAnswersHere {
    /// Who answers when Halter stops a command: ask is you, allow is the reviewer model that your
    /// policy file names, with you for what it doesn't answer, and bypass is nobody: Halter asks
    /// nothing and opens what a command needs [default: the policy file's `when_asked`, or ask]
    #[arg(long, value_enum, value_name = "MODE", conflicts_with = "when_asked")]
    mode: Option<Mode>,
    /// The old name of `--mode`, which works as before: ask, refuse, allow, review or
    /// review,refuse
    #[arg(long, value_enum, value_name = "WHO")]
    when_asked: Option<WhenAskedChoice>,
}

impl WhoAnswersHere {
    pub(crate) fn given(&self) -> Option<WhoAnswers> {
        given(self.mode, None, self.when_asked)
    }
}

/// The flags that say who answers in a session that an editor opens.
#[derive(Debug, Args)]
pub(crate) struct WhoAnswersInEditor {
    /// Who answers when Halter stops a command: ask is the editor, allow is the reviewer model that
    /// your policy file names, with a no for what it doesn't answer, and bypass is nobody: Halter
    /// asks nothing and opens what a command needs [default: the policy file's `when_asked`, or ask]
    #[arg(long, value_enum, value_name = "MODE", conflicts_with = "when_asked")]
    mode: Option<Mode>,
    /// The old name of `--mode`, which works as before: ask, refuse, allow, review or
    /// review,refuse
    #[arg(long, value_enum, value_name = "WHO")]
    when_asked: Option<WhenAskedChoice>,
}

impl WhoAnswersInEditor {
    pub(crate) fn given(&self) -> Option<WhoAnswers> {
        given(self.mode, None, self.when_asked)
    }
}

/// The flags that say who answers in a session that nobody watches.
#[derive(Debug, Args)]
pub(crate) struct WhoAnswersLater {
    /// Who answers when Halter stops a command: ask is you, allow is the reviewer model that your
    /// policy file names, with you for what it doesn't answer, and bypass is nobody: Halter asks
    /// nothing and opens what a command needs [default: the policy file's `when_asked`, or ask]
    #[arg(long, value_enum, value_name = "MODE", conflicts_with = "when_asked")]
    mode: Option<Mode>,
    /// What to do with a question for you: wait stops until `halter resume` gives your answer, and
    /// refuse says no and goes on [default: wait]
    #[arg(long, value_enum, value_name = "ANSWER", requires = "mode")]
    nobody_there: Option<NobodyThere>,
    /// The old name of `--mode` and `--nobody-there`, which works as before: wait, refuse, allow,
    /// review or review,refuse
    #[arg(long, value_enum, value_name = "WHO")]
    when_asked: Option<WhenAskedChoice>,
}

impl WhoAnswersLater {
    pub(crate) fn given(&self) -> Option<WhoAnswers> {
        given(self.mode, self.nobody_there, self.when_asked)
    }
}

fn given(
    mode: Option<Mode>,
    nobody_there: Option<NobodyThere>,
    when_asked: Option<WhenAskedChoice>,
) -> Option<WhoAnswers> {
    let nobody_there = nobody_there.unwrap_or(NobodyThere::Wait);
    let mode = mode.map(|mode| WhoAnswers::Mode(mode, nobody_there));
    mode.or(when_asked.map(WhoAnswers::WhenAsked))
}

/// What the flags of a command say about who answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhoAnswers {
    /// `--mode`, with `--nobody-there`.
    Mode(Mode, NobodyThere),
    /// The old flag.
    WhenAsked(WhenAskedChoice),
}

impl WhoAnswers {
    /// The flag that says it.
    pub(crate) fn flag(self) -> &'static str {
        match self {
            WhoAnswers::Mode(..) => "--mode",
            WhoAnswers::WhenAsked(_) => "--when-asked",
        }
    }
}

/// Who answers in a session: the flag's choice, else the policy's, else the person. The person
/// answers as the question comes where they are at the terminal or in an editor, and later in a run,
/// whichever of `ask` and `wait` names them. In the mode `allow` they answer everything when the
/// policy names no reviewer. Fails when the flag names a way the session can't answer.
pub(crate) fn when_asked_setting(
    flag: Option<WhoAnswers>,
    policy: &Policy,
    person: &PersonAt,
) -> Result<WhenAsked, Outcome> {
    let setting = match flag {
        Some(WhoAnswers::Mode(Mode::Bypass, NobodyThere::Wait)) => WhenAsked::Bypass,
        Some(WhoAnswers::Mode(Mode::Bypass, NobodyThere::Refuse)) => {
            return Err(Outcome::CannotRun(
                "--mode bypass asks nothing, so --nobody-there has no question to refuse"
                    .to_owned(),
            ));
        }
        Some(WhoAnswers::Mode(Mode::Allow, _)) if policy.review.is_some() => WhenAsked::Review,
        Some(WhoAnswers::Mode(Mode::Ask | Mode::Allow, NobodyThere::Refuse)) => WhenAsked::Refuse,
        Some(WhoAnswers::Mode(Mode::Ask | Mode::Allow, NobodyThere::Wait)) => WhenAsked::Ask,
        Some(WhoAnswers::WhenAsked(choice)) => named_by_the_old_flag(choice, person)?,
        None => policy.when_asked.unwrap_or(WhenAsked::Ask),
    };
    Ok(match (setting, person) {
        (WhenAsked::Ask | WhenAsked::Wait, PersonAt::Nowhere) => WhenAsked::Wait,
        (
            WhenAsked::Ask | WhenAsked::Wait,
            PersonAt::Terminal | PersonAt::Editor(_) | PersonAt::PerhapsEditor(_),
        ) => WhenAsked::Ask,
        (WhenAsked::Refuse | WhenAsked::Review | WhenAsked::Allow | WhenAsked::Bypass, _) => {
            setting
        }
    })
}

/// Whether a command that Halter can't read is answered with no too. The older settings let it run.
pub(crate) fn refuses_unreadable(flag: Option<WhoAnswers>) -> bool {
    matches!(flag, Some(WhoAnswers::Mode(_, NobodyThere::Refuse)))
}

fn named_by_the_old_flag(choice: WhenAskedChoice, person: &PersonAt) -> Result<WhenAsked, Outcome> {
    match choice {
        WhenAskedChoice::Ask if *person == PersonAt::Nowhere => Err(Outcome::CannotRun(
            "--when-asked ask needs the terminal UI; a run with nobody at the terminal \
             waits with --when-asked wait"
                .to_owned(),
        )),
        WhenAskedChoice::Wait if *person != PersonAt::Nowhere => Err(Outcome::CannotRun(
            "--when-asked wait is for halter run, where nobody can answer until later; the \
             terminal UI and halter acp ask with --when-asked ask"
                .to_owned(),
        )),
        WhenAskedChoice::Ask | WhenAskedChoice::Wait => Ok(WhenAsked::Ask),
        WhenAskedChoice::Refuse => Ok(WhenAsked::Refuse),
        WhenAskedChoice::Allow => Ok(WhenAsked::Allow),
        WhenAskedChoice::Review | WhenAskedChoice::ReviewRefuse => Ok(WhenAsked::Review),
    }
}

/// What to say before a session about the flags that chose who answers: the new name of an old one,
/// and that `allow` has no reviewer to ask.
pub(crate) fn about_who_answers(
    flag: Option<WhoAnswers>,
    policy: &Policy,
    person: &PersonAt,
) -> Option<String> {
    match flag? {
        WhoAnswers::Mode(Mode::Allow, nobody_there) if policy.review.is_none() => {
            let instead = match (person, nobody_there) {
                (PersonAt::Nowhere, NobodyThere::Wait) => "Halter stops at every question for you",
                (_, NobodyThere::Refuse) => "every question is answered with no",
                (_, NobodyThere::Wait) => "every question comes to you",
            };
            Some(format!(
                "--mode allow has no reviewer to ask, so {instead}. Name the reviewer's profile \
                 under [review] in the policy file"
            ))
        }
        WhoAnswers::Mode(Mode::Ask | Mode::Allow | Mode::Bypass, _) => None,
        WhoAnswers::WhenAsked(choice) => new_name(choice, person),
    }
}

/// The new name of the old flag's `choice`, or none for `allow`, which has none.
fn new_name(choice: WhenAskedChoice, person: &PersonAt) -> Option<String> {
    let is_here = *person != PersonAt::Nowhere;
    // There, what the reviewer doesn't answer is refused in the new mode too.
    let in_editor = matches!(person, PersonAt::Editor(_) | PersonAt::PerhapsEditor(_));
    let (old, new) = match choice {
        WhenAskedChoice::Ask => ("ask", "--mode ask"),
        WhenAskedChoice::Wait => ("wait", "--mode ask --nobody-there wait"),
        WhenAskedChoice::Refuse if is_here => {
            let nearest = "--when-asked refuse works as before. The nearest new setting here is \
                           --mode ask, which asks you";
            return Some(nearest.to_owned());
        }
        WhenAskedChoice::Refuse => ("refuse", "--mode ask --nobody-there refuse"),
        WhenAskedChoice::Review => ("review", "--mode allow"),
        WhenAskedChoice::ReviewRefuse if in_editor => ("review,refuse", "--mode allow"),
        WhenAskedChoice::ReviewRefuse if is_here => {
            let nearest = "--when-asked review,refuse works as before. The nearest new setting \
                           here is --mode allow, which asks you what the reviewer doesn't answer";
            return Some(nearest.to_owned());
        }
        WhenAskedChoice::ReviewRefuse => ("review,refuse", "--mode allow --nobody-there refuse"),
        WhenAskedChoice::Allow => return None,
    };
    Some(format!(
        "--when-asked {old} works as before. Its new name is {new}"
    ))
}

/// What the `allow` setting or the mode bypass gives up, said before the session starts, or none for
/// any other setting.
pub(crate) fn unasked_warning(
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
        (WhenAsked::Bypass, SandboxSetting::Os) => Some(
            "--mode bypass: Halter asks nothing, and opens a folder or a host when a command needs \
             it. Your refuse rules and hooks still apply",
        ),
        (WhenAsked::Bypass, SandboxSetting::Outside) => Some(
            "--mode bypass: Halter asks nothing, and the sandbox is outside, so only your refuse \
             rules are left",
        ),
        (WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Refuse | WhenAsked::Review, _) => None,
    }
}

/// Says `unasked_warning`'s text on standard error, when there is one.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_of_unasked(when_asked: WhenAsked, sandbox: SandboxSetting) {
    if let Some(warning) = unasked_warning(when_asked, sandbox) {
        eprintln!("halter: {warning}");
    }
}

#[cfg(test)]
mod tests {
    use halter_core::policy::ReviewSettings;

    use super::*;
    use crate::reviewer_choice::fallback;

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
                Some(WhoAnswers::WhenAsked(WhenAskedChoice::Wait)),
                &policy(Some(WhenAsked::Refuse)),
                &PersonAt::Nowhere
            )
            .ok(),
            Some(WhenAsked::Wait)
        );
        assert_eq!(
            when_asked_setting(
                Some(WhoAnswers::WhenAsked(WhenAskedChoice::Ask)),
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
            when_asked_setting(
                Some(WhoAnswers::WhenAsked(WhenAskedChoice::Allow)),
                &refuse,
                &PersonAt::Nowhere
            )
            .ok(),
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
                Some(WhoAnswers::WhenAsked(WhenAskedChoice::Wait)),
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
            let given = |flag| {
                when_asked_setting(Some(WhoAnswers::WhenAsked(flag)), &policy(None), &editor).ok()
            };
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
                    when_asked_setting(
                        Some(WhoAnswers::WhenAsked(flag)),
                        &policy(Some(WhenAsked::Refuse)),
                        &person
                    )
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
            when_asked_setting(
                Some(WhoAnswers::WhenAsked(WhenAskedChoice::Ask)),
                &policy(None),
                &PersonAt::Nowhere
            )
            .is_err()
        );
        assert!(
            when_asked_setting(
                Some(WhoAnswers::WhenAsked(WhenAskedChoice::Wait)),
                &policy(None),
                &PersonAt::Terminal
            )
            .is_err()
        );
    }

    /// A policy that names a reviewer when `has_reviewer`.
    fn with_reviewer(has_reviewer: bool) -> Policy {
        let review = has_reviewer.then(|| ReviewSettings {
            profile: "/home/dev/reviewer.toml".into(),
            send_files: false,
        });
        Policy {
            review,
            ..policy(Some(WhenAsked::Allow))
        }
    }

    #[test]
    fn a_mode_says_who_answers_whatever_the_policy_says() {
        let [editor, _] = editors();
        let (ask, allow) = (Mode::Ask, Mode::Allow);
        let (wait, refuse) = (NobodyThere::Wait, NobodyThere::Refuse);
        for (mode, nobody_there, has_reviewer, person, expected) in [
            (ask, wait, true, PersonAt::Terminal, WhenAsked::Ask),
            (ask, wait, true, editor.clone(), WhenAsked::Ask),
            (ask, wait, true, PersonAt::Nowhere, WhenAsked::Wait),
            (ask, refuse, true, PersonAt::Nowhere, WhenAsked::Refuse),
            (allow, wait, true, PersonAt::Terminal, WhenAsked::Review),
            (allow, refuse, true, PersonAt::Nowhere, WhenAsked::Review),
            (allow, wait, false, PersonAt::Terminal, WhenAsked::Ask),
            (allow, wait, false, editor, WhenAsked::Ask),
            (allow, wait, false, PersonAt::Nowhere, WhenAsked::Wait),
            (allow, refuse, false, PersonAt::Nowhere, WhenAsked::Refuse),
        ] {
            let flag = Some(WhoAnswers::Mode(mode, nobody_there));
            let policy = with_reviewer(has_reviewer);
            assert_eq!(
                when_asked_setting(flag, &policy, &person).ok(),
                Some(expected),
                "{flag:?} {has_reviewer} {person:?}"
            );
            let said = about_who_answers(flag, &policy, &person);
            assert_eq!(said.is_some(), mode == allow && !has_reviewer);
        }
    }

    #[test]
    fn what_allow_says_without_a_reviewer_is_what_happens_to_a_question() {
        let said = |person, nobody_there| {
            let flag = Some(WhoAnswers::Mode(Mode::Allow, nobody_there));
            about_who_answers(flag, &with_reviewer(false), person).unwrap()
        };
        let here = said(&PersonAt::Terminal, NobodyThere::Wait);
        assert!(here.contains("every question comes to you."), "{here}");
        let waits = said(&PersonAt::Nowhere, NobodyThere::Wait);
        assert!(waits.contains("stops at every question"), "{waits}");
        let refused = said(&PersonAt::Nowhere, NobodyThere::Refuse);
        assert!(refused.contains("answered with no."), "{refused}");
    }

    #[test]
    fn the_new_name_of_an_old_flag_gives_the_same_answers() {
        let policy = with_reviewer(true);
        let new = |mode, nobody_there| WhoAnswers::Mode(mode, nobody_there);
        let (wait, refuse) = (NobodyThere::Wait, NobodyThere::Refuse);
        for (old, person, name, same) in [
            (
                WhenAskedChoice::Ask,
                PersonAt::Terminal,
                "--mode ask",
                new(Mode::Ask, wait),
            ),
            (
                WhenAskedChoice::Wait,
                PersonAt::Nowhere,
                "--mode ask --nobody-there wait",
                new(Mode::Ask, wait),
            ),
            (
                WhenAskedChoice::Refuse,
                PersonAt::Nowhere,
                "--mode ask --nobody-there refuse",
                new(Mode::Ask, refuse),
            ),
            (
                WhenAskedChoice::Review,
                PersonAt::Terminal,
                "--mode allow",
                new(Mode::Allow, wait),
            ),
            (
                WhenAskedChoice::Review,
                PersonAt::Nowhere,
                "--mode allow",
                new(Mode::Allow, wait),
            ),
            (
                WhenAskedChoice::ReviewRefuse,
                PersonAt::Nowhere,
                "--mode allow --nobody-there refuse",
                new(Mode::Allow, refuse),
            ),
            // An editor's session refuses what the reviewer doesn't answer either way.
            (
                WhenAskedChoice::ReviewRefuse,
                PersonAt::PerhapsEditor("Zed".to_owned()),
                "--mode allow",
                new(Mode::Allow, wait),
            ),
        ] {
            let old = Some(WhoAnswers::WhenAsked(old));
            let said = about_who_answers(old, &policy, &person).unwrap();
            assert!(said.ends_with(&format!("Its new name is {name}")), "{said}");
            assert_eq!(old.map(WhoAnswers::flag), Some("--when-asked"));
            assert_eq!(same.flag(), "--mode");
            let setting = |flag| when_asked_setting(flag, &policy, &person).ok();
            assert_eq!(setting(old), setting(Some(same)));
            // Only a reviewer has somebody to fall back on.
            if setting(old) == Some(WhenAsked::Review) {
                assert_eq!(fallback(old, &person), fallback(Some(same), &person));
            }
        }
    }

    #[test]
    fn an_old_flag_with_no_new_name_says_what_comes_nearest() {
        let policy = with_reviewer(true);
        for (old, nearest) in [
            (WhenAskedChoice::Refuse, Some("--mode ask, which asks you")),
            (WhenAskedChoice::ReviewRefuse, Some("--mode allow, which")),
            (WhenAskedChoice::Allow, None),
        ] {
            let flag = Some(WhoAnswers::WhenAsked(old));
            let said = about_who_answers(flag, &policy, &PersonAt::Terminal);
            match nearest {
                Some(nearest) => assert!(said.unwrap().contains(nearest)),
                None => assert_eq!(said, None),
            }
        }
    }

    #[test]
    fn allow_and_bypass_warn_and_outside_says_what_is_left() {
        assert!(unasked_warning(WhenAsked::Refuse, SandboxSetting::Outside).is_none());
        assert!(
            unasked_warning(WhenAsked::Allow, SandboxSetting::Outside)
                .is_some_and(|text| text.contains("only the refuse rules are left"))
        );
        assert!(
            unasked_warning(WhenAsked::Allow, SandboxSetting::Os)
                .is_some_and(|text| text.contains("the sandbox"))
        );
        for (sandbox, words) in [
            (SandboxSetting::Os, "opens a folder or a host"),
            (SandboxSetting::Outside, "only your refuse rules are left"),
        ] {
            let said = unasked_warning(WhenAsked::Bypass, sandbox).unwrap();
            assert!(said.contains(words), "{said}");
        }
    }
}
