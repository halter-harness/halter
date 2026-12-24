//! The notes that the model writes for itself before older turns leave its view.

use crate::active_path::active_path;
use crate::cut_text::both_ends;
use crate::digest::DigestNotes;
use crate::event::{Entry, Line, NotesFailure};
use crate::model::{Block, Message, ModelReply, StopReason};
use crate::request_estimate::BYTES_PER_TOKEN;
use crate::tool_findings::has_outside_text;

/// What the model is asked, with `{words}` for how many words it may write.
pub(crate) const NOTES_REQUEST: &str = include_str!("prompt/handover_notes.md");

/// What comes below it when the user said what to keep, with `{words}` for what they wrote.
pub(crate) const KEEP_REQUEST: &str = "\nThe user asks you to keep this above all:\n{words}\n";

/// The notes take one part in this many of the session's limit.
const NOTES_PART: u64 = 50;

/// The most tokens of notes.
const MOST_NOTES_TOKENS: u64 = 2_000;

/// How many tokens the notes may take in a session that is kept under `limit` tokens.
fn most_tokens(limit: u64) -> u64 {
    (limit / NOTES_PART).min(MOST_NOTES_TOKENS)
}

/// The message that asks for the notes, with what the user asks to `keep` in them. It goes at the end
/// of the conversation as it stands, so that the provider has nearly all of the request in its cache.
pub(crate) fn notes_request(limit: u64, keep: Option<&str>) -> Message {
    // Three words of English take about four tokens.
    let words = most_tokens(limit) * 3 / 4;
    let mut text = NOTES_REQUEST.replace("{words}", &words.to_string());
    if let Some(keep) = keep {
        text.push_str(&KEEP_REQUEST.replace("{words}", keep));
    }
    Message::User {
        text,
        pictures: Vec::new(),
    }
}

/// The notes in `reply`, cut to the room they have, or why there are none. A reply that reached the
/// output limit still holds the notes up to there. A tool call in it isn't run.
pub(crate) fn notes_in(reply: &ModelReply, limit: u64) -> Result<String, NotesFailure> {
    match reply.stop {
        StopReason::EndTurn | StopReason::ToolUse | StopReason::OutputLimit => {}
        StopReason::ContextFull | StopReason::Refused => return Err(NotesFailure::NoText),
    }
    let texts = reply.blocks.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.trim()),
        Block::ToolCall { .. } | Block::MalformedToolCall { .. } => None,
    });
    let text = texts
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    if text.is_empty() {
        return Err(NotesFailure::NoText);
    }
    let most = usize::try_from(most_tokens(limit) * BYTES_PER_TOKEN).unwrap_or(usize::MAX);
    Ok(both_ends(&text, most, ""))
}

/// Whether the session of `lines` has notes that the next compaction can use. When the user said what
/// to `keep`, only notes that were written with those words do.
pub(crate) fn has_waiting_notes(lines: &[Line], keep: Option<&str>) -> bool {
    let asked = active_path(lines)
        .iter()
        .rev()
        .find_map(|line| match &line.entry {
            Entry::NotesWritten {
                text,
                asked_to_keep,
                ..
            } if !text.is_empty() => Some(asked_to_keep.as_deref()),
            _ => None,
        });
    waiting_notes(lines).is_some() && (keep.is_none() || asked == Some(keep))
}

