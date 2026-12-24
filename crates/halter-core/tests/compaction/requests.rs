//! What the next request holds once older turns were compacted.

use halter_core::compacted_view::read_in_place;
use halter_core::context::build_request;
use halter_core::event::Line;
use halter_core::model::{Message, ToolResult};
use halter_core::request_estimate::conversation_tokens;
use serde_json::{Value, json};

use crate::made_up_record::{LONG_RUN_RECORD, Record};

/// The messages of the next request, each in short: who it is from, then its text, its calls or its
/// results. A reply whose reasoning is about text that has changed ends with `*`.
fn messages(lines: &[Line]) -> Vec<String> {
    let request = build_request(lines).expect("the record is whole");
    request.messages.iter().map(short).collect()
}

fn short(message: &Message) -> String {
    match message {
        Message::User { text, .. } => format!("user: {text}"),
        Message::Assistant {
            blocks,
            earlier_changed,
            ..
        } => {
            let blocks = serde_json::to_value(blocks).expect("blocks convert to JSON");
            let said = |block: &Value| {
                let text = block["text"].as_str();
                let command = block["input"]["command"].as_str();
                text.or(command).unwrap_or_default().to_owned()
            };
            let said: Vec<String> = blocks.as_array().into_iter().flatten().map(said).collect();
            let mark = if *earlier_changed { "*" } else { "" };
            format!("model: {}{mark}", said.join(", "))
        }
        Message::ToolResults { results } => {
            let output = |result: &ToolResult| result.output.trim_end().replace('\n', " | ");
            let outputs: Vec<String> = results.iter().map(output).collect();
            format!("results: {}", outputs.join(", "))
        }
    }
}

fn compacted(through_seq: u64, digest: &str, words: &str, shortened: &Value) -> Value {
    json!({"because": "limit", "through_seq": through_seq, "digest": digest, "user_words": words,
        "shortened": shortened, "calls": 1, "user_messages": 1, "tokens_before": 9,
        "bytes_removed": 9})
}

/// A session of one prompt with two commands, and where the first one's turn ends.
fn two_turns() -> (Record, u64) {
    let mut record = Record::new();
    record.prompt("Fix the dates.");
    record.run("make one", 0, "one\n");
    let through_seq = record.lines.len() as u64 - 1;
    record.run("make two", 0, "two\n");
    (record, through_seq)
}

#[test]
fn the_digests_and_the_users_words_stand_between_the_first_message_and_the_newest_turns() {
    let lines: Vec<Line> = LONG_RUN_RECORD
        .lines()
        .map(|line| serde_json::from_str(line).expect("the fixture holds record lines"))
        .collect();
    let after_two = &lines[..22];
    assert_eq!(
        messages(after_two),
        [
            "user: make the failing test pass",
            "user: Digest 1, shortened. 1 command that worked.\n",
            "user: Digest 2. Halter wrote this from its record of #9 to #14.\n\nWhat ran\n\
             #12 sed -i … src/dates.py\n",
            "user: What the user wrote, word for word\n#4 make the failing test pass\n",
            "model: python -m pytest tests/test_dates.py*",
            "results: exit code 0 | 1 passed",
        ]
    );
}

#[test]
fn what_the_model_reads_in_place_of_the_older_turns_is_there_to_show_only_after_a_compaction() {
    let (mut record, through_seq) = two_turns();
    assert_eq!(read_in_place(&record.lines), None);
    record.compact(through_seq, "Digest one.\n", "The first words.\n");
    let through_seq = record.run("make three", 0, "three\n");
    record.add(
        "compacted",
        compacted(through_seq, "Digest two.\n", "All the words.\n", &json!([])),
    );
    assert_eq!(
        read_in_place(&record.lines).as_deref(),
        Some("Digest one.\n\nDigest two.\n\nAll the words.\n")
    );
}

#[test]
fn a_reply_from_after_the_compaction_keeps_its_reasoning_and_the_request_only_grows() {
    let (mut record, through_seq) = two_turns();
    record.add("compacted", compacted(through_seq, "D1", "W1", &json!([])));
    let before = messages(&record.lines);
    assert_eq!(
        before,
        [
            "user: Fix the dates.",
            "user: D1",
            "user: W1",
            "model: make two*",
            "results: exit code 0 | two",
        ]
    );
    record.run("make three", 0, "three\n");
    record.add("user_message", json!({"prompt": 1, "text": "Go on."}));
    let after = messages(&record.lines);
    assert_eq!(after[..5], before);
    assert_eq!(
        after[5..],
        [
            "model: make three",
            "results: exit code 0 | three",
            "user: Go on."
        ]
    );
}

