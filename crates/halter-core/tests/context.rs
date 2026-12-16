//! Builds model requests from session records, and replays the made-up record's requests.

use halter_core::context::{ContextError, build_request, request_sha256};
use halter_core::event::{Entry, Line, ToolStatus};
use halter_core::model::{
    Block, Message, Provider, ProviderContent, StopReason, ToolResult, Usage,
};
use serde_json::json;

const RECORD: &str = include_str!("fixtures/record.jsonl");

fn fixture() -> Vec<Line> {
    RECORD
        .lines()
        .map(|text| serde_json::from_str(text).expect("the fixture's lines are valid"))
        .collect()
}

/// The fixture's lines up to and including the first prompt's `prompt_started`.
fn first_prompt() -> Vec<Line> {
    fixture().into_iter().take(2).collect()
}

/// Adds a line that follows the last one.
fn push(lines: &mut Vec<Line>, entry: Entry) {
    let last = lines.last().expect("the lines start with line 0");
    let line = Line {
        seq: last.seq + 1,
        parent: Some(last.seq),
        ts: last.ts,
        entry,
    };
    lines.push(line);
}

fn reply(stop: StopReason, blocks: Vec<Block>) -> Entry {
    Entry::AssistantMessage {
        turn: 1,
        stop,
        provider_content: ProviderContent {
            provider: Provider::OpenaiCompatible,
            message: json!({"role": "assistant", "blocks": blocks.len()}),
        },
        blocks,
        usage: Some(Usage::default()),
        cost_usd: None,
        model: "example-model-1".to_owned(),
        backend: None,
    }
}

fn call(id: &str) -> Block {
    Block::ToolCall {
        id: id.to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": "ls"}),
    }
}

fn finished(call_id: &str, status: ToolStatus, output: &str) -> Entry {
    Entry::ToolCallFinished {
        call_id: call_id.to_owned(),
        status,
        output: output.to_owned(),
        exit_code: None,
        duration_ms: None,
        bytes_left_out: 0,
        output_file: None,
    }
}

fn prompt(number: u32, text: &str) -> Entry {
    Entry::PromptStarted {
        prompt: number,
        text: text.to_owned(),
    }
}

fn user(text: &str) -> Message {
    Message::User {
        text: text.to_owned(),
    }
}

fn result(call_id: &str, output: &str, is_error: bool) -> ToolResult {
    ToolResult {
        call_id: call_id.to_owned(),
        output: output.to_owned(),
        is_error,
    }
}

fn assistant_of(entry: &Entry) -> Message {
    let Entry::AssistantMessage {
        blocks,
        provider_content,
        ..
    } = entry
    else {
        panic!("not a reply: {entry:?}");
    };
    Message::Assistant {
        blocks: blocks.clone(),
        provider_content: provider_content.clone(),
    }
}

#[test]
fn every_recorded_request_is_rebuilt_with_the_same_hash() {
    let lines = fixture();
    let mut turns = 0;

    for (index, line) in lines.iter().enumerate() {
        if let Entry::TurnStarted {
            request_sha256: recorded,
            ..
        } = &line.entry
        {
            let rebuilt = build_request(&lines[..index]).unwrap();
            assert_eq!(&request_sha256(&rebuilt), recorded, "line {index}");
            turns += 1;
        }
    }

    assert_eq!(turns, 4);
}

#[test]
fn the_request_follows_the_record_and_line_0() {
    let lines = fixture();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is the manifest");
    };

    // Line 12 starts turn 3, after the edit's result written by a resume.
    let request = build_request(&lines[..12]).unwrap();

    assert_eq!(request.system, manifest.prompt.text);
    assert_eq!(request.tools, manifest.tools);
    assert_eq!(
        request.max_output_tokens,
        manifest.profile.model.max_output_tokens
    );
    assert_eq!(request.effort, manifest.profile.model.effort);
    assert_eq!(
        request.messages,
        [
            user("make the failing test in tests/test_dates.py pass"),
            assistant_of(&lines[4].entry),
            Message::ToolResults {
                results: vec![result(
                    "call_1",
                    "exit code 1\nFAIL: test_days_between (tests.test_dates.DatesTest)\n\
                     AssertionError: datetime.timedelta(days=3) != 3\n",
                    false
                )]
            },
            assistant_of(&lines[8].entry),
            Message::ToolResults {
                results: vec![result(
                    "call_2",
                    "edited src/dates.py: replaced 1 line with 1 line",
                    false
                )]
            },
        ]
    );
}

