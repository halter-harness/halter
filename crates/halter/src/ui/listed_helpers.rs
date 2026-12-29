//! The helpers of the session on screen, as far as its lines say.

use std::collections::HashMap;

use halter_core::event::{Entry, Line, Totals};
use halter_core::helper_run::{HelperOutcome, HelperRole};
use halter_core::model::Block;

/// A helper that the session has started.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ListedHelper {
    pub(crate) number: u32,
    pub(crate) role: HelperRole,
    /// The model, by the name in its profile.
    pub(crate) model: String,
    /// What the session's model asked it, or none for one that no call asked for.
    pub(crate) question: Option<String>,
    /// How it ended, or none while it runs.
    pub(crate) end: Option<HelperEnd>,
}

/// How a helper ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HelperEnd {
    /// The `seq` of the line that says so.
    pub(crate) seq: u64,
    pub(crate) outcome: HelperOutcome,
    /// What its model calls used, all of them together.
    pub(crate) used: Totals,
}

/// What the screen calls a helper of `role`.
pub(crate) fn role_name(role: HelperRole) -> &'static str {
    match role {
        HelperRole::Inspector => "inspector",
        HelperRole::Explorer => "explorer",
        HelperRole::Advisor => "advisor",
    }
}

/// Every helper that the session has started, in the order of their numbers, those of the branches
/// that a rewind left too.
pub(crate) fn listed_helpers(lines: &[Line]) -> Vec<ListedHelper> {
    let mut helpers: Vec<ListedHelper> = Vec::new();
    // A provider can use an id again on a later turn, so the newest call of an id counts.
    let mut questions: HashMap<&str, &str> = HashMap::new();
    for line in lines {
        match &line.entry {
            // The line about a call's start can come after its helper has ended, when several run side
            // by side. The reply always comes first.
            Entry::AssistantMessage { blocks, .. } => {
                questions.extend(blocks.iter().filter_map(asked_in));
            }
            Entry::HelperStarted {
                helper,
                role,
                model,
                call_id,
                ..
            } => {
                let asked = call_id.as_deref().and_then(|id| questions.get(id));
                helpers.push(ListedHelper {
                    number: *helper,
                    role: *role,
                    model: model.clone(),
                    question: asked.map(|question| (*question).to_owned()),
                    end: None,
                });
            }
            Entry::HelperEnded {
                helper,
                outcome,
                used,
                ..
            } => {
                if let Some(ended) = helpers.iter_mut().find(|listed| listed.number == *helper) {
                    ended.end = Some(HelperEnd {
                        seq: line.seq,
                        outcome: outcome.clone(),
                        used: *used,
                    });
                }
            }
            _ => {}
        }
    }
    helpers
}

/// The roles of the helpers that run, one for each.
pub(crate) fn running_helpers(lines: &[Line]) -> Vec<HelperRole> {
    let running = listed_helpers(lines).into_iter();
    running
        .filter(|helper| helper.end.is_none())
        .map(|helper| helper.role)
        .collect()
}

/// The id of the call in `block`, and the question in it.
fn asked_in(block: &Block) -> Option<(&str, &str)> {
    let Block::ToolCall { id, input, .. } = block else {
        return None;
    };
    Some((id, input.get("question")?.as_str()?))
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::event::EndReason;

    use super::*;

    /// A session with an explorer, two inspectors, the second one out of turns, and an advisor that
    /// Halter was stopped under.
    pub(crate) fn a_record_with_helpers() -> Vec<Line> {
        let record = include_str!("../../../halter-core/tests/fixtures/helper_record.jsonl");
        let lines = record.lines();
        lines
            .map(|text| serde_json::from_str(text).expect("the fixture is valid"))
            .collect()
    }

    #[test]
    fn a_helper_is_listed_with_its_question_and_what_it_used() {
        let lines = a_record_with_helpers();
        let first_end = |line: &Line| matches!(line.entry, Entry::HelperEnded { helper: 1, .. });
        let end = lines.iter().position(first_end).unwrap();

        let running = &listed_helpers(&lines[..end])[0];
        assert_eq!(running.end, None);

        let helpers = listed_helpers(&lines);
        let first = &helpers[0];
        assert_eq!(first.number, 1);
        assert_eq!(first.role, HelperRole::Explorer);
        assert_eq!(first.model, "example-model-1");
        let question = "Which functions of src/dates.py take two dates?";
        assert_eq!(first.question.as_deref(), Some(question));
        let ended = first.end.as_ref().unwrap();
        assert_eq!(ended.seq, lines[end].seq);
        assert_eq!(ended.used.turns, 3);
        let completed = HelperOutcome::Ended {
            end: EndReason::Completed,
        };
        assert_eq!(ended.outcome, completed);
        let of_no_call = &helpers[1];
        assert_eq!(of_no_call.role, HelperRole::Inspector);
        assert_eq!(of_no_call.question, None);
        let last = helpers.last().unwrap().end.as_ref().unwrap();
        assert_eq!(last.outcome, HelperOutcome::CutOff);
    }

    #[test]
    fn helpers_asked_in_one_reply_each_have_their_own_question() {
        let mut lines = a_record_with_helpers();
        let started = |line: &Line| matches!(line.entry, Entry::HelperStarted { helper: 1, .. });
        let start = lines.iter().position(started).unwrap();
        let mut second = lines[start].clone();
        if let Entry::HelperStarted {
            helper, call_id, ..
        } = &mut second.entry
        {
            (*helper, *call_id) = (2, Some("call-of-the-second".to_owned()));
        }
        lines.truncate(start + 1);
        lines.push(second);
        let replies = lines.iter_mut().rev();
        let blocks = replies.filter_map(|line| match &mut line.entry {
            Entry::AssistantMessage { blocks, .. } => Some(blocks),
            _ => None,
        });
        blocks.take(1).for_each(|blocks| {
            blocks.push(Block::ToolCall {
                id: "call-of-the-second".to_owned(),
                name: "explore".to_owned(),
                input: serde_json::json!({"question": "Where is the time zone set?"}),
            });
        });

        let helpers = listed_helpers(&lines);

        let questions: Vec<Option<&str>> = helpers
            .iter()
            .map(|helper| helper.question.as_deref())
            .collect();
        let first = "Which functions of src/dates.py take two dates?";
        assert_eq!(
            questions,
            [Some(first), Some("Where is the time zone set?")]
        );
    }
}
