//! The request of every turn of a made-up session, for the tests that check each adapter's
//! body only adds to the one before, which is what keeps a provider's cache warm.

use halter_core::context::build_request;
use halter_core::event::{Entry, Line};
use halter_core::model::ModelRequest;
use halter_core::project_instructions::ProjectInstructions;

/// The made-up record the core's tests replay: two prompts, a resume, failed calls and a
/// message typed while a call ran.
const RECORD: &str = include_str!("../../halter-core/tests/fixtures/record.jsonl");

/// Two more prompts after the record: a command, a message typed while it ran, the answer,
/// then a short prompt whose first turn sends all of it back.
const MORE_PROMPTS: &str = r#"{"seq":21,"parent":20,"ts":"2027-01-10T09:06:00.000Z","type":"prompt_started","prompt":3,"text":"list the test files"}
{"seq":22,"parent":21,"ts":"2027-01-10T09:06:00.010Z","type":"turn_started","turn":1,"request_sha256":"made-up"}
{"seq":23,"parent":22,"ts":"2027-01-10T09:06:01.000Z","type":"assistant_message","turn":1,"stop":"tool_use","blocks":[{"type":"tool_call","id":"call_9","name":"shell","input":{"command":"ls tests"}}],"usage":null,"cost_usd":null,"model":"example-model-1","provider_content":{"provider":"openai-compatible","message":{"content":null,"role":"assistant","tool_calls":[{"function":{"arguments":"{\"command\":\"ls tests\"}","name":"shell"},"id":"call_9","type":"function"}]}}}
{"seq":24,"parent":23,"ts":"2027-01-10T09:06:01.010Z","type":"tool_call_started","call_id":"call_9","name":"shell","input":{"command":"ls tests"},"before_sha256":null,"after_sha256":null}
{"seq":25,"parent":24,"ts":"2027-01-10T09:06:01.020Z","type":"user_message","prompt":3,"text":"and count them"}
{"seq":26,"parent":25,"ts":"2027-01-10T09:06:01.100Z","type":"tool_call_finished","call_id":"call_9","status":"completed","output":"exit code 0\ntest_dates.py\n","exit_code":0,"duration_ms":80,"bytes_left_out":0}
{"seq":27,"parent":26,"ts":"2027-01-10T09:06:01.110Z","type":"turn_started","turn":2,"request_sha256":"made-up"}
{"seq":28,"parent":27,"ts":"2027-01-10T09:06:02.000Z","type":"assistant_message","turn":2,"stop":"end_turn","blocks":[{"type":"text","text":"One file: tests/test_dates.py."}],"usage":null,"cost_usd":null,"model":"example-model-1","provider_content":{"provider":"openai-compatible","message":{"content":"One file: tests/test_dates.py.","role":"assistant"}}}
{"seq":29,"parent":28,"ts":"2027-01-10T09:07:00.000Z","type":"prompt_started","prompt":4,"text":"thanks"}
{"seq":30,"parent":29,"ts":"2027-01-10T09:07:00.010Z","type":"turn_started","turn":1,"request_sha256":"made-up"}"#;

/// The request each turn of the session sent, with project instructions in line 0, in order: the one built from the lines before
/// each `turn_started`.
pub(crate) fn turn_requests() -> Vec<ModelRequest> {
    let mut lines: Vec<Line> = RECORD
        .lines()
        .chain(MORE_PROMPTS.lines())
        .map(|text| serde_json::from_str(text).expect("the made-up lines are valid"))
        .collect();
    // Instructions go into the first user message, so they are part of what must not move.
    if let Some(Entry::SessionStarted(manifest)) = lines.first_mut().map(|line| &mut line.entry) {
        manifest.project_instructions = Some(ProjectInstructions::Read {
            text: "Run the tests with python3 tests/test_dates.py.\n".to_owned(),
            sha256: "made-up".to_owned(),
            bytes_cut: 0,
        });
    }
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| matches!(line.entry, Entry::TurnStarted { .. }))
        .map(|(index, _)| build_request(&lines[..index]).expect("each turn's request builds"))
        .collect()
}