/// The notes that no compaction of the session of `lines` holds yet, or none. Notes that the model
/// has replied after are out of date and don't count.
pub(crate) fn waiting_notes(lines: &[Line]) -> Option<DigestNotes<'_>> {
    let path = active_path(lines);
    let mut newest = path.iter().rev();
    let (seq, text) = newest
        .by_ref()
        .take_while(|line| {
            !matches!(
                line.entry,
                Entry::Compacted { .. } | Entry::AssistantMessage { .. }
            )
        })
        .find_map(|line| match &line.entry {
            Entry::NotesWritten { text, .. } if !text.is_empty() => Some((line.seq, text)),
            _ => None,
        })?;
    // A message can have come while the model wrote, which it had not seen.
    let seen = newest.find(|line| {
        matches!(
            line.entry,
            Entry::AssistantMessage { .. } | Entry::ToolCallFinished { .. }
        )
    })?;
    let before = lines.iter().take_while(|line| line.seq < seq).count();
    Some(DigestNotes {
        text,
        written_at: seen.seq,
        after_outside_text: has_outside_text(&lines[..before]),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// A record of these lines after its first one, each a type and its fields.
    fn record(lines: &[(&str, Value)]) -> Vec<Line> {
        let first = include_str!("../tests/fixtures/record.jsonl")
            .lines()
            .next();
        let first = serde_json::from_str(first.unwrap_or_default());
        let mut record: Vec<Line> = vec![first.expect("the fixture starts with a line")];
        for (seq, (kind, fields)) in (1..).zip(lines) {
            let mut line = fields.clone();
            line["type"] = json!(kind);
            line["seq"] = json!(seq);
            line["parent"] = json!(seq - 1);
            line["ts"] = json!("2027-01-15T09:00:00Z");
            record.push(serde_json::from_value(line).expect("it is a record line"));
        }
        record
    }

    fn reply() -> (&'static str, Value) {
        let content = json!({"provider": "openai-compatible", "message": {}});
        let fields = json!({"turn": 1, "stop": "tool_use", "blocks": [], "usage": null,
            "cost_usd": null, "model": "example-model-1", "provider_content": content});
        ("assistant_message", fields)
    }

    fn result(outside_text: bool) -> (&'static str, Value) {
        let fields = json!({"call_id": "call_1", "status": "completed", "output": "",
            "exit_code": null, "duration_ms": 1, "bytes_left_out": 0,
            "outside_text": outside_text});
        ("tool_call_finished", fields)
    }

    fn message() -> (&'static str, Value) {
        ("user_message", json!({"prompt": 1, "text": "Go on."}))
    }

    fn notes(text: &str) -> (&'static str, Value) {
        let fields = json!({"model": "example-model-1", "text": text, "usage": null,
            "cost_usd": null, "failure": null});
        ("notes_written", fields)
    }

    #[test]
    fn waiting_notes_serve_only_the_words_that_they_were_written_with() {
        let mut asked = notes("Next: docs.");
        asked.1["asked_to_keep"] = json!("the parser");
        let has = |last: &[(&'static str, Value)], keep: Option<&str>| {
            let lines = [&[reply(), result(false)], last].concat();
            has_waiting_notes(&record(&lines), keep)
        };
        for keep in [None, Some("the parser"), Some("the lexer")] {
            assert!(!has(&[], keep));
            assert_eq!(has(&[notes("Next: docs.")], keep), keep.is_none());
            let fits = keep != Some("the lexer");
            assert_eq!(has(&[asked.clone()], keep), fits);
            assert_eq!(has(&[asked.clone(), notes("")], keep), fits);
            assert!(!has(&[asked.clone(), reply()], keep));
        }
    }

    #[test]
    fn notes_wait_until_the_model_replies_or_a_compaction_holds_them() {
        let compacted = json!({"because": "limit", "through_seq": 1, "digest": "",
            "user_words": "", "shortened": [], "calls": 1, "user_messages": 1,
            "tokens_before": 9, "bytes_removed": 9});
        let text = |lines: &[(&str, Value)]| {
            waiting_notes(&record(lines)).map(|notes| notes.text.to_owned())
        };
        let written = [reply(), result(false), notes("Next: docs.")];
        assert_eq!(text(&written).as_deref(), Some("Next: docs."));
        let with = |last: (&'static str, Value)| [&written[..], &[last]].concat();
        assert_eq!(text(&with(message())).as_deref(), Some("Next: docs."));
        assert_eq!(text(&with(notes(""))).as_deref(), Some("Next: docs."));
        assert_eq!(text(&with(reply())), None);
        assert_eq!(text(&with(("compacted", compacted))), None);
        assert_eq!(text(&[reply(), result(false), notes("")]), None);
    }

    #[test]
    fn the_notes_say_what_the_model_had_seen_and_whether_a_stranger_wrote_some_of_it() {
        let seen = |lines: &[(&str, Value)]| {
            waiting_notes(&record(lines)).map(|notes| (notes.written_at, notes.after_outside_text))
        };
        let own = [reply(), result(false), message(), notes("a")];
        assert_eq!(seen(&own), Some((2, false)));
        let outside = [reply(), result(true), reply(), notes("a")];
        assert_eq!(seen(&outside), Some((3, true)));
    }
}