#[test]
fn a_message_after_the_last_line_that_left_stands_in_its_own_place() {
    let mut record = Record::new();
    record.prompt("Fix the dates.");
    record.run("make one", 0, "one\n");
    let through_seq = record.lines.len() as u64 - 1;
    let guard = json!({"prompt": 1, "guard": "check", "text": "The check failed."});
    record.add("guard_message", guard);
    record.says("Looking.");
    record.add("compacted", compacted(through_seq, "D1", "W1", &json!([])));
    assert_eq!(
        messages(&record.lines)[3..],
        ["user: The check failed.", "model: Looking.*"]
    );
}

#[test]
fn a_job_from_before_a_compaction_is_still_told_of_when_it_ends() {
    let mut record = Record::new();
    record.prompt("Fix the dates.");
    let started = json!({"job": 1, "call_id": "call_1", "command": "make all", "ports": [],
        "output_file": "outputs/job-1.txt"});
    record.run("make one", 0, "one\n");
    record.add("job_started", started);
    let through_seq = record.run("make two", 0, "two\n") + 1;
    record.turn(5_000, 10, 20);
    record.compact(through_seq, "Digest 1.", "");
    let before = conversation_tokens(&record.lines).expect("a reply has a count");
    let path = "p".repeat(400);
    let ended = json!({"job": 1, "ending": "closed_file_opened", "path": path, "ran_ms": 5_000,
        "output_bytes": 5});
    record.add("job_ended", ended);

    let told = messages(&record.lines).pop().expect("there are messages");
    let told = told.strip_prefix("user: ").expect("Halter says it");
    assert!(
        told.starts_with("Halter: job 1 (make all) was stopped after 5s"),
        "{told}"
    );
    assert!(told.contains(&path), "{told}");
    let counted = conversation_tokens(&record.lines).expect("a reply has a count") - before;
    let bytes = told.len() as u64;
    assert!((bytes / 4 - 4..=bytes / 4).contains(&counted), "{counted}");
}

#[test]
fn a_rewind_to_before_a_compaction_brings_the_full_conversation_back() {
    let (mut record, through_seq) = two_turns();
    let full = build_request(&record.lines).expect("the record is whole");
    let target = record.lines.len() as u64 - 1;
    record.add("compacted", compacted(through_seq, "D1", "W1", &json!([])));
    record.run("make three", 0, "three\n");
    assert_ne!(build_request(&record.lines).as_ref(), Ok(&full));
    record.rewind_conversation(target);
    assert_eq!(build_request(&record.lines), Ok(full));
}

#[test]
fn what_the_model_was_told_of_its_skills_stands_above_the_users_words() {
    let switch = |on: bool| {
        json!({"skills": [{"on": on, "skill": {"name": "pdf", "description": "Fills forms.",
            "from": "home", "pin_sha256": "1"}}]})
    };
    let mut record = Record::new();
    record.prompt("Fix the dates.");
    record.says("Done.");
    record.add("session_changed", switch(true));
    record.prompt("Fill the form.");
    record.says("Done.");
    record.add("session_changed", switch(false));
    record.prompt("Now the docs.");
    record.says("Done.");
    let through_seq = record.lines.len() as u64 - 1;
    let told: Vec<String> = messages(&record.lines)
        .iter()
        .filter_map(|message| {
            let block = message.strip_prefix("user: <skills_changed>")?;
            let (block, _) = block.split_once("</skills_changed>\n\n")?;
            Some(format!("<skills_changed>{block}</skills_changed>\n\n"))
        })
        .collect();
    assert_eq!(told.len(), 2);

    record.add("session_changed", switch(true));
    record.prompt("And the index.");
    record.add("compacted", compacted(through_seq, "D1", "W1", &json!([])));
    let after = messages(&record.lines);
    assert_eq!(after.len(), 4);
    assert_eq!(after[2], format!("user: {}W1", told.concat()));
    assert!(
        after[3].starts_with("user: <skills_changed>\n"),
        "{}",
        after[3]
    );
    assert!(after[3].ends_with("And the index."), "{}", after[3]);
}