#[test]
fn a_second_prompt_follows_the_first_prompts_answer() {
    let lines = fixture();

    // Line 16 starts the second prompt's first turn.
    let request = build_request(&lines[..16]).unwrap();

    let messages = &request.messages;
    assert_eq!(messages.len(), 7);
    assert_eq!(messages[5], assistant_of(&lines[13].entry));
    assert_eq!(messages[6], user("now add a test for a leap year"));
}

#[test]
fn a_reply_that_was_cut_off_or_refused_is_left_out() {
    for stop in [
        StopReason::OutputLimit,
        StopReason::ContextFull,
        StopReason::Refused,
    ] {
        let mut lines = first_prompt();
        push(&mut lines, reply(stop, vec![call("call_1")]));
        push(&mut lines, prompt(2, "try again"));

        let request = build_request(&lines).unwrap();

        assert_eq!(
            request.messages,
            [
                user("make the failing test in tests/test_dates.py pass"),
                user("try again")
            ],
            "{stop:?}"
        );
    }
}

#[test]
fn a_reply_with_no_text_and_no_call_is_left_out() {
    let mut lines = first_prompt();
    push(&mut lines, reply(StopReason::EndTurn, Vec::new()));
    push(&mut lines, prompt(2, "try again"));

    let request = build_request(&lines).unwrap();

    assert_eq!(
        request.messages,
        [
            user("make the failing test in tests/test_dates.py pass"),
            user("try again")
        ]
    );
}

#[test]
fn results_follow_the_order_of_the_calls_and_mark_failures() {
    let mut lines = first_prompt();
    let calls = vec![call("call_a"), call("call_b"), call("call_c")];
    push(&mut lines, reply(StopReason::ToolUse, calls));
    push(
        &mut lines,
        finished("call_b", ToolStatus::TimedOut, "timed out"),
    );
    push(&mut lines, finished("call_a", ToolStatus::Completed, "ok"));
    push(
        &mut lines,
        finished("call_c", ToolStatus::NotRun, "not run"),
    );

    let request = build_request(&lines).unwrap();

    assert_eq!(
        request.messages[2],
        Message::ToolResults {
            results: vec![
                result("call_a", "ok", false),
                result("call_b", "timed out", true),
                result("call_c", "not run", true),
            ]
        }
    );
}

#[test]
fn a_finished_reply_with_calls_still_gets_their_results() {
    let mut lines = first_prompt();
    push(&mut lines, reply(StopReason::EndTurn, vec![call("call_1")]));
    push(
        &mut lines,
        finished("call_1", ToolStatus::Completed, "done"),
    );

    let request = build_request(&lines).unwrap();

    assert_eq!(
        request.messages[2],
        Message::ToolResults {
            results: vec![result("call_1", "done", false)]
        }
    );
}

#[test]
fn a_call_with_input_that_is_not_json_needs_a_result_too() {
    let mut lines = first_prompt();
    let malformed = Block::MalformedToolCall {
        id: "call_1".to_owned(),
        name: "shell".to_owned(),
        arguments: "{\"command\": ".to_owned(),
        error: "EOF while parsing".to_owned(),
    };
    push(&mut lines, reply(StopReason::ToolUse, vec![malformed]));

    let missing = build_request(&lines);
    push(
        &mut lines,
        finished("call_1", ToolStatus::Rejected, "not JSON"),
    );
    let answered = build_request(&lines).unwrap();

    assert_eq!(
        missing,
        Err(ContextError::MissingResult {
            call_id: "call_1".to_owned()
        })
    );
    assert_eq!(
        answered.messages[2],
        Message::ToolResults {
            results: vec![result("call_1", "not JSON", true)]
        }
    );
}

