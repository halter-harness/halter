//! Which of the user's credentials they let this session's commands have, as its record tells.

use std::collections::BTreeSet;

use crate::active_path::active_path;
use crate::approval::{Decision, Finding, Question};
use crate::earlier_no::{answered_by_a_person, since_the_user_wrote};
use crate::event::Line;

/// The result of a call that needs a credential the user just said no to. `{names}` is filled in.
pub(crate) const REFUSED_KEY: &str = "Halter did not run this command. The user said no to giving \
{names} to the commands of this session, and has written nothing since. Go on without it, or ask the \
user how to go on.";

/// The credentials among `findings` whose first use in the session of `lines` this would be: no person
/// has said yes to one of them, nor to a command that was given it. One that the policy marks `free` has
/// the user's yes there. A yes on a branch that they rewound
/// away from does not count.
pub(crate) fn first_used(lines: &[Line], findings: &[Finding]) -> Vec<String> {
    let mut allowed = BTreeSet::new();
    for answered in answered_by_a_person(active_path(lines)) {
        if answered.decision == Decision::Allowed {
            allowed.extend(names_in(answered.question));
        }
    }
    let mut first = Vec::new();
    for finding in findings {
        if let Finding::Grant { name } = finding
            && !allowed.contains(name)
            && !first.contains(name)
        {
            first.push(name.clone());
        }
    }
    first
}

/// Those of `names` that the user said no to since they last wrote.
pub(crate) fn just_refused(lines: &[Line], names: &[String]) -> Vec<String> {
    let mut refused = BTreeSet::new();
    for answered in since_the_user_wrote(lines) {
        if let (Decision::Refused, Question::Keys { names }) =
            (answered.decision, answered.question)
        {
            refused.extend(names);
        }
    }
    names
        .iter()
        .filter(|name| refused.contains(name))
        .cloned()
        .collect()
}

/// The credentials that a yes to `question` gave to a command.
fn names_in(question: &Question) -> Vec<String> {
    match question {
        Question::Keys { names } => names.clone(),
        Question::Command { findings, .. } => findings
            .iter()
            .filter_map(|finding| match finding {
                Finding::Grant { name } => Some(name.clone()),
                _ => None,
            })
            .collect(),
        Question::Hosts { .. } | Question::Folder { .. } | Question::ToolCall { .. } => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::approval::DecidedBy;
    use crate::event::Entry;

    fn grant(name: &str) -> Finding {
        Finding::Grant {
            name: name.to_owned(),
        }
    }

    fn about_the_key() -> Question {
        Question::Keys {
            names: vec!["KEY".to_owned()],
        }
    }

    fn about_a_command_with_it() -> Question {
        Question::Command {
            findings: vec![Finding::ToolAsks, grant("KEY")],
            script_files: Vec::new(),
            changed_beside: Vec::new(),
            more_changed_beside: 0,
            runs_unshown_code: false,
        }
    }

    fn answered(question: Question, decision: Decision, decided_by: DecidedBy) -> [Entry; 2] {
        [
            Entry::ApprovalRequested {
                call_id: "c".to_owned(),
                input_sha256: "0".repeat(64),
                question,
            },
            Entry::ApprovalDecided {
                call_id: "c".to_owned(),
                decision,
                decided_by,
                waited_ms: 0,
                editor: None,
            },
        ]
    }

    fn recorded(entries: impl IntoIterator<Item = Entry>) -> Vec<Line> {
        (0..)
            .zip(entries)
            .map(|(seq, entry): (u64, Entry)| Line {
                seq,
                parent: seq.checked_sub(1),
                ts: Timestamp::UNIX_EPOCH,
                entry,
            })
            .collect()
    }

    #[test]
    fn a_persons_yes_to_the_key_or_to_a_command_with_it_is_the_first_use() {
        let findings = [
            grant("KEY"),
            Finding::ToolAsks,
            grant("OTHER"),
            grant("KEY"),
        ];
        let (yes, no) = (Decision::Allowed, Decision::Refused);
        for (question, decision, by, first) in [
            (about_the_key(), yes, DecidedBy::Person, &["OTHER"][..]),
            (
                about_a_command_with_it(),
                yes,
                DecidedBy::Editor,
                &["OTHER"],
            ),
            (about_the_key(), no, DecidedBy::Person, &["KEY", "OTHER"]),
            (
                about_a_command_with_it(),
                yes,
                DecidedBy::Reviewer,
                &["KEY", "OTHER"],
            ),
        ] {
            let lines = recorded(answered(question, decision, by));
            assert_eq!(first_used(&lines, &findings), first, "{lines:?}");
        }
    }

    #[test]
    fn a_yes_that_a_rewind_left_does_not_count() {
        let mut lines = recorded(answered(
            about_the_key(),
            Decision::Allowed,
            DecidedBy::Person,
        ));
        let again = Entry::UserMessage {
            prompt: 1,
            text: "again".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        };
        lines.push(Line {
            seq: 2,
            parent: Some(0),
            ts: Timestamp::UNIX_EPOCH,
            entry: again,
        });
        assert_eq!(first_used(&lines, &[grant("KEY")]), ["KEY"]);
    }

    #[test]
    fn only_a_no_to_the_key_since_the_user_wrote_holds() {
        let names = ["KEY".to_owned(), "OTHER".to_owned()];
        let no = |question| recorded(answered(question, Decision::Refused, DecidedBy::Person));
        assert_eq!(just_refused(&no(about_the_key()), &names), ["KEY"]);
        assert_eq!(
            just_refused(&no(about_a_command_with_it()), &names),
            [""; 0]
        );
        let written = Entry::UserMessage {
            prompt: 1,
            text: "use it".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        };
        let asked = answered(about_the_key(), Decision::Refused, DecidedBy::Person);
        let then_wrote = recorded(asked.into_iter().chain([written]));
        assert_eq!(just_refused(&then_wrote, &names), [""; 0]);
    }
}
