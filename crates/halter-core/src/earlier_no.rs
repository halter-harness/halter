//! What the user already said no to in a session, so that nobody asks them the same thing again.

use std::collections::BTreeSet;

use crate::approval::{DecidedBy, Decision, Finding, Question};
use crate::event::{Entry, Line};
use crate::first_key_use::used_by;
use crate::push::push_facts::{PushFacts, push_in};

/// The result of a call that the user refused before, word for word.
pub(crate) const REFUSED_BEFORE: &str = "Halter did not run this and did not ask again: the user \
refused the very same call, and has written nothing since. Do not try another way to do the same \
thing; ask the user how to go on.";

/// A question of the record with the answer it got.
pub(crate) struct Answered<'record> {
    input_sha256: &'record str,
    /// The place of the answer's line in the record.
    seq: u64,
    pub(crate) question: &'record Question,
    pub(crate) decision: Decision,
}

/// The questions in `lines` that a person answered, in the record's order. A decision answers the
/// last question asked, for the same call.
pub(crate) fn answered_by_a_person<'record>(
    lines: impl IntoIterator<Item = &'record Line>,
) -> impl Iterator<Item = Answered<'record>> {
    let mut open: Option<(&str, &str, &Question)> = None;
    lines.into_iter().filter_map(move |line| {
        if let Entry::ApprovalRequested {
            call_id,
            input_sha256,
            question,
        } = &line.entry
        {
            open = Some((call_id, input_sha256, question));
        }
        let Entry::ApprovalDecided {
            call_id,
            decision,
            decided_by,
            ..
        } = &line.entry
        else {
            return None;
        };
        let (asked_id, input_sha256, question) = open.take()?;
        (asked_id == call_id && is_a_person(*decided_by)).then_some(Answered {
            input_sha256,
            seq: line.seq,
            question,
            decision: *decision,
        })
    })
}

fn is_a_person(decided_by: DecidedBy) -> bool {
    match decided_by {
        DecidedBy::Person | DecidedBy::Editor | DecidedBy::ResumeFlag => true,
        DecidedBy::Unanswered
        | DecidedBy::Reviewer
        | DecidedBy::RefuseSetting
        | DecidedBy::AllowSetting
        | DecidedBy::BypassSetting
        | DecidedBy::Cancel => false,
    }
}

/// The hosts that the user refused in a session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RefusedHosts(BTreeSet<String>);

impl RefusedHosts {
    /// Those of the session of `lines`. The last answer about a host counts.
    ///
    /// A no covers the host on every port. It counts on a branch that a rewind left too, since going
    /// back takes no answer back.
    pub(crate) fn of(lines: &[Line]) -> RefusedHosts {
        let mut refused = BTreeSet::new();
        for answered in answered_by_a_person(lines) {
            let hosts = if let Question::Hosts { hosts } = answered.question {
                hosts.clone()
            } else if answered.decision == Decision::Allowed {
                // A yes that lets a server have a credential opens the server too. A no to that says
                // only that the credential stays here.
                let used = used_by(answered.question).into_iter();
                used.flat_map(|used| used.servers).collect()
            } else {
                continue;
            };
            for host in &hosts {
                match answered.decision {
                    Decision::Refused => refused.insert(without_port(host)),
                    Decision::Allowed => refused.remove(&without_port(host)),
                };
            }
        }
        RefusedHosts(refused)
    }

    /// Whether `host` is one of them, on any port.
    pub(crate) fn hold(&self, host: &str) -> bool {
        self.0.contains(&without_port(host))
    }
}

/// `hosts` in two parts: those the user may be asked about, and those that [`RefusedHosts::of`] the
/// session of `lines` holds.
pub(crate) fn without_refused_hosts(
    lines: &[Line],
    hosts: Vec<String>,
) -> (Vec<String>, Vec<String>) {
    let refused = RefusedHosts::of(lines);
    hosts.into_iter().partition(|host| !refused.hold(host))
}

