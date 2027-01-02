//! Whether Halter's own tools that reach outside the project can get the yes that each needs.

use halter_core::person_at::PersonAt;
use halter_core::resume::{ResumeDecision, StoppedSession, allows_an_open_call};
use halter_core::when_asked::WhenAsked;

/// Whether a copy, a push or an install can get a yes while the session runs. Without one the tool
/// would only ever be refused, so the model is not offered it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum YesToOwnStep {
    /// A person is there, or the mode bypass says yes for them.
    CanCome,
    /// Nobody is, or only an editor that may say yes by itself.
    CannotCome,
}

impl YesToOwnStep {
    /// Whether one can come in a session with a `person` there and whose questions `when_asked` answers.
    pub(crate) fn in_a_session(person: &PersonAt, when_asked: WhenAsked) -> YesToOwnStep {
        if person.is_certain() || when_asked == WhenAsked::Bypass {
            YesToOwnStep::CanCome
        } else {
            YesToOwnStep::CannotCome
        }
    }

    pub(crate) fn can_come(self) -> bool {
        self == YesToOwnStep::CanCome
    }

    /// Whether the session `stopped` still has a use for its tool `name` when it goes on with `decision`.
    /// One that began without the tool has none, since its model was never told of it.
    pub(crate) fn keeps_the_tool(
        self,
        name: &str,
        stopped: &StoppedSession,
        decision: Option<&ResumeDecision>,
    ) -> bool {
        let had_it = stopped
            .manifest()
            .tools
            .iter()
            .any(|spec| spec.name == name);
        had_it && (self.can_come() || allows_an_open_call(name, stopped.lines(), decision))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_comes_from_a_person_or_the_mode_bypass_and_from_nobody_else() {
        let editor = || "an editor".to_owned();
        for (person, in_ask_mode) in [
            (PersonAt::Terminal, true),
            (PersonAt::Editor(editor()), true),
            (PersonAt::PerhapsEditor(editor()), false),
            (PersonAt::Nowhere, false),
        ] {
            let yes = |when_asked| YesToOwnStep::in_a_session(&person, when_asked).can_come();
            assert_eq!(yes(WhenAsked::Ask), in_ask_mode, "{person:?}");
            assert_eq!(yes(WhenAsked::Allow), in_ask_mode, "{person:?}");
            assert!(yes(WhenAsked::Bypass), "{person:?}");
        }
    }
}
