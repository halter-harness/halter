//! The user's words that already backed an action that can't be undone, so that one request never
//! backs two of them.

use std::collections::{BTreeMap, BTreeSet};

use crate::approval::{DecidedBy, Decision, Effect, Finding, Question, ReviewAnswer};
use crate::event::{Entry, Line};
use crate::judgement::WhatItDoes;
use crate::review_reply::{around_quote, fold};
use crate::reviewer::asking_words;

/// Whether a command stopped for `findings` does something that nothing brings back.
fn cannot_be_undone(findings: &[Finding]) -> bool {
    !effects(findings).is_empty()
}

/// What a command stopped for `findings` does that nothing brings back.
fn effects(findings: &[Finding]) -> Vec<Effect> {
    let effects = findings.iter().filter_map(|finding| match finding {
        Finding::Listed { effect, .. } => Some(*effect),
        Finding::Pushes(facts) if facts.erases.is_some() => Some(Effect::RemoteHistoryRewrite),
        _ => None,
    });
    effects.collect()
}

fn cannot_be_read(findings: &[Finding]) -> bool {
    let unreadable = |finding: &Finding| matches!(finding, Finding::Unreadable { .. });
    findings.iter().any(unreadable)
}

/// Whether commands stopped for the one and for the other can do the same kind of thing that nothing
/// brings back. One that can't be read may do any of them. Two that can't be read don't count as the
/// same, or every such command would need a request of its own.
fn may_do_the_same(one: &[Finding], other: &[Finding]) -> bool {
    let others = effects(other);
    effects(one).iter().any(|effect| others.contains(effect))
        || (cannot_be_undone(one) && cannot_be_read(other))
        || (cannot_be_read(one) && cannot_be_undone(other))
}

/// The user's words that can still ask for a command stopped for `findings`: each message without
/// what earlier commands that nothing brings back have used of it.
///
/// - An allow of the reviewer uses the words that it quotes. For another command that may do the same
///   kind of thing, such as a second forced push, it uses the whole message, since Halter can't tell
///   which other words of it are about the same request.
/// - A yes of the user names no words, so it uses every message before it for commands of that kind.
///   What only the reviewer said can't be undone is a kind of its own.
///
/// A message the user sent again counts again. What was allowed on a branch that a rewind left has
/// used its words too, since going back doesn't bring back what the command changed elsewhere.
pub(crate) fn words_left(lines: &[Line], findings: &[Finding]) -> Vec<String> {
    let mut left = asked_in(lines, findings);
    let mut parts = BTreeMap::new();
    let mut question: &[Finding] = &[];
    let mut judged_final = false;
    let has_no_known_effect = effects(findings).is_empty();
    for (at, line) in lines.iter().enumerate() {
        match &line.entry {
            Entry::ApprovalRequested { .. } => judged_final = false,
            Entry::ApprovalReviewed { judgement, .. } => {
                judged_final =
                    judgement.is_some_and(|judged| judged.does == WhatItDoes::CannotBeUndone);
            }
            _ => {}
        }
        // Whether a yes to the last question uses the whole message up for a command such as this one.
        let uses_all = may_do_the_same(question, findings)
            || (judged_final && !cannot_be_undone(question) && has_no_known_effect);
        match &line.entry {
            Entry::ApprovalRequested {
                question: Question::Command { findings, .. } | Question::ToolCall { findings, .. },
                ..
            } => question = findings,
            // A yes to one of these is none to the command before it.
            Entry::ApprovalRequested {
                question: Question::Keys { .. } | Question::Hosts { .. } | Question::Folder { .. },
                ..
            } => question = &[],
            Entry::ApprovalReviewed {
                answer: ReviewAnswer::Allow,
                quotes,
                ..
            } if cannot_be_undone(question) || judged_final || uses_all => {
                let asked = asked_in(&lines[..at], question);
                let could_ask: BTreeSet<u64> = asked.keys().copied().collect();
                for (seq, words) in asked {
                    parts.entry(seq).or_insert(words);
                }
                let mut quoted = Vec::new();
                for quote in quotes {
                    let asked = parts.iter_mut().filter(|(seq, _)| could_ask.contains(seq));
                    quoted.extend(take_out(asked, quote));
                }
                if uses_all {
                    parts.extend(quoted.into_iter().map(|seq| (seq, Vec::new())));
                }
            }
            Entry::ApprovalDecided {
                decision: Decision::Allowed,
                decided_by,
                ..
            } if *decided_by != DecidedBy::Reviewer && uses_all => {
                let before = asked_in(&lines[..at], question);
                parts.extend(before.into_keys().map(|seq| (seq, Vec::new())));
            }
            _ => {}
        }
    }
    for (seq, words) in &mut left {
        if let Some(rest) = parts.remove(seq) {
            *words = rest;
        }
    }
    left.into_values().flatten().collect()
}

