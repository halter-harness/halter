//! What has to be asked about a call to an MCP server's tool before it is made.

use jiff::Timestamp;
use serde_json::Value;

use crate::approval::Finding;
use crate::event::{Entry, Line, ToolStatus};
use crate::tool_word::ToolWord;

/// Why a call to the tool `name` with `input` needs an answer in the session of `lines`, where
/// the user's word on the tool is `word`. Empty when it needs none.
///
/// Every line counts, also those on a branch a rewind left: text that was read there may have
/// ended up in a file, and a call that was sent there stays sent.
pub(crate) fn tool_findings(
    word: ToolWord,
    name: &str,
    input: &Value,
    lines: &[Line],
) -> Vec<Finding> {
    let from_the_word = match word {
        // What changes nothing can be done twice. A tool that is off never gets this far.
        ToolWord::Read | ToolWord::Off => return Vec::new(),
        ToolWord::Ask => Some(Finding::ToolAsks),
        ToolWord::Free => has_outside_text(lines).then_some(Finding::ToolAsksAfterOutsideText),
    };
    let repeats = unanswered_since(name, input, lines)
        .map(|started_at| Finding::RepeatsUnanswered { started_at });
    from_the_word.into_iter().chain(repeats).collect()
}

/// Whether the session has read text that a stranger can have written: from a website, from an MCP
/// server, or in a picture or a PDF.
pub fn has_outside_text(lines: &[Line]) -> bool {
    lines.iter().any(|line| {
        match &line.entry {
            Entry::ToolCallFinished { outside_text, .. }
            | Entry::HelperEnded { outside_text, .. } => *outside_text,
            // A stranger can have written what a picture or a PDF says.
            Entry::PromptStarted { attached, .. } | Entry::UserMessage { attached, .. } => {
                !attached.is_empty()
            }
            _ => false,
        }
    })
}

/// Whether a call to an MCP server that ended with `status` after `duration_ms` never left
/// Halter, such as when the server could not be started.
pub(crate) fn never_sent(status: ToolStatus, duration_ms: Option<u64>) -> bool {
    matches!(status, ToolStatus::Failed | ToolStatus::Cancelled) && duration_ms.is_none()
}