#[test]
fn a_call_with_no_result_is_refused_before_the_next_message() {
    let mut lines = first_prompt();
    push(
        &mut lines,
        reply(StopReason::ToolUse, vec![call("call_1"), call("call_2")]),
    );
    push(&mut lines, finished("call_1", ToolStatus::Completed, "ok"));
    push(&mut lines, prompt(2, "next"));

    let refused = build_request(&lines);

    assert_eq!(
        refused,
        Err(ContextError::MissingResult {
            call_id: "call_2".to_owned()
        })
    );
}

#[test]
fn a_reused_call_id_pairs_only_with_results_after_its_own_reply() {
    let mut lines = first_prompt();
    push(&mut lines, reply(StopReason::ToolUse, vec![call("call_1")]));
    push(
        &mut lines,
        finished("call_1", ToolStatus::Completed, "first"),
    );
    push(&mut lines, reply(StopReason::ToolUse, vec![call("call_1")]));
    push(
        &mut lines,
        finished("call_1", ToolStatus::Completed, "second"),
    );
    let stray_seq = lines.last().unwrap().seq + 1;
    push(
        &mut lines,
        finished("call_1", ToolStatus::Completed, "third"),
    );

    let refused = build_request(&lines);
    lines.pop();
    let request = build_request(&lines).unwrap();

    assert_eq!(
        refused,
        Err(ContextError::StrayResult {
            seq: stray_seq,
            call_id: "call_1".to_owned()
        })
    );
    assert_eq!(
        request.messages[4],
        Message::ToolResults {
            results: vec![result("call_1", "second", false)]
        }
    );
}

#[test]
fn records_that_cannot_be_read_as_a_conversation_are_refused() {
    let lines = fixture();
    let mut broken = first_prompt();
    broken[1].parent = Some(5);

    assert_eq!(build_request(&[]), Err(ContextError::NoManifest));
    let mut no_manifest = vec![lines[1].clone()];
    no_manifest[0].seq = 0;
    no_manifest[0].parent = None;
    assert_eq!(build_request(&no_manifest), Err(ContextError::NoManifest));
    assert_eq!(
        build_request(&broken),
        Err(ContextError::BrokenChain { seq: 1 })
    );
    let mut own_parent = first_prompt();
    own_parent[1].parent = Some(1);
    assert_eq!(
        build_request(&own_parent),
        Err(ContextError::BrokenChain { seq: 1 })
    );
    // Line 2 is missing, so the line that names it as parent cannot be placed.
    let mut gap = first_prompt();
    push(&mut gap, prompt(2, "after a gap"));
    gap[2].seq = 3;
    gap[2].parent = Some(2);
    assert_eq!(
        build_request(&gap),
        Err(ContextError::BrokenChain { seq: 3 })
    );
}

#[test]
fn the_history_is_the_chain_of_parents_from_the_last_line() {
    let mut lines = first_prompt();
    push(&mut lines, reply(StopReason::EndTurn, vec![call("call_1")]));
    push(&mut lines, finished("call_1", ToolStatus::Completed, "ok"));
    push(&mut lines, prompt(2, "a branch that was left"));
    // A line that points back past the abandoned prompt, as a rewind would write.
    let mut rewound = lines.last().unwrap().clone();
    rewound.seq += 1;
    rewound.parent = Some(3);
    rewound.entry = prompt(2, "the branch that was taken");
    lines.push(rewound);

    let request = build_request(&lines).unwrap();

    assert_eq!(request.messages.len(), 4);
    assert_eq!(request.messages[3], user("the branch that was taken"));
}

#[test]
fn the_hash_changes_with_any_part_of_the_request() {
    let lines = fixture();
    let request = build_request(&lines[..12]).unwrap();
    let mut reworded = request.clone();
    reworded.tools[0].description.push('.');
    let mut shorter = request.clone();
    shorter.messages.pop();
    let mut other_limit = request.clone();
    other_limit.max_output_tokens += 1;

    let hash = request_sha256(&request);

    assert_eq!(hash, request_sha256(&build_request(&lines[..12]).unwrap()));
    assert_eq!(hash.len(), 64);
    for changed in [reworded, shorter, other_limit] {
        assert_ne!(request_sha256(&changed), hash);
    }
}