/// The user's words in `lines` that can ask for a command stopped for `findings`, folded, by the
/// number of their line.
fn asked_in(lines: &[Line], findings: &[Finding]) -> BTreeMap<u64, Vec<String>> {
    asking_words(lines, findings)
        .into_iter()
        .map(|(seq, words)| (seq, vec![fold(&words)]))
        .collect()
}

/// Takes `quote` out of the first of the `messages` that still holds it, and returns the number of its
/// line.
fn take_out<'a>(
    messages: impl Iterator<Item = (&'a u64, &'a mut Vec<String>)>,
    quote: &str,
) -> Option<u64> {
    for (seq, parts) in messages {
        let found = parts
            .iter()
            .enumerate()
            .find_map(|(at, part)| Some((at, around_quote(part, quote)?)));
        if let Some((at, (before, after))) = found {
            parts.splice(at..=at, [before, after]);
            return Some(*seq);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::{NoAnswerReason, UnreadableReason};
    use crate::judgement::{AskedFor, Judgement};
    use crate::model::Usage;
    use crate::push::push_facts::tests::made_up_push;
    use crate::push::push_facts::{Erased, PushFacts};

    fn force_push() -> Vec<Finding> {
        vec![Finding::Listed {
            effect: Effect::RemoteHistoryRewrite,
            words: vec!["git".to_owned(), "push".to_owned(), "--force".to_owned()],
        }]
    }

    fn said(text: &str) -> Entry {
        Entry::PromptStarted {
            prompt: 1,
            text: text.to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        }
    }

    /// A question about `findings` that the reviewer allowed with `quote`.
    fn allowed(findings: Vec<Finding>, quote: &str) -> [Entry; 2] {
        reviewed(findings, ReviewAnswer::Allow, quote)
    }

    fn reviewed(findings: Vec<Finding>, answer: ReviewAnswer, quote: &str) -> [Entry; 2] {
        [
            Entry::ApprovalRequested {
                call_id: "call_1".to_owned(),
                input_sha256: "0".repeat(64),
                question: Question::Command {
                    findings,
                    script_files: Vec::new(),
                    changed_beside: Vec::new(),
                    more_changed_beside: 0,
                    runs_unshown_code: false,
                },
            },
            Entry::ApprovalReviewed {
                call_id: "call_1".to_owned(),
                profile: "/home/example/.halter/reviewer.toml".to_owned(),
                model: "example-reviewer-1".to_owned(),
                answer,
                judgement: None,
                quotes: vec![quote.to_owned()],
                usage: Usage::default(),
                cost_usd: None,
                took_ms: 0,
            },
        ]
    }

    fn record(entries: impl IntoIterator<Item = Entry>) -> Vec<Line> {
        let numbered = entries.into_iter().zip(0..);
        numbered
            .map(|(entry, seq): (Entry, u64)| Line {
                seq,
                parent: seq.checked_sub(1),
                ts: "2027-01-10T09:00:00Z".parse().unwrap(),
                entry,
            })
            .collect()
    }

    fn teardown() -> Vec<Finding> {
        vec![Finding::Listed {
            effect: Effect::InfrastructureTeardown,
            words: vec!["terraform".to_owned(), "destroy".to_owned()],
        }]
    }

    fn unreadable() -> Vec<Finding> {
        vec![Finding::Unreadable {
            reason: UnreadableReason::WordNotLiteral,
        }]
    }

    #[test]
    fn a_command_that_can_t_be_read_uses_words_up_only_for_what_can_t_be_undone() {
        let text = "force push feature-x";
        let [asked, answer] = allowed(unreadable(), text);
        let lines = record([said(text), asked, answer]);
        assert_eq!(words_left(&lines, &force_push()), [""; 0]);
        assert_eq!(words_left(&lines, &unreadable()), [text]);
    }

    /// The answer `decision` that `decided_by` gave to the question before it.
    fn decided(decision: Decision, decided_by: DecidedBy) -> Entry {
        Entry::ApprovalDecided {
            call_id: "call_1".to_owned(),
            decision,
            decided_by,
            waited_ms: 0,
            editor: None,
        }
    }

    #[test]
    fn a_yes_to_a_credential_uses_up_no_words_of_the_command_refused_before_it() {
        let text = "force push feature-x";
        let [asked, answer] = reviewed(force_push(), ReviewAnswer::Deny, text);
        let about_the_key = Entry::ApprovalRequested {
            call_id: "call_1".to_owned(),
            input_sha256: "0".repeat(64),
            question: Question::Keys {
                names: vec!["EX_KEY".to_owned()],
            },
        };
        let yes = decided(Decision::Allowed, DecidedBy::Person);
        let lines = record([said(text), asked, answer, about_the_key, yes]);
        assert_eq!(words_left(&lines, &force_push()), [text]);
    }

    #[test]
    fn a_push_with_halters_tool_uses_up_the_words_for_a_forced_push_and_a_host_uses_none() {
        let text = "force push feature-x";
        let facts = PushFacts {
            erases: Some(Erased {
                commits: 1,
                titles: Vec::new(),
                others: Vec::new(),
                without_author: 0,
            }),
            ..made_up_push()
        };
        let by_the_tool = vec![Finding::Pushes(Box::new(facts))];
        let left_after = |question| {
            let [mut asked, answer] = allowed(by_the_tool.clone(), text);
            if let Entry::ApprovalRequested {
                question: about, ..
            } = &mut asked
            {
                *about = question;
            }
            let lines = record([said(text), asked, answer]);
            [&force_push(), &by_the_tool].map(|findings| words_left(&lines, findings))
        };
        let push = Question::ToolCall {
            name: "push".to_owned(),
            server: None,
            findings: by_the_tool.clone(),
        };
        assert_eq!(left_after(push), [[""; 0], [""; 0]]);
        let hosts = Question::Hosts {
            hosts: vec!["example.org".to_owned()],
        };
        assert_eq!(left_after(hosts), [[text], [text]]);
        let erases_nothing = Question::ToolCall {
            name: "push".to_owned(),
            server: None,
            findings: vec![Finding::Pushes(Box::new(made_up_push()))],
        };
        assert_eq!(left_after(erases_nothing), [[text], [text]]);
    }

    #[test]
    fn an_allow_uses_up_the_message_for_the_same_kind_and_the_quote_for_every_other() {
        let [asked, answer] = allowed(force_push(), "\"Force push feature-x\"");
        let text = "Force  push feature-x, so overwrite its history. Then destroy the test stack.";
        let lines = record([said(text), asked, answer, said("go on")]);
        assert_eq!(words_left(&lines, &force_push()), ["go on"]);
        assert_eq!(
            words_left(&lines, &teardown()),
            [
                "",
                ", so overwrite its history. then destroy the test stack.",
                "go on"
            ]
        );
        // It may be another forced push that is spelled so that Halter can't tell.
        assert_eq!(words_left(&lines, &unreadable()), ["go on"]);
    }

    #[test]
    fn a_yes_of_the_user_uses_up_what_they_said_before_it_for_the_same_kind() {
        let text = "force push feature-x";
        let after = |decision, decided_by| {
            let [asked, _] = allowed(force_push(), text);
            let answer = decided(decision, decided_by);
            record([said(text), asked, answer, said("and the docs")])
        };
        for by in [DecidedBy::Person, DecidedBy::ResumeFlag] {
            let lines = after(Decision::Allowed, by);
            assert_eq!(
                words_left(&lines, &force_push()),
                ["and the docs"],
                "{by:?}"
            );
            assert_eq!(words_left(&lines, &teardown()), [text, "and the docs"]);
        }
        let refused = after(Decision::Refused, DecidedBy::Person);
        assert_eq!(words_left(&refused, &force_push()), [text, "and the docs"]);
    }

    #[test]
    fn a_yes_to_a_host_uses_up_no_words_for_the_command_refused_before_it() {
        let text = "force push feature-x";
        let [asked, refused] = reviewed(force_push(), ReviewAnswer::Deny, text);
        let about_a_host = Entry::ApprovalRequested {
            call_id: "call_1".to_owned(),
            input_sha256: "0".repeat(64),
            question: Question::Hosts {
                hosts: vec!["example.org".to_owned()],
            },
        };
        let yes = decided(Decision::Allowed, DecidedBy::Person);
        let lines = record([said(text), asked, refused, about_a_host, yes]);
        assert_eq!(words_left(&lines, &force_push()), [text]);
    }

    #[test]
    fn a_yes_to_what_only_the_reviewer_calls_final_uses_up_the_words_for_such_commands() {
        let text = "delete the pod api-1";
        let left_after = |does| {
            let [asked, mut review] = reviewed(vec![Finding::ToolAsks], ReviewAnswer::AsksUser, "");
            let Entry::ApprovalReviewed { judgement, .. } = &mut review else {
                unreachable!("the second entry is the review");
            };
            *judgement = Some(Judgement {
                does,
                asked: AskedFor::InGeneral,
            });
            let yes = decided(Decision::Allowed, DecidedBy::Person);
            let lines = record([said(text), asked, review, yes, said("go on")]);
            [&[Finding::ToolAsks][..], &force_push()].map(|findings| words_left(&lines, findings))
        };
        assert_eq!(
            left_after(WhatItDoes::CannotBeUndone),
            [vec!["go on"], vec![text, "go on"]]
        );
        let unused = [vec![text, "go on"], vec![text, "go on"]];
        assert_eq!(left_after(WhatItDoes::CanBePutBack), unused);
    }

    #[test]
    fn what_the_reviewer_called_final_says_nothing_about_the_next_command() {
        let text = "delete the pod api-1";
        let [asked, mut review] = reviewed(vec![Finding::ToolAsks], ReviewAnswer::AsksUser, "");
        let Entry::ApprovalReviewed { judgement, .. } = &mut review else {
            unreachable!("the second entry is the review");
        };
        *judgement = Some(Judgement {
            does: WhatItDoes::CannotBeUndone,
            asked: AskedFor::InGeneral,
        });
        let no = decided(Decision::Refused, DecidedBy::Person);
        let yes = decided(Decision::Allowed, DecidedBy::Person);
        let lines = record([said(text), asked.clone(), review, no, asked, yes]);
        assert_eq!(words_left(&lines, &[Finding::ToolAsks]), [text]);
    }

    #[test]
    fn an_allow_of_what_only_the_reviewer_calls_final_uses_up_the_whole_message_for_such_commands()
    {
        let text = "delete the pod api-1 and look at the logs";
        let [asked, mut review] = allowed(vec![Finding::ToolAsks], "delete the pod");
        let Entry::ApprovalReviewed { judgement, .. } = &mut review else {
            unreachable!("the second entry is the review");
        };
        *judgement = Some(Judgement {
            does: WhatItDoes::CannotBeUndone,
            asked: AskedFor::This,
        });
        let lines = record([said(text), asked, review, said("go on")]);
        assert_eq!(words_left(&lines, &[Finding::ToolAsks]), ["go on"]);
        assert_eq!(
            words_left(&lines, &force_push()),
            ["", " api-1 and look at the logs", "go on"]
        );
    }

    #[test]
    fn words_that_the_user_sends_again_count_again() {
        let again = "force push feature-x";
        let mut entries = vec![said(again), said(again)];
        entries.extend(allowed(force_push(), again));
        assert_eq!(words_left(&record(entries.clone()), &force_push()), [again]);
        entries.extend(allowed(force_push(), again));
        assert_eq!(words_left(&record(entries), &force_push()), [""; 0]);
    }

    #[test]
    fn an_allow_never_uses_up_words_that_came_after_it() {
        let again = "force push feature-x";
        let mut entries = vec![said(again)];
        entries.extend(allowed(force_push(), again));
        entries.extend(allowed(force_push(), again));
        entries.push(said(again));
        assert_eq!(words_left(&record(entries), &force_push()), [again]);
    }

    #[test]
    fn only_an_allow_of_what_can_t_be_undone_uses_words_up() {
        let text = "force push feature-x";
        let grant = Finding::Grant {
            name: "EXAMPLE_TOKEN".to_owned(),
        };
        let no_answer = ReviewAnswer::None {
            reason: NoAnswerReason::QuoteUsedBefore,
        };
        for [asked, answer] in [
            allowed(vec![grant], text),
            reviewed(force_push(), ReviewAnswer::Deny, text),
            reviewed(force_push(), no_answer, text),
        ] {
            let lines = record([said(text), asked, answer]);
            assert_eq!(words_left(&lines, &force_push()), [text]);
        }
    }

    #[test]
    fn a_rewind_gives_no_used_words_back() {
        let text = "force push feature-x";
        let [asked, answer] = allowed(force_push(), text);
        let mut lines = record([said(text), asked, answer, said("go on with the docs")]);
        // The last message follows the first one, so the allow is on a branch that was left.
        lines[3].parent = Some(0);
        assert_eq!(words_left(&lines, &force_push()), ["go on with the docs"]);
    }
}