/// Whether the user's last answer about `folder` in the session of `lines` was to keep it closed. As
/// with a host, a rewind takes that back no more than it does a yes given later. They can also open it
/// beside another question.
pub(crate) fn was_kept_closed(lines: &[Line], folder: &str) -> bool {
    let answers = answered_by_a_person(lines).filter_map(|answered| match answered.question {
        Question::Folder { folder: asked } => {
            (asked == folder).then_some((answered.seq, answered.decision))
        }
        Question::Command { .. }
        | Question::Keys { .. }
        | Question::Hosts { .. }
        | Question::ToolCall { .. } => None,
    });
    let Some((no, Decision::Refused)) = answers.last() else {
        return false;
    };
    let opens = |line: &Line| match &line.entry {
        Entry::SessionChanged(change) => change.opened_folder.as_deref() == Some(folder),
        _ => false,
    };
    !lines.iter().any(|line| line.seq > no && opens(line))
}

/// The name or address of `host` in small letters, without a port.
fn without_port(host: &str) -> String {
    let name = match host.rsplit_once(':') {
        // An IPv6 address has colons of its own, inside brackets.
        Some((name, port)) if !port.ends_with(']') => name,
        Some(_) | None => host,
    };
    name.trim_end_matches('.').to_ascii_lowercase()
}

/// Whether the user refused a push of the same branch as `facts` since they last wrote.
pub(crate) fn push_was_just_refused(lines: &[Line], facts: &PushFacts) -> bool {
    since_the_user_wrote(lines).any(|answered| {
        let refused = push_in(answered.question);
        answered.decision == Decision::Refused
            && refused.is_some_and(|refused| refused.is_the_same_place(facts))
    })
}

/// Whether the user refused this very call since they last wrote: the same input, stopped for the
/// same reasons and running the same script files. A no to a push is one to that branch, whatever its
/// input and its commits are by now.
///
/// Once they write again it is asked about again, since they may have changed their mind.
pub(crate) fn was_just_refused(lines: &[Line], input_sha256: &str, question: &Question) -> bool {
    if let Some(facts) = push_in(question) {
        return push_was_just_refused(lines, facts);
    }
    since_the_user_wrote(lines).any(|answered| {
        answered.decision == Decision::Refused
            && answered.input_sha256 == input_sha256
            && is_the_same(answered.question, question)
    })
}

/// The answers that a person gave since they last wrote.
pub(crate) fn since_the_user_wrote(lines: &[Line]) -> impl Iterator<Item = Answered<'_>> {
    let is_written = |line: &Line| {
        matches!(
            line.entry,
            Entry::PromptStarted { .. } | Entry::UserMessage { .. }
        )
    };
    // They may have written while the question was open.
    let wrote = lines
        .iter()
        .rfind(|line| is_written(line))
        .map(|line| line.seq);
    answered_by_a_person(lines).filter(move |answered| Some(answered.seq) > wrote)
}

/// Whether two questions about the same input ask the same. Whether a copy's folder could be opened
/// instead changes with what runs meanwhile, and nothing about the copy.
fn is_the_same(one: &Question, other: &Question) -> bool {
    let about_a_copy = |question: &Question| match question {
        Question::ToolCall { findings, .. } => {
            matches!(**findings, [Finding::CopiesOut { .. }])
        }
        Question::Command { .. }
        | Question::Keys { .. }
        | Question::Hosts { .. }
        | Question::Folder { .. } => false,
    };
    one == other || about_a_copy(one) && about_a_copy(other)
}

#[cfg(test)]
pub(crate) mod tests {
    use jiff::Timestamp;

    use super::*;
    use crate::event::SessionChange;
    use crate::push::push_facts::tests::made_up_push;

