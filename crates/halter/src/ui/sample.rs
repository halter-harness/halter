//! Made-up record lines and events for the UI's tests.

use halter_core::event::Line;
use halter_core::session::Event;
use serde_json::{Value, json};

/// The record fixture of the core crate, whose first line is a whole manifest.
const RECORD: &str = include_str!("../../../halter-core/tests/fixtures/record.jsonl");

/// Line 0 of a session whose profile has prices and a window of 200,000 tokens.
pub(crate) fn session_started() -> Event {
    let mut first: Value =
        serde_json::from_str(RECORD.lines().next().expect("the fixture has a first line"))
            .expect("the fixture's lines are JSON");
    first["profile"]["model"]["window_tokens"] = json!(200_000);
    recorded(first)
}

/// A recorded line from its JSON, with the type, the fields and the time given.
pub(crate) fn line(seq: u64, at: &str, kind: &str, mut fields: Value) -> Event {
    fields["seq"] = json!(seq);
    fields["parent"] = json!(seq.checked_sub(1));
    fields["ts"] = json!(format!("2027-01-10T09:{at}Z"));
    fields["type"] = json!(kind);
    recorded(fields)
}

fn recorded(value: Value) -> Event {
    let line: Line = serde_json::from_value(value).expect("the made-up line is a valid line");
    Event::Recorded(line)
}

pub(crate) fn prompt_started(seq: u64, at: &str, text: &str) -> Event {
    line(
        seq,
        at,
        "prompt_started",
        json!({"prompt": 1, "text": text}),
    )
}

pub(crate) fn turn_started(seq: u64, at: &str) -> Event {
    line(
        seq,
        at,
        "turn_started",
        json!({"turn": 1, "request_sha256": "0".repeat(64)}),
    )
}

/// A complete reply with one text block, its tokens and its cost.
pub(crate) fn reply(seq: u64, at: &str, text: &str, cache_read: u64) -> Event {
    line(
        seq,
        at,
        "assistant_message",
        json!({
            "turn": 1,
            "stop": "end_turn",
            "blocks": [{"type": "text", "text": text}],
            "usage": {
                "input_tokens": 120,
                "cache_read_tokens": cache_read,
                "cache_write_tokens": 0,
                "output_tokens": 60
            },
            "cost_usd": 0.0041,
            "model": "example-model-1",
            "provider_content": {
                "provider": "openai-compatible",
                "message": {"role": "assistant", "content": text}
            }
        }),
    )
}

pub(crate) fn prompt_ended(seq: u64, at: &str) -> Event {
    let totals = json!({
        "turns": 1,
        "usage": {
            "input_tokens": 120,
            "cache_read_tokens": 3000,
            "cache_write_tokens": 0,
            "output_tokens": 60
        },
        "cost_usd": 0.0041
    });
    line(
        seq,
        at,
        "prompt_ended",
        json!({
            "prompt": 1,
            "reason": "completed",
            "prompt_totals": totals,
            "session_totals": totals
        }),
    )
}

pub(crate) fn delta(text: &str) -> Event {
    Event::MessageDelta {
        turn: 1,
        attempt: 1,
        text: text.to_owned(),
    }
}