/// When the last call to `name` with the same `input` started, if it was sent and got no answer.
/// One that was sent again since then settles it, since the user was asked before that.
fn unanswered_since(name: &str, input: &Value, lines: &[Line]) -> Option<Timestamp> {
    let mut last = None;
    // Calls run one at a time, so a result is that of the call started last.
    let mut running = None;
    for line in lines {
        match &line.entry {
            Entry::ToolCallStarted {
                name: called,
                input: given,
                ..
            } => running = (called == name && **given == *input).then_some(line.ts),
            Entry::ToolCallFinished {
                status,
                duration_ms,
                ..
            } => {
                let sent = running
                    .take()
                    .filter(|_| !never_sent(*status, *duration_ms));
                last = sent.map(|at| (at, *status)).or(last);
            }
            _ => {}
        }
    }
    last.and_then(|(started_at, status)| (status == ToolStatus::Unknown).then_some(started_at))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const CREATE: &str = "github__create_issue";

    fn issue() -> Value {
        json!({"repo": "acme/shop", "title": "Uploader retries forever"})
    }

    fn started(input: &Value) -> Entry {
        Entry::ToolCallStarted {
            call_id: "call_1".to_owned(),
            name: CREATE.to_owned(),
            input: Box::new(input.clone()),
            before_sha256: None,
            after_sha256: None,
            workspace_before: None,
            server: None,
            cannot_write_workspace: true,
            settled_by: None,
        }
    }

    fn finished(status: ToolStatus) -> Entry {
        crate::session::finished("call_1".to_owned(), status, String::new())
    }

    fn read_outside_text() -> Entry {
        let mut entry = finished(ToolStatus::Completed);
        if let Entry::ToolCallFinished { outside_text, .. } = &mut entry {
            *outside_text = true;
        }
        entry
    }

    /// The entries as lines, one second apart from the start of the clock.
    fn lines(entries: Vec<Entry>) -> Vec<Line> {
        (0_i32..)
            .zip(entries)
            .map(|(seconds, entry)| Line {
                seq: seconds.unsigned_abs().into(),
                parent: None,
                ts: at(seconds),
                entry,
            })
            .collect()
    }

    fn at(seconds: i32) -> Timestamp {
        Timestamp::constant(seconds.into(), 0)
    }

    fn found(word: ToolWord, entries: Vec<Entry>) -> Vec<Finding> {
        tool_findings(word, CREATE, &issue(), &lines(entries))
    }

    #[test]
    fn a_tool_marked_ask_always_asks_and_one_marked_read_never_does() {
        assert_eq!(found(ToolWord::Ask, Vec::new()), [Finding::ToolAsks]);
        let sent = || {
            vec![
                read_outside_text(),
                started(&issue()),
                finished(ToolStatus::Unknown),
            ]
        };
        assert_eq!(found(ToolWord::Read, sent()), []);
        assert_eq!(
            found(ToolWord::Ask, sent()),
            [
                Finding::ToolAsks,
                Finding::RepeatsUnanswered { started_at: at(1) }
            ]
        );
    }

    #[test]
    fn a_free_tool_asks_once_the_session_has_read_text_from_outside() {
        let quiet = vec![started(&json!({})), finished(ToolStatus::Completed)];
        assert_eq!(found(ToolWord::Free, quiet), []);
        assert_eq!(
            found(ToolWord::Free, vec![read_outside_text()]),
            [Finding::ToolAsksAfterOutsideText]
        );
        let helper = |outside_text| Entry::HelperEnded {
            helper: 1,
            outcome: crate::helper_run::HelperOutcome::CutOff,
            used: crate::totals::session_totals(&[]),
            outside_text,
            network: None,
        };
        assert_eq!(found(ToolWord::Free, vec![helper(false)]), []);
        assert_eq!(
            found(ToolWord::Free, vec![helper(true)]),
            [Finding::ToolAsksAfterOutsideText]
        );
        let bill = || crate::message_file::MessageFile {
            path: "bill.pdf".to_owned(),
            bytes: 9,
            sha256: "a".repeat(64),
            original: None,
            kind: crate::message_file::MessageFileKind::Pdf {
                pages: 1,
                text_file: None,
            },
        };
        for (attached, asks) in [(Vec::new(), false), (vec![bill()], true)] {
            let text = "Pay it.".to_owned();
            let first = Entry::PromptStarted {
                prompt: 1,
                text: text.clone(),
                attached: attached.clone(),
                pasted: Vec::new(),
            };
            let later = Entry::UserMessage {
                prompt: 1,
                text,
                attached,
                pasted: Vec::new(),
            };
            for message in [first, later] {
                assert_eq!(!found(ToolWord::Free, vec![message]).is_empty(), asks);
            }
        }
    }

    #[test]
    fn only_the_same_call_with_no_answer_since_is_a_repeat() {
        let repeats = |entries| !found(ToolWord::Free, entries).is_empty();
        let unknown = || finished(ToolStatus::Unknown);
        assert!(repeats(vec![started(&issue()), unknown()]));

        let mut other = issue();
        other["title"] = json!("Another title");
        assert!(!repeats(vec![started(&other), unknown()]));
        // The same call with its arguments in another order.
        let turned = json!({"title": "Uploader retries forever", "repo": "acme/shop"});
        assert!(repeats(vec![started(&turned), unknown()]));

        assert!(!repeats(vec![
            started(&issue()),
            finished(ToolStatus::Completed),
            started(&other),
            unknown(),
        ]));
        assert!(!repeats(vec![
            started(&issue()),
            unknown(),
            started(&issue()),
            finished(ToolStatus::Completed),
        ]));
        // A second one that never left Halter settles nothing.
        assert!(repeats(vec![
            started(&issue()),
            unknown(),
            started(&issue()),
            finished(ToolStatus::Failed),
        ]));
        let mut answered = finished(ToolStatus::Failed);
        if let Entry::ToolCallFinished { duration_ms, .. } = &mut answered {
            *duration_ms = Some(40);
        }
        assert!(!repeats(vec![
            started(&issue()),
            unknown(),
            started(&issue()),
            answered,
        ]));
        assert!(!repeats(vec![started(&issue())]));
    }
}