    pub(crate) fn recorded(entries: Vec<Entry>) -> Vec<Line> {
        let entries = entries.into_iter().zip(0..);
        entries
            .map(|(entry, seq): (Entry, u64)| Line {
                seq,
                parent: seq.checked_sub(1),
                ts: Timestamp::UNIX_EPOCH,
                entry,
            })
            .collect()
    }

    fn hosts(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn call(finding: Finding) -> Question {
        Question::ToolCall {
            name: "docs_write".to_owned(),
            server: None,
            findings: vec![finding],
        }
    }

    pub(crate) fn answered(
        question: Question,
        decision: Decision,
        decided_by: DecidedBy,
    ) -> [Entry; 2] {
        [
            Entry::ApprovalRequested {
                call_id: "c".to_owned(),
                input_sha256: "a".repeat(64),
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

    fn written(text: &str) -> Entry {
        Entry::UserMessage {
            prompt: 1,
            text: text.to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        }
    }

    #[test]
    fn a_refused_host_is_kept_apart_on_every_port_and_in_any_letter_case() {
        let question = Question::Hosts {
            hosts: hosts(&["files.example:8443", "[2001:db8::1]"]),
        };
        let lines = recorded(
            answered(question, Decision::Refused, DecidedBy::Person)
                .into_iter()
                .chain([written("go on")])
                .collect(),
        );
        let wanted = hosts(&[
            "files.example",
            "new.example",
            "FILES.example.:80",
            "[2001:db8::1]:8080",
            "[2001:db8::2]",
        ]);
        assert_eq!(
            without_refused_hosts(&lines, wanted),
            (
                hosts(&["new.example", "[2001:db8::2]"]),
                hosts(&["files.example", "FILES.example.:80", "[2001:db8::1]:8080"])
            )
        );
    }

    #[test]
    fn a_yes_that_lets_a_server_have_a_credential_opens_it_again() {
        let server = "a.example:8443";
        let keys = || Question::Keys {
            names: vec!["SHOP_KEY".to_owned()],
            servers: [("SHOP_KEY".to_owned(), hosts(&[server]))].into(),
        };
        let no = || {
            answered(
                Question::Hosts {
                    hosts: hosts(&[server]),
                },
                Decision::Refused,
                DecidedBy::Person,
            )
        };
        let after = |answers: [[Entry; 2]; 2]| {
            let lines = recorded(answers.into_iter().flatten().collect());
            RefusedHosts::of(&lines).hold(server)
        };
        let said = |decision| answered(keys(), decision, DecidedBy::Person);
        assert!(!after([no(), said(Decision::Allowed)]));
        assert!(after([no(), said(Decision::Refused)]));
        assert!(after([said(Decision::Allowed), no()]));
        let lines = recorded(said(Decision::Refused).into());
        assert!(!RefusedHosts::of(&lines).hold(server));
    }

    #[test]
    fn the_last_answer_about_a_host_counts_and_only_a_persons() {
        let asked = || Question::Hosts {
            hosts: hosts(&["a.example"]),
        };
        let refused = |answers: &[(Decision, DecidedBy)]| {
            let entries = answers.iter();
            let entries = entries.flat_map(|&(said, by)| answered(asked(), said, by));
            let lines = recorded(entries.collect());
            without_refused_hosts(&lines, hosts(&["a.example"])).1
        };
        let no = (Decision::Refused, DecidedBy::Person);
        assert_eq!(refused(&[no]), ["a.example"]);
        assert_eq!(
            refused(&[no, (Decision::Allowed, DecidedBy::Person)]),
            hosts(&[])
        );
        assert_eq!(
            refused(&[(Decision::Refused, DecidedBy::Editor)]),
            ["a.example"]
        );
        for by in [
            DecidedBy::Unanswered,
            DecidedBy::Cancel,
            DecidedBy::RefuseSetting,
            DecidedBy::Reviewer,
        ] {
            assert_eq!(refused(&[(Decision::Refused, by)]), hosts(&[]), "{by:?}");
        }
    }

    #[test]
    fn a_folder_opened_beside_another_question_is_no_longer_kept_closed() {
        let folder = "/home/user/Desktop";
        let opens = |folder: &str| {
            Entry::SessionChanged(Box::new(SessionChange {
                opened_folder: Some(folder.to_owned()),
                ..SessionChange::default()
            }))
        };
        let no = || {
            let folder = folder.to_owned();
            answered(
                Question::Folder { folder },
                Decision::Refused,
                DecidedBy::Person,
            )
        };
        let is_closed =
            |entries: Vec<Entry>| was_kept_closed(&recorded(entries), "/home/user/Desktop");
        assert!(is_closed(no().into()));
        assert!(!is_closed(
            no().into_iter().chain([opens(folder)]).collect()
        ));
        let other = opens("/home/user/Documents");
        assert!(is_closed(no().into_iter().chain([other]).collect()));
        assert!(is_closed([opens(folder)].into_iter().chain(no()).collect()));
    }

    #[test]
    fn a_refused_call_is_the_same_until_the_user_writes_or_anything_of_it_changes() {
        let asked = || call(Finding::ToolAsks);
        let no = || answered(asked(), Decision::Refused, DecidedBy::Person);
        let same = "a".repeat(64);
        let lines = recorded(no().into());
        assert!(was_just_refused(&lines, &same, &asked()));
        assert!(!was_just_refused(&lines, &"b".repeat(64), &asked()));
        assert!(!was_just_refused(
            &lines,
            &same,
            &call(Finding::ToolAsksAfterOutsideText)
        ));

        let allowed = answered(asked(), Decision::Allowed, DecidedBy::Person);
        assert!(!was_just_refused(
            &recorded(allowed.into()),
            &same,
            &asked()
        ));

        let wrote = no().into_iter().chain([written("do it after all")]);
        assert!(!was_just_refused(
            &recorded(wrote.collect()),
            &same,
            &asked()
        ));
        let [question, answer] = no();
        let wrote_meanwhile = vec![question, written("keep it short"), answer];
        assert!(was_just_refused(
            &recorded(wrote_meanwhile),
            &same,
            &asked()
        ));
        let wrote_before = [written("tidy up")].into_iter().chain(no());
        assert!(was_just_refused(
            &recorded(wrote_before.collect()),
            &same,
            &asked()
        ));
    }

    #[test]
    fn a_refused_copy_is_the_same_whether_or_not_its_folder_could_be_opened_instead() {
        let copy = |opens: Option<&str>| {
            call(Finding::CopiesOut {
                opens: opens.map(str::to_owned),
            })
        };
        let no = answered(
            copy(Some("/home/user/Desktop")),
            Decision::Refused,
            DecidedBy::Person,
        );
        let lines = recorded(no.into());
        let same = "a".repeat(64);
        assert!(was_just_refused(&lines, &same, &copy(None)));
        assert!(!was_just_refused(&lines, &"b".repeat(64), &copy(None)));
        assert!(!was_just_refused(&lines, &same, &call(Finding::ToolAsks)));
    }

    #[test]
    fn a_refused_push_is_the_same_whatever_its_commits_are_by_now() {
        let push = |facts: PushFacts| call(Finding::Pushes(Box::new(facts)));
        let no = answered(push(made_up_push()), Decision::Refused, DecidedBy::Person);
        let lines = recorded(no.into());
        let same = "a".repeat(64);
        let later = PushFacts {
            commit: "3".repeat(40),
            commits: 2,
            ..made_up_push()
        };
        let elsewhere = PushFacts {
            repository: "acme/site".to_owned(),
            ..made_up_push()
        };
        assert!(was_just_refused(&lines, &same, &push(later)));
        // The model wrote out what it had left out before.
        let other_input = "b".repeat(64);
        assert!(was_just_refused(
            &lines,
            &other_input,
            &push(made_up_push())
        ));
        assert!(!was_just_refused(&lines, &same, &push(elsewhere)));
    }
}
