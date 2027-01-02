//! Builds model requests from session records, and replays the made-up record's requests.

use halter_core::changed_profile::{ChangedProfile, key_variables, profile_now};
use halter_core::context::{ContextError, build_request, request_sha256};
use halter_core::event::{Entry, Line, SessionChange, SwitchedSkill, ToolStatus};
use halter_core::extensions::{Extensions, OfferedSkill, SentNote, SkillPlace};
use halter_core::job_ending::JobEnding;
use halter_core::message_file::{MessageFile, MessageFileKind};
use halter_core::model::{
    Block, CLEARED_LINE, Effort, Message, Provider, ProviderContent, StopReason, ToolResult, Usage,
};
use halter_core::more_tools::{MoreTools, manifest_now};
use halter_core::picture::SavedPicture;
use halter_core::profile::ModelSettings;
use halter_core::project_instructions::ProjectInstructions;
use halter_core::receipt::RewindKind;
use serde_json::json;

const RECORD: &str = include_str!("fixtures/record.jsonl");

/// A session that looked at a picture and at a part of it, and whose copy of the first went
/// missing.
const PICTURE_RECORD: &str = include_str!("fixtures/picture_record.jsonl");

fn fixture() -> Vec<Line> {
    lines_of(RECORD)
}

fn lines_of(record: &str) -> Vec<Line> {
    record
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
        provider_content: Box::new(ProviderContent {
            provider: Provider::OpenaiCompatible,
            message: json!({"role": "assistant", "blocks": blocks.len()}),
        }),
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
        page: None,
        call_id: call_id.to_owned(),
        status,
        output: output.to_owned(),
        exit_code: None,
        duration_ms: None,
        bytes_left_out: 0,
        output_file: None,
        network: None,
        workspace_after: None,
        closed_late: false,
        outside_text: false,
        addresses: Vec::new(),
        pictures: Vec::new(),
    }
}

fn prompt(number: u32, text: &str) -> Entry {
    Entry::PromptStarted {
        prompt: number,
        text: text.to_owned(),
        attached: Vec::new(),
        pasted: Vec::new(),
    }
}

fn user(text: &str) -> Message {
    Message::User {
        text: text.to_owned(),
        pictures: Vec::new(),
    }
}

fn result(call_id: &str, output: &str, is_error: bool) -> ToolResult {
    ToolResult {
        call_id: call_id.to_owned(),
        output: output.to_owned(),
        is_error,
        cleared: false,
        cleared_line: None,
        pictures: Vec::new(),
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
        provider_content: Some(provider_content.as_ref().clone()),
        earlier_changed: false,
    }
}

#[test]
fn every_recorded_request_is_rebuilt_with_the_same_hash() {
    for (record, turns) in [(RECORD, 4), (PICTURE_RECORD, 3)] {
        assert_eq!(turns_rebuilt(&lines_of(record)), turns);
    }
}

/// Rebuilds the request of each turn and compares its hash. Returns how many there were.
fn turns_rebuilt(lines: &[Line]) -> usize {
    let mut turns = 0;
    for (index, line) in lines.iter().enumerate() {
        if let Entry::TurnStarted {
            request_sha256: recorded,
            ..
        } = &line.entry
        {
            let rebuilt =
                build_request(&lines[..index]).expect("the lines before a turn make a request");
            assert_eq!(&request_sha256(&rebuilt), recorded, "line {index}");
            turns += 1;
        }
    }
    turns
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
    for blocks in [Vec::new(), vec![say("\n\n"), say(" ")]] {
        let mut lines = first_prompt();
        push(&mut lines, reply(StopReason::EndTurn, blocks.clone()));
        push(&mut lines, prompt(2, "try again"));

        let request = build_request(&lines).unwrap();

        assert_eq!(
            request.messages,
            [
                user("make the failing test in tests/test_dates.py pass"),
                user("try again")
            ],
            "{blocks:?}"
        );
    }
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

fn turn(number: u32) -> Entry {
    Entry::TurnStarted {
        turn: number,
        request_sha256: "0".repeat(64),
    }
}

fn message(text: &str) -> Entry {
    Entry::UserMessage {
        prompt: 1,
        text: text.to_owned(),
        attached: Vec::new(),
        pasted: Vec::new(),
    }
}

fn started(call_id: &str) -> Entry {
    Entry::ToolCallStarted {
        call_id: call_id.to_owned(),
        name: "shell".to_owned(),
        input: Box::new(json!({"command": "ls"})),
        before_sha256: None,
        after_sha256: None,
        workspace_before: None,
        server: None,
        cannot_write_workspace: false,
        settled_by: None,
    }
}

/// The messages of the request built from `lines`, after the first prompt's.
fn messages_after_prompt(lines: &[Line]) -> Vec<Message> {
    build_request(lines)
        .expect("the lines make a request")
        .messages
        .split_off(1)
}

#[test]
fn a_message_written_while_a_command_ran_follows_the_results_of_its_reply() {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    let asked = reply(StopReason::ToolUse, vec![call("call_1"), call("call_2")]);
    push(&mut lines, asked.clone());
    push(&mut lines, started("call_1"));
    push(&mut lines, message("use the new date type"));
    push(&mut lines, finished("call_1", ToolStatus::Completed, "a"));
    push(&mut lines, started("call_2"));
    push(&mut lines, finished("call_2", ToolStatus::Completed, "b"));

    assert_eq!(
        messages_after_prompt(&lines),
        [
            assistant_of(&asked),
            Message::ToolResults {
                results: vec![result("call_1", "a", false), result("call_2", "b", false)],
            },
            user("use the new date type"),
        ]
    );
}

#[test]
fn a_message_written_during_a_model_call_follows_that_reply_and_its_results() {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    push(&mut lines, message("and leap years"));
    let asked = reply(StopReason::ToolUse, vec![call("call_1")]);
    push(&mut lines, asked.clone());
    push(&mut lines, started("call_1"));
    push(&mut lines, finished("call_1", ToolStatus::Completed, "a"));

    assert_eq!(
        messages_after_prompt(&lines),
        [
            assistant_of(&asked),
            Message::ToolResults {
                results: vec![result("call_1", "a", false)],
            },
            user("and leap years"),
        ]
    );
}

#[test]
fn a_message_written_during_the_last_model_call_follows_its_answer() {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    push(&mut lines, message("and leap years"));
    let answer = reply(StopReason::EndTurn, vec![say("done")]);
    push(&mut lines, answer.clone());

    assert_eq!(
        messages_after_prompt(&lines),
        [assistant_of(&answer), user("and leap years")]
    );
}

#[test]
fn a_message_from_a_turn_with_no_reply_comes_before_the_next_prompt() {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    push(&mut lines, message("and leap years"));
    push(
        &mut lines,
        Entry::ModelCallStopped {
            turn: 1,
            attempt: 1,
            usage: None,
            cost_usd: None,
        },
    );
    push(&mut lines, prompt(2, "carry on"));

    assert_eq!(
        messages_after_prompt(&lines),
        [user("and leap years"), user("carry on")]
    );
}

#[test]
fn a_message_from_a_turn_with_no_reply_comes_before_the_turn_that_takes_its_place() {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    push(&mut lines, message("and leap years"));
    // The harness stopped during the call, and a resume calls the model for the turn again.
    push(&mut lines, turn(1));
    let before = build_request(&lines).unwrap().messages;
    let answer = reply(StopReason::EndTurn, vec![say("done")]);
    push(&mut lines, answer.clone());
    let after = build_request(&lines).unwrap().messages;

    assert_eq!(before.last(), Some(&user("and leap years")));
    assert_eq!(after[..before.len()], before[..]);
    assert_eq!(after.last(), Some(&assistant_of(&answer)));
}

#[test]
fn a_message_mid_run_only_adds_to_the_end_of_the_last_request() {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    push(&mut lines, reply(StopReason::ToolUse, vec![call("call_1")]));
    push(&mut lines, started("call_1"));
    push(&mut lines, message("and leap years"));
    push(&mut lines, finished("call_1", ToolStatus::Completed, "a"));
    let before = build_request(&lines).unwrap().messages;
    push(&mut lines, turn(2));
    push(&mut lines, message("one more thing"));
    push(&mut lines, reply(StopReason::ToolUse, vec![call("call_2")]));
    push(&mut lines, started("call_2"));
    push(&mut lines, finished("call_2", ToolStatus::Completed, "b"));
    let after = build_request(&lines).unwrap().messages;

    assert_eq!(after[..before.len()], before[..]);
    assert_eq!(after.last(), Some(&user("one more thing")));
}

fn say(text: &str) -> Block {
    Block::Text {
        text: text.to_owned(),
    }
}

/// The fixture with these project instructions in line 0.
fn fixture_with_instructions(instructions: ProjectInstructions) -> Vec<Line> {
    let mut lines = fixture();
    let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    manifest.project_instructions = Some(instructions);
    lines
}

fn instructions_read(text: &str, bytes_cut: u64) -> ProjectInstructions {
    ProjectInstructions::Read {
        text: text.to_owned(),
        sha256: "made-up".to_owned(),
        bytes_cut,
    }
}

#[test]
fn the_instructions_go_at_the_top_of_the_first_prompt_only() {
    let lines = fixture_with_instructions(instructions_read("Use tabs.\n", 0));

    // Line 16 starts the second prompt's first turn.
    let request = build_request(&lines[..16]).unwrap();

    assert_eq!(
        request.messages[0],
        user(
            "<project_instructions file=\"AGENTS.md\">\nUse tabs.\n\n</project_instructions>\n\n\
             make the failing test in tests/test_dates.py pass"
        )
    );
    assert_eq!(request.messages[6], user("now add a test for a leap year"));
}

#[test]
fn the_skills_and_the_notes_go_between_the_instructions_and_the_first_prompt_and_nowhere_else() {
    let mut lines = fixture_with_instructions(instructions_read("Use tabs.\n", 0));
    let without = build_request(&lines).expect("the record builds");
    let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    let skill = |name: &str, description: &str| OfferedSkill {
        name: name.to_owned(),
        description: description.to_owned(),
        from: SkillPlace::Workspace,
        pin_sha256: "0".repeat(64),
    };
    manifest.extensions = Some(Extensions {
        skills: vec![
            skill("changelog", "Writes the changelog."),
            skill("pdf", "Fills in PDF forms."),
        ],
        notes: vec![SentNote {
            date: "2027-01-10".to_owned(),
            text: "The tests need a database.".to_owned(),
        }],
        ..Extensions::default()
    });

    let with = build_request(&lines).expect("the record builds");

    let Message::User { text, .. } = &with.messages[0] else {
        panic!("the first message is the prompt");
    };
    let Message::User { text: bare, .. } = &without.messages[0] else {
        panic!("the first message is the prompt");
    };
    let close = "</project_instructions>\n\n";
    let (before, prompt) = bare.split_once(close).expect("the instructions are there");
    let skills = "<skills>\nA skill is a folder with instructions for one kind of task. When a \
                  task matches a skill below, read its SKILL.md with the shell before you start. \
                  The paths in a skill are relative to its folder.\n- changelog: Writes the \
                  changelog. ($HALTER_SKILLS/changelog/SKILL.md)\n- pdf: Fills in PDF forms. \
                  ($HALTER_SKILLS/pdf/SKILL.md)\n</skills>\n\n";
    let notes = "<project_notes>\nThe user kept these notes about this project in earlier \
                 sessions, newest first, each with the day it was written. The project may have \
                 changed since.\n- 2027-01-10: The tests need a database.\n</project_notes>\n\n";
    assert_eq!(*text, format!("{before}{close}{skills}{notes}{prompt}"));
    assert_eq!(with.messages[1..], without.messages[1..]);
}

/// The change to a model with another limit and effort than the one of `lines`.
fn changed_model(lines: &[Line], id: &str) -> Entry {
    let mut settings = profile_now(lines).expect("line 0 is the manifest").clone();
    id.clone_into(&mut settings.model.id);
    settings.model.max_output_tokens = 9_000;
    settings.model.effort = Some(Effort::Low);
    Entry::SessionChanged(Box::new(SessionChange {
        profile: Some(Box::new(ChangedProfile::new(settings, None))),
        ..SessionChange::default()
    }))
}

#[test]
fn a_request_goes_by_the_profile_in_force_and_an_old_turn_by_the_one_before() {
    let mut lines = fixture();
    let before = build_request(&lines).unwrap();
    assert_ne!(before.effort, Some(Effort::Low));
    let turns = turns_rebuilt(&lines);

    let change = changed_model(&lines, "example-model-2");
    push(&mut lines, change);
    push(&mut lines, prompt(3, "go on"));

    let after = build_request(&lines).unwrap();
    assert_eq!(after.max_output_tokens, 9_000);
    assert_eq!(after.effort, Some(Effort::Low));
    assert_eq!((after.system, after.tools), (before.system, before.tools));
    assert_eq!(turns_rebuilt(&lines), turns);

    // A later change of something else leaves the model as it is.
    push(&mut lines, Entry::SessionChanged(Box::default()));
    let model = |lines: &[Line]| profile_now(lines).unwrap().model.id.clone();
    assert_eq!(model(&lines), "example-model-2");
    let last = changed_model(&lines, "example-model-3");
    push(&mut lines, last);
    assert_eq!(model(&lines), "example-model-3");
}

#[test]
fn the_key_variable_of_every_model_so_far_is_named_once() {
    let mut lines = fixture();
    let first = profile_now(&lines).unwrap().model.api_key_env.clone();
    let first = first.expect("the first profile names a key variable");
    let change_to = |key: Option<&str>, lines: &mut Vec<Line>| {
        let mut settings = profile_now(lines).unwrap().clone();
        settings.model.api_key_env = key.map(str::to_owned);
        let profile = Some(Box::new(ChangedProfile::new(settings, None)));
        let change = SessionChange {
            profile,
            ..SessionChange::default()
        };
        push(lines, Entry::SessionChanged(Box::new(change)));
    };
    for key in [Some("OTHER_API_KEY"), None, Some(first.as_str())] {
        change_to(key, &mut lines);
    }

    assert_eq!(key_variables(&lines), [first.as_str(), "OTHER_API_KEY"]);
}

#[test]
fn a_rewind_to_before_the_change_keeps_the_new_model() {
    let mut lines = fixture();
    let change = changed_model(&lines, "example-model-2");
    push(&mut lines, change);
    let seq = lines.last().unwrap().seq + 1;
    lines.push(Line {
        seq,
        parent: Some(0),
        ts: lines[0].ts,
        entry: Entry::Rewound {
            target: 0,
            kind: RewindKind::Conversation,
            receipt: Box::default(),
            message: None,
            workspace_after: None,
            closed_late: false,
        },
    });
    push(&mut lines, prompt(3, "start again"));

    let request = build_request(&lines).unwrap();

    assert_eq!(request.messages.len(), 1);
    assert_eq!(request.max_output_tokens, 9_000);
}

#[test]
fn the_manifest_of_now_holds_the_profile_in_force_with_its_hash() {
    let mut lines = lines_of(include_str!("fixtures/extension_record.jsonl"));
    let now = manifest_now(&lines).unwrap();
    assert_eq!(now.profile.model.id, "example-model-2");
    assert_eq!(now.profile_sha256, "f".repeat(64));
    let filled = now.profile_defaults.unwrap().filled;
    assert_eq!(filled, ["model.window_tokens"]);

    // The next profile needed nothing filled in.
    let change = changed_model(&lines, "example-model-3");
    push(&mut lines, change);
    let now = manifest_now(&lines).unwrap();
    assert_eq!(now.profile_sha256, now.profile.sha256());
    assert_eq!(now.profile_defaults, None);
    let Entry::SessionStarted(first) = &lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    assert_eq!(first.profile.model.id, "example-model-1");
}

/// The session's change that switches these skills.
fn switched(skills: &[(&OfferedSkill, bool)]) -> Entry {
    let skills = skills.iter().map(|&(skill, on)| SwitchedSkill {
        skill: skill.clone(),
        on,
    });
    Entry::SessionChanged(Box::new(SessionChange {
        skills: skills.collect(),
        ..SessionChange::default()
    }))
}

/// The text of the last message, which is the user's.
fn last_prompt_sent(lines: &[Line]) -> String {
    let request = build_request(lines).expect("the record builds");
    match request.messages.last() {
        Some(Message::User { text, .. }) => text.clone(),
        other => panic!("{other:?}"),
    }
}

/// A made-up skill of the user, in the version whose hash repeats `pin`.
fn skill(name: &str, pin: &str) -> OfferedSkill {
    OfferedSkill {
        name: name.to_owned(),
        description: format!("Does {name}."),
        from: SkillPlace::Home,
        pin_sha256: pin.repeat(64),
    }
}

/// The start of a session that has `skills`.
fn started_with(skills: Vec<OfferedSkill>) -> Vec<Line> {
    let mut lines = fixture();
    lines.truncate(1);
    let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    manifest.extensions = Some(Extensions {
        skills,
        ..Extensions::default()
    });
    lines
}

#[test]
fn the_manifest_of_now_holds_each_skill_in_the_version_the_session_got_last() {
    let mut lines = started_with(vec![skill("changelog", "a"), skill("pdf", "b")]);
    let skills = |lines: &[Line]| manifest_now(lines).unwrap().extensions.unwrap().skills;
    assert_eq!(skills(&lines), [skill("changelog", "a"), skill("pdf", "b")]);

    let (pdf, release) = (skill("pdf", "d"), skill("release", "c"));
    push(&mut lines, switched(&[(&release, true), (&pdf, true)]));
    let now = [skill("changelog", "a"), pdf, release.clone()];
    assert_eq!(skills(&lines), now);

    // One that is off is still one the session was given.
    push(&mut lines, switched(&[(&release, false)]));
    assert_eq!(skills(&lines), now);
}

#[test]
fn a_resume_that_can_not_use_every_skill_tells_the_model_which_are_gone() {
    let (changelog, pdf) = (skill("changelog", "a"), skill("pdf", "b"));
    let mut lines = started_with(vec![changelog, pdf.clone()]);
    let resumed = fixture()
        .into_iter()
        .map(|line| line.entry)
        .find(|entry| matches!(entry, Entry::SessionResumed { .. }));
    let mut resumed = resumed.expect("the made-up session was resumed");
    let Entry::SessionResumed { skills, .. } = &mut resumed else {
        panic!("it is a resume");
    };
    *skills = Some(vec![pdf]);
    push(&mut lines, prompt(1, "one"));
    push(
        &mut lines,
        reply(
            StopReason::EndTurn,
            vec![Block::Text {
                text: "1".to_owned(),
            }],
        ),
    );
    push(&mut lines, resumed);
    push(&mut lines, prompt(2, "two"));

    let sent = last_prompt_sent(&lines);
    assert!(sent.contains("can't use them: changelog.\n"), "{sent}");
}

#[test]
fn a_prompt_says_which_skills_were_switched_since_the_one_before_it_on_its_branch() {
    let (changelog, pdf, release) = (
        skill("changelog", "a"),
        skill("pdf", "b"),
        skill("release", "c"),
    );
    let mut lines = started_with(vec![changelog.clone(), pdf.clone()]);
    let said = |text: &str| {
        reply(
            StopReason::EndTurn,
            vec![Block::Text {
                text: text.to_owned(),
            }],
        )
    };
    push(&mut lines, prompt(1, "one"));
    push(&mut lines, said("1"));
    let first_reply = lines.last().unwrap().seq;
    assert!(!last_prompt_sent(&lines[..2]).contains("<skills_changed>"));

    // One that is switched there and back is as the model knows it.
    push(&mut lines, switched(&[(&changelog, false), (&pdf, false)]));
    push(&mut lines, switched(&[(&changelog, true)]));
    push(&mut lines, prompt(2, "two"));
    let off = "<skills_changed>\nYour skills changed.\nOff now, so their files are gone and you \
               can't use them: pdf.\n</skills_changed>\n\ntwo";
    assert_eq!(last_prompt_sent(&lines), off);
    push(&mut lines, said("2"));
    push(&mut lines, prompt(3, "three"));
    assert_eq!(last_prompt_sent(&lines), "three");
    push(&mut lines, said("3"));

    // A new skill, and one that comes back in another version.
    let pdf = skill("pdf", "d");
    push(&mut lines, switched(&[(&release, true), (&pdf, true)]));
    push(&mut lines, prompt(4, "four"));
    let on = "<skills_changed>\nYour skills changed.\nOn now. When a task matches one, read its \
              SKILL.md with the shell before you start. The paths in a skill are relative to its \
              folder.\n- pdf: Does pdf. ($HALTER_SKILLS/pdf/SKILL.md)\n- release: Does release. \
              ($HALTER_SKILLS/release/SKILL.md)\n</skills_changed>\n\nfour";
    assert_eq!(last_prompt_sent(&lines), on);

    // After a rewind to the first reply the model has heard nothing of either switch.
    push(&mut lines, switched(&[(&changelog, false)]));
    push(&mut lines, prompt(2, "again"));
    lines.last_mut().unwrap().parent = Some(first_reply);
    let again = last_prompt_sent(&lines);
    assert!(again.contains("can't use them: changelog.\n"), "{again}");
    assert!(
        again.contains("- pdf: ") && again.contains("- release: "),
        "{again}"
    );

    // A message is told of it too, and then the next prompt is not.
    push(&mut lines, said("4"));
    push(&mut lines, switched(&[(&pdf, false)]));
    push(&mut lines, message("and this"));
    let with_the_message = last_prompt_sent(&lines);
    let end = "can't use them: pdf.\n</skills_changed>\n\nand this";
    assert!(with_the_message.ends_with(end), "{with_the_message}");
    push(&mut lines, said("5"));
    push(&mut lines, prompt(3, "five"));
    assert_eq!(last_prompt_sent(&lines), "five");
}

#[test]
fn cut_instructions_say_so_in_their_block() {
    let lines = fixture_with_instructions(instructions_read("Use tabs.\n", 900));

    let request = build_request(&first_prompt_of(&lines)).unwrap();

    let Message::User { text, .. } = &request.messages[0] else {
        panic!("the first message is the user's");
    };
    assert!(
        text.starts_with(
            "<project_instructions file=\"AGENTS.md\">\nUse tabs.\n\n[The file is longer than \
             32 KiB, so the rest was cut.]\n</project_instructions>\n\n"
        ),
        "{text}"
    );
}

#[test]
fn instructions_that_were_not_used_send_nothing() {
    let lines = fixture_with_instructions(ProjectInstructions::NotUsed {
        reason: "it is a link, which could point at any file".to_owned(),
    });

    let request = build_request(&first_prompt_of(&lines)).unwrap();

    assert_eq!(
        request.messages,
        [user("make the failing test in tests/test_dates.py pass")]
    );
}

#[test]
fn a_session_opened_with_a_message_puts_the_instructions_on_it() {
    let lines = fixture_with_instructions(instructions_read("Use tabs.\n", 0));
    let mut opened = vec![lines[0].clone()];
    push(&mut opened, message("hello"));

    let request = build_request(&opened).unwrap();

    assert_eq!(
        request.messages,
        [user(
            "<project_instructions file=\"AGENTS.md\">\nUse tabs.\n\n</project_instructions>\n\n\
             hello"
        )]
    );
}

fn first_prompt_of(lines: &[Line]) -> Vec<Line> {
    lines.iter().take(2).cloned().collect()
}

/// The fixture without its last line, a clear, so a test can add its own.
fn before_the_clear() -> Vec<Line> {
    let mut lines = fixture();
    let last = lines.pop().expect("the fixture has lines");
    assert!(matches!(last.entry, Entry::ContextCleared { .. }));
    lines
}

fn cleared(through_seq: u64) -> Entry {
    Entry::ContextCleared {
        through_seq,
        results: 1,
        bytes: 10,
    }
}

/// Each result in the request's messages, as call id and whether it was cleared.
fn cleared_flags(lines: &[Line]) -> Vec<(String, bool)> {
    build_request(lines)
        .expect("the made-up record builds")
        .messages
        .into_iter()
        .filter_map(|message| match message {
            Message::ToolResults { results } => Some(results),
            Message::User { .. } | Message::Assistant { .. } => None,
        })
        .flatten()
        .map(|result| (result.call_id, result.cleared))
        .collect()
}

#[test]
fn results_up_to_the_clears_line_are_marked_cleared_and_later_ones_are_not() {
    let mut lines = before_the_clear();
    assert_eq!(
        cleared_flags(&lines),
        vec![("call_1".to_owned(), false), ("call_2".to_owned(), false)]
    );

    push(&mut lines, cleared(6));
    assert_eq!(
        cleared_flags(&lines),
        vec![("call_1".to_owned(), true), ("call_2".to_owned(), false)]
    );
    // A later clear reaches further, and an earlier one never takes a result back.
    push(&mut lines, cleared(11));
    push(&mut lines, cleared(6));
    assert_eq!(
        cleared_flags(&lines),
        vec![("call_1".to_owned(), true), ("call_2".to_owned(), true)]
    );
}

// The hash of a request with nothing cleared must be the one it had before clearing existed,
// which the replay of the fixture's recorded hashes checks; a cleared result changes it.
#[test]
fn a_cleared_result_changes_the_request_and_its_hash() {
    let mut lines = before_the_clear();
    let before = build_request(&lines).unwrap();
    push(&mut lines, cleared(6));
    let after = build_request(&lines).unwrap();

    assert_ne!(request_sha256(&before), request_sha256(&after));
    let Message::ToolResults { results } = &after.messages[2] else {
        panic!("the third message holds call_1's result");
    };
    assert!(results[0].cleared);
    assert_eq!(results[0].shown(), CLEARED_LINE);
    assert!(results[0].output.starts_with("exit code"));
}

#[test]
fn a_clear_on_another_branch_clears_nothing() {
    let mut lines = before_the_clear();
    let last = lines.last().unwrap().seq;
    push(&mut lines, cleared(6));
    // A line whose parent is the line before the clear starts a branch that leaves it out.
    let branch = Line {
        seq: last + 2,
        parent: Some(last),
        ts: lines[0].ts,
        entry: prompt(9, "a new branch"),
    };
    lines.push(branch);

    assert!(cleared_flags(&lines).iter().all(|(_, cleared)| !cleared));
}

/// A headless session in which the finish check asked the model to check its work.
const GUARD_RECORD: &str = include_str!("fixtures/guard_record.jsonl");

#[test]
fn a_guard_message_reaches_the_model_as_a_user_message_after_the_reply_it_follows() {
    let lines: Vec<Line> = GUARD_RECORD
        .lines()
        .map(|text| serde_json::from_str(text).expect("the fixture's lines are valid"))
        .collect();
    let at = lines
        .iter()
        .position(|line| matches!(line.entry, Entry::GuardMessage { .. }))
        .expect("the fixture holds a guard message");
    let Entry::GuardMessage { text, .. } = &lines[at].entry else {
        unreachable!("found above");
    };

    let request = build_request(&lines[..=at]).unwrap();
    let last_two = &request.messages[request.messages.len() - 2..];
    assert_eq!(last_two, [assistant_of(&lines[at - 1].entry), user(text)]);

    // Every request the session recorded, the one after the guard message included, is the one
    // the record rebuilds.
    for (index, line) in lines.iter().enumerate() {
        if let Entry::TurnStarted {
            request_sha256: recorded,
            ..
        } = &line.entry
        {
            let rebuilt =
                build_request(&lines[..index]).expect("the lines before a turn make a request");
            assert_eq!(&request_sha256(&rebuilt), recorded, "line {index}");
        }
    }
}

/// Rewound to line 8 at line 19, and back to line 17 at line 25.
const REWOUND_RECORD: &str = include_str!("fixtures/rewound_record.jsonl");

fn rewound_lines() -> Vec<Line> {
    REWOUND_RECORD
        .lines()
        .map(|text| serde_json::from_str(text).expect("the fixture's lines are valid"))
        .collect()
}

#[test]
fn every_request_of_a_rewound_session_is_rebuilt_with_the_same_hash() {
    let lines = rewound_lines();
    let mut turns = 0;
    for (index, line) in lines.iter().enumerate() {
        if let Entry::TurnStarted {
            request_sha256: recorded,
            ..
        } = &line.entry
        {
            let rebuilt =
                build_request(&lines[..index]).expect("the lines before a turn make a request");
            assert_eq!(&request_sha256(&rebuilt), recorded, "line {index}");
            turns += 1;
        }
    }
    assert_eq!(turns, 7);
}

#[test]
fn after_a_rewind_the_request_is_the_lines_up_to_the_target_the_message_and_the_prompt() {
    let lines = rewound_lines();
    let at_the_target = build_request(&lines[..9]).unwrap().messages;

    // Line 20 is the prompt after the rewind.
    let messages = build_request(&lines[..21]).unwrap().messages;

    assert_eq!(messages[..at_the_target.len()], at_the_target);
    assert_eq!(
        messages[at_the_target.len()..],
        [
            user(
                "The user went back to this point. Not put back: \"README.md\", \"src/dates.py\"."
            ),
            user("add a test for the first of March"),
        ]
    );
}

#[test]
fn a_rewind_with_nothing_to_tell_the_model_adds_no_message() {
    let lines = rewound_lines();
    let at_the_target = build_request(&lines[..18]).unwrap().messages;

    // Line 26 is the prompt after the rewind that undoes the first one.
    let messages = build_request(&lines[..27]).unwrap().messages;

    assert_eq!(messages[..at_the_target.len()], at_the_target);
    assert_eq!(
        messages[at_the_target.len()..],
        [user("run the tests once more")]
    );
}

#[test]
fn after_a_rewind_of_the_files_alone_the_conversation_goes_on_with_the_message() {
    let mut lines = rewound_lines();
    lines.truncate(18);
    let before = build_request(&lines).unwrap().messages;
    let mut rewound = rewound_lines().remove(19).entry;
    if let Entry::Rewound { kind, .. } = &mut rewound {
        *kind = RewindKind::Files;
    }
    push(&mut lines, rewound);

    let messages = build_request(&lines).unwrap().messages;

    assert_eq!(messages[..before.len()], before);
    assert_eq!(messages.len(), before.len() + 1);
}

#[test]
fn a_clear_on_a_branch_a_rewind_left_clears_nothing() {
    let mut lines = rewound_lines();
    lines.truncate(18);
    push(&mut lines, cleared(5));
    let mut rewound = rewound_lines().remove(19).entry;
    if let Entry::Rewound { target, .. } = &mut rewound {
        *target = 8;
    }
    push(&mut lines, rewound);
    lines[19].parent = Some(8);

    assert_eq!(
        cleared_flags(&lines),
        [("call_1".to_owned(), false)],
        "the edit's result is on the path and the clear is not"
    );
}

#[test]
fn a_message_the_last_turn_never_answered_comes_before_a_rewinds_message() {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    push(&mut lines, message("use pytest"));
    let mut rewound = rewound_lines().remove(19).entry;
    if let Entry::Rewound { kind, message, .. } = &mut rewound {
        *kind = RewindKind::Files;
        *message = Some("The files went back.".to_owned());
    }
    push(&mut lines, rewound);

    assert_eq!(
        messages_after_prompt(&lines),
        [user("use pytest"), user("The files went back.")]
    );
}

/// What the model is shown for each cleared result of the made-up session with added tools.
fn shown_once_cleared(lines: &[Line]) -> Vec<String> {
    let request = build_request(lines).expect("the made-up record builds");
    let results = request.messages.iter().filter_map(|message| match message {
        Message::ToolResults { results } => Some(results),
        Message::User { .. } | Message::Assistant { .. } => None,
    });
    results
        .flatten()
        .filter(|result| result.cleared)
        .map(|result| result.shown().to_owned())
        .collect()
}

#[test]
fn a_cleared_answer_of_an_added_tool_names_its_file_and_not_a_second_call() {
    let mut lines: Vec<Line> = include_str!("fixtures/extension_record.jsonl")
        .lines()
        .map(|text| serde_json::from_str(text).unwrap())
        .collect();
    // The first answer could not be saved.
    let Entry::ToolCallFinished { output_file, .. } = &mut lines[5].entry else {
        panic!("line 5 is {:?}", lines[5].entry);
    };
    *output_file = None;
    let through = lines.last().unwrap().seq;
    push(&mut lines, cleared(through));

    assert_eq!(
        shown_once_cleared(&lines)[..3],
        [
            "[Old tool output cleared to save context.]",
            "[Old tool output cleared to save context. What was saved of it is in \
             $HALTER_OUTPUTS/8.txt]",
            CLEARED_LINE,
        ]
    );
}

#[test]
fn a_cleared_result_for_a_tool_there_never_was_reads_as_a_commands_does() {
    let mut lines = first_prompt();
    let unknown = Block::ToolCall {
        id: "call_1".to_owned(),
        name: "bash".to_owned(),
        input: json!({}),
    };
    push(&mut lines, reply(StopReason::ToolUse, vec![unknown]));
    push(&mut lines, finished("call_1", ToolStatus::Rejected, "no"));
    let through = lines.last().unwrap().seq;
    push(&mut lines, cleared(through));

    assert_eq!(shown_once_cleared(&lines), [CLEARED_LINE]);
}

/// The results of the picture record's request once `count` of its lines are there.
fn results_with_pictures(count: usize) -> Vec<ToolResult> {
    build_request(&lines_of(PICTURE_RECORD)[..count])
        .expect("the lines make a request")
        .messages
        .into_iter()
        .filter_map(|message| match message {
            Message::ToolResults { results } => Some(results),
            Message::User { .. } | Message::Assistant { .. } => None,
        })
        .flatten()
        .collect()
}

fn files_of(result: &ToolResult) -> Vec<&str> {
    let pictures = result.pictures.iter();
    pictures
        .map(|picture| picture.saved.file.as_str())
        .collect()
}

#[test]
fn a_picture_goes_with_its_result_until_its_copy_is_missing() {
    let before = results_with_pictures(10);
    assert_eq!(files_of(&before[0]), ["outputs/4-1.jpg"]);
    assert_eq!(files_of(&before[1]), ["outputs/8-1.png"]);

    let after = results_with_pictures(11);
    assert_eq!(files_of(&after[0]), Vec::<&str>::new());
    assert_eq!(
        after[0].output,
        "shots/checkout.png: picture, 2880x1800, shown to you at 1385x866.\n\
         [The saved copy of this picture is gone or was changed, so it can't be shown. Open the \
         file again if you need it.]"
    );
    assert_eq!(after[1], before[1]);
}

#[test]
fn a_reply_between_a_picture_and_the_line_that_it_is_missing_is_marked() {
    let marks = |count: usize| -> Vec<bool> {
        let request = build_request(&lines_of(PICTURE_RECORD)[..count]).unwrap();
        let messages = request.messages.into_iter();
        messages
            .filter_map(|message| match message {
                Message::Assistant {
                    earlier_changed, ..
                } => Some(earlier_changed),
                Message::User { .. } | Message::ToolResults { .. } => None,
            })
            .collect()
    };
    assert_eq!(marks(10), [false, false]);
    // The first reply asked for the picture.
    assert_eq!(marks(11), [false, true]);
}

#[test]
fn a_request_has_another_hash_when_a_picture_has_other_bytes() {
    let mut lines = lines_of(PICTURE_RECORD);
    lines.truncate(6);
    let hash = request_sha256(&build_request(&lines).unwrap());
    let Entry::ToolCallFinished { pictures, .. } = &mut lines[5].entry else {
        panic!("the last line is the result");
    };
    pictures[0].sha256 = "d".repeat(64);
    assert_ne!(request_sha256(&build_request(&lines).unwrap()), hash);
}

#[test]
fn a_cleared_result_shows_no_picture() {
    let mut result = results_with_pictures(10).remove(0);
    assert_eq!(result.shown_pictures(), result.pictures);
    result.cleared = true;
    assert_eq!(result.shown_pictures(), []);
}

/// Adds the change to a model with `id` that reads pictures or not.
fn change_model(lines: &mut Vec<Line>, id: &str, reads_pictures: Option<bool>) {
    let mut settings = profile_now(lines).expect("line 0 is the manifest").clone();
    id.clone_into(&mut settings.model.id);
    settings.model.reads_pictures = reads_pictures;
    let change = SessionChange {
        profile: Some(Box::new(ChangedProfile::new(settings, None))),
        ..SessionChange::default()
    };
    push(lines, Entry::SessionChanged(Box::new(change)));
}

/// Whether each reply of the request goes with the model's own copy, and the ids of all calls and
/// of all results, in order.
fn copies_and_ids(lines: &[Line]) -> (Vec<bool>, Vec<String>, Vec<String>) {
    let (mut copies, mut calls, mut answers) = (Vec::new(), Vec::new(), Vec::new());
    for message in build_request(lines)
        .expect("the lines make a request")
        .messages
    {
        match message {
            Message::Assistant {
                blocks,
                provider_content,
                ..
            } => {
                copies.push(provider_content.is_some());
                calls.extend(blocks.into_iter().filter_map(|block| match block {
                    Block::ToolCall { id, .. } | Block::MalformedToolCall { id, .. } => Some(id),
                    Block::Text { .. } => None,
                }));
            }
            Message::ToolResults { results } => {
                answers.extend(results.into_iter().map(|result| result.call_id));
            }
            Message::User { .. } => {}
        }
    }
    (copies, calls, answers)
}

#[test]
fn another_models_replies_lose_its_own_copy_and_get_call_ids_from_their_place() {
    let mut lines = lines_of(PICTURE_RECORD);
    let own = copies_and_ids(&lines);
    assert_eq!(own.0, [true, true, true]);
    assert_eq!(own.1, ["call_1", "call_2"]);

    change_model(&mut lines, "example-model-2", Some(true));
    let (copies, calls, answers) = copies_and_ids(&lines);
    assert_eq!(copies, [false, false, false]);
    assert_eq!(calls, ["h00000001", "h00000002"]);
    assert_eq!(answers, calls);

    // The first model gets its own replies back whole.
    change_model(&mut lines, "example-model-1", Some(true));
    assert_eq!(copies_and_ids(&lines), own);
}

#[test]
fn a_reply_that_the_new_model_gave_goes_back_to_it_whole() {
    let mut lines = lines_of(PICTURE_RECORD);
    change_model(&mut lines, "example-model-2", Some(true));
    marks_after_one_more_reply(&mut lines);
    assert_eq!(copies_and_ids(&lines).0, [false, false, false, true]);
}

#[test]
fn an_id_that_another_model_used_twice_becomes_two() {
    let mut lines = lines_of(PICTURE_RECORD);
    for line in &mut lines {
        match &mut line.entry {
            Entry::AssistantMessage { blocks, .. } => {
                let twin = blocks.first().cloned();
                for block in blocks.iter_mut() {
                    if let Block::ToolCall { id, .. } = block {
                        "functions.view:0".clone_into(id);
                    }
                }
                // Two calls in one reply, of which the second has an id of its own.
                if line.seq == 3
                    && let Some(Block::ToolCall { name, input, .. }) = twin
                {
                    let id = "functions.view:1".to_owned();
                    blocks.push(Block::ToolCall { id, name, input });
                }
            }
            Entry::ToolCallStarted { call_id, .. } | Entry::ToolCallFinished { call_id, .. } => {
                "functions.view:0".clone_into(call_id);
            }
            _ => {}
        }
    }
    let mut second = lines[5].clone();
    if let Entry::ToolCallFinished { call_id, .. } = &mut second.entry {
        "functions.view:1".clone_into(call_id);
    }
    // The record keeps its chain: the second result goes right after the first.
    second.parent = Some(5);
    lines.insert(6, second);
    for (place, line) in lines.iter_mut().enumerate().skip(6) {
        line.seq = place as u64;
        line.parent = Some(place as u64 - 1);
    }
    change_model(&mut lines, "example-model-2", Some(true));

    let (_, calls, answers) = copies_and_ids(&lines);

    assert_eq!(calls, ["h00000001", "h00000002", "h00000003"]);
    assert_eq!(answers, calls);
}

#[test]
fn a_reply_counts_as_another_models_by_id_address_and_format() {
    let changes: [fn(&mut ModelSettings); 4] = [
        |model| "example-model-2".clone_into(&mut model.id),
        |model| model.base_url = Some("http://localhost:9090/v1".to_owned()),
        |model| model.provider = Provider::OpenaiResponses,
        |model| model.effort = None,
    ];
    let own = changes.map(|change| {
        let mut lines = lines_of(PICTURE_RECORD);
        let mut settings = profile_now(&lines).unwrap().clone();
        change(&mut settings.model);
        let change = SessionChange {
            profile: Some(Box::new(ChangedProfile::new(settings, None))),
            ..SessionChange::default()
        };
        push(&mut lines, Entry::SessionChanged(Box::new(change)));
        copies_and_ids(&lines).0[0]
    });
    assert_eq!(own, [false, false, false, true]);
}

#[test]
fn a_model_that_reads_no_pictures_gets_a_line_for_each_and_one_that_does_gets_them_back() {
    let mut lines = lines_of(PICTURE_RECORD);
    let shown = |lines: &[Line]| -> Vec<ToolResult> {
        let messages = build_request(lines).unwrap().messages.into_iter();
        messages
            .filter_map(|message| match message {
                Message::ToolResults { results } => Some(results),
                Message::User { .. } | Message::Assistant { .. } => None,
            })
            .flatten()
            .collect()
    };
    let before = shown(&lines);
    assert_eq!(files_of(&before[1]), ["outputs/8-1.png"]);

    for unread in [Some(false), None] {
        change_model(&mut lines, "example-model-2", unread);
        let results = shown(&lines);
        assert_eq!(files_of(&results[1]), Vec::<&str>::new());
        assert_eq!(
            results[1].output,
            format!(
                "{}\n[You can't read pictures, so this one is left out. Its copy is in \
                 $HALTER_OUTPUTS/8-1.png]",
                before[1].output
            )
        );
        // The copy that is gone keeps the line that says so.
        assert_eq!(results[0].output, before[0].output);
    }

    change_model(&mut lines, "example-model-3", Some(true));
    assert_eq!(files_of(&shown(&lines)[1]), ["outputs/8-1.png"]);
}

#[test]
fn a_line_with_its_name_stands_for_each_picture_of_a_message_that_the_model_can_not_read() {
    let mut lines = lines_of(PICTURE_RECORD);
    let picture = lines
        .iter()
        .find_map(|line| match &line.entry {
            Entry::ToolCallFinished { pictures, .. } => pictures.first().cloned(),
            _ => None,
        })
        .unwrap();
    let mut message = prompt(2, "Look at @bar.png.");
    let Entry::PromptStarted { attached, .. } = &mut message else {
        panic!("{message:?}");
    };
    attached.push(MessageFile {
        path: "bar.png".to_owned(),
        bytes: 900,
        sha256: picture.source_sha256.clone(),
        original: None,
        kind: MessageFileKind::Picture {
            picture: Some(SavedPicture {
                file: "outputs/attached-1.png".to_owned(),
                ..picture
            }),
        },
    });
    push(&mut lines, message);
    let last = |lines: &[Line]| match build_request(lines).unwrap().messages.pop() {
        Some(Message::User { text, pictures }) => (text, pictures.len()),
        other => panic!("{other:?}"),
    };
    assert_eq!(last(&lines), ("Look at @bar.png.".to_owned(), 1));

    change_model(&mut lines, "example-model-2", Some(false));

    let line = "\"bar.png\": [You can't read pictures, so this one is left out. Its copy is in \
                $HALTER_OUTPUTS/attached-1.png]";
    assert_eq!(last(&lines), (format!("Look at @bar.png.\n{line}"), 0));
}

/// Adds one more prompt with its answer, and returns whether each reply of the next request is
/// marked as given before something changed.
fn marks_after_one_more_reply(lines: &mut Vec<Line>) -> Vec<bool> {
    let reply = lines
        .iter()
        .rfind(|line| matches!(line.entry, Entry::AssistantMessage { .. }))
        .expect("the record has a reply")
        .entry
        .clone();
    push(lines, prompt(2, "go on"));
    push(lines, reply);
    marks(lines)
}

fn marks(lines: &[Line]) -> Vec<bool> {
    let request = build_request(lines).expect("the lines make a request");
    let messages = request.messages.into_iter();
    messages
        .filter_map(|message| match message {
            Message::Assistant {
                earlier_changed, ..
            } => Some(earlier_changed),
            Message::User { .. } | Message::ToolResults { .. } => None,
        })
        .collect()
}

#[test]
fn the_replies_before_more_tools_came_are_marked_also_once_that_was_rewound() {
    let mut lines = lines_of(RECORD);
    let before = marks(&lines);
    assert_eq!(before, vec![false; 3]);
    let last = lines.last().expect("the record has lines").seq;

    let more = MoreTools {
        prompt_end: Some("You have a page tool.".to_owned()),
        ..MoreTools::default()
    };
    let come = Entry::SessionChanged(Box::new(SessionChange {
        more_tools: Some(Box::new(more)),
        ..SessionChange::default()
    }));
    push(&mut lines, come.clone());
    let mut expected = vec![true; before.len()];
    expected.push(false);
    let mut on_another_branch = lines.clone();
    assert_eq!(marks_after_one_more_reply(&mut lines), expected);
    push(&mut lines, come);
    assert_eq!(marks(&lines), vec![true; expected.len()]);

    // The tools stay when the conversation goes back to before they came.
    let next = on_another_branch.len();
    marks_after_one_more_reply(&mut on_another_branch);
    on_another_branch[next].parent = Some(last);
    assert_eq!(marks(&on_another_branch), expected);
}

#[test]
fn a_reply_is_marked_when_its_model_saw_the_pictures_otherwise_than_now() {
    let mut lines = lines_of(PICTURE_RECORD);
    let mut with_a_picture_in_the_prompt = lines.clone();
    change_model(
        &mut with_a_picture_in_the_prompt,
        "example-model-1",
        Some(false),
    );
    assert_eq!(marks(&with_a_picture_in_the_prompt), [true, true, true]);
    let Entry::PromptStarted { attached, .. } = &mut lines[1].entry else {
        panic!("{:?}", lines[1]);
    };
    attached.clear();
    change_model(&mut lines, "example-model-1", Some(false));
    // The first reply came before any picture, and the last one saw what is sent now.
    let left_out = [false, true, true, false];
    assert_eq!(marks_after_one_more_reply(&mut lines), left_out);

    // Another change that leaves the pictures as they are marks nothing more.
    change_model(&mut lines, "example-model-1", None);
    assert_eq!(marks(&lines), left_out);

    // The pictures are back, so it is the last reply that saw something else. The second is still
    // marked for the picture that went missing after it.
    change_model(&mut lines, "example-model-1", Some(true));
    assert_eq!(marks(&lines), [false, true, false, true]);
}

#[test]
fn a_cleared_picture_leaves_a_line_with_its_saved_copy_and_marks_the_replies_before_that() {
    let mut lines = lines_of(PICTURE_RECORD);
    lines.truncate(12);
    let clear = |lines: &mut Vec<Line>, through_seq: u64| {
        let seq = lines.len() as u64;
        lines.push(Line {
            seq,
            parent: Some(seq - 1),
            ts: lines[0].ts,
            entry: Entry::PicturesCleared {
                through_seq,
                pictures: 1,
            },
        });
    };
    let read = |lines: &[Line]| {
        let request = build_request(lines).unwrap();
        let Message::User { text, pictures } = &request.messages[0] else {
            panic!("the prompt comes first");
        };
        let changed: Vec<bool> = request
            .messages
            .iter()
            .filter_map(|message| match message {
                Message::Assistant {
                    earlier_changed, ..
                } => Some(*earlier_changed),
                Message::User { .. } | Message::ToolResults { .. } => None,
            })
            .collect();
        (text.clone(), pictures.len(), changed)
    };

    let (before, shown, _) = read(&lines[..3]);
    assert_eq!(shown, 1);
    let line = "\n\"shots/wanted.png\": [Old picture cleared to save context. View $HALTER_OUTPUTS/attached-\
                eeeeeeeeeeeeeeee.png if you need it.]";
    // The last line clears the prompt's picture, after both replies.
    let text = format!("{before}{line}");
    assert_eq!(read(&lines), (text.clone(), 0, vec![true, true]));

    // A later clear changes nothing about what an earlier one took.
    let reply = lines_of(PICTURE_RECORD).remove(13);
    assert!(matches!(reply.entry, Entry::AssistantMessage { .. }));
    lines.push(Line {
        seq: 12,
        parent: Some(11),
        ..reply
    });
    clear(&mut lines, 1);
    assert_eq!(read(&lines), (text.clone(), 0, vec![true, true, false]));
    clear(&mut lines, 9);
    assert_eq!(read(&lines), (text, 0, vec![true, true, true]));
    let request = build_request(&lines).unwrap();
    let Message::ToolResults { results } = &request.messages[4] else {
        panic!("the second result");
    };
    assert_eq!(results[0].pictures, []);
    assert!(results[0].output.ends_with(
        "\n[Old picture cleared to save context. View $HALTER_OUTPUTS/8-1.png if you need it.]"
    ));
}

#[test]
fn a_cleared_result_of_a_picture_names_its_saved_copy() {
    let mut lines = lines_of(PICTURE_RECORD);
    lines.truncate(10);
    let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    let mut view = manifest.tools[0].clone();
    view.name = "view".to_owned();
    manifest.tools.push(view);
    lines.push(Line {
        seq: 10,
        parent: Some(9),
        ts: lines[0].ts,
        entry: Entry::ContextCleared {
            through_seq: 9,
            results: 2,
            bytes: 100,
        },
    });
    let shown = |lines: &[Line]| -> Vec<String> {
        let messages = build_request(lines).unwrap().messages.into_iter();
        messages
            .filter_map(|message| match message {
                Message::ToolResults { results } => Some(results[0].shown().to_owned()),
                Message::User { .. } | Message::Assistant { .. } => None,
            })
            .collect()
    };
    let named = |file: &str| {
        format!(
            "[Old tool output cleared to save context. What was saved of it is in \
             $HALTER_OUTPUTS/{file}]"
        )
    };
    assert_eq!(shown(&lines), [named("4-1.jpg"), named("8-1.png")]);
    lines.push(Line {
        seq: 11,
        parent: Some(10),
        ts: lines[0].ts,
        entry: Entry::PicturesMissing {
            files: vec!["outputs/4-1.jpg".to_owned()],
        },
    });
    let gone = "[Old tool output cleared to save context.]".to_owned();
    assert_eq!(shown(&lines), [gone, named("8-1.png")]);
}

fn job_call_started(call_id: &str, input: serde_json::Value) -> Entry {
    let mut entry = started(call_id);
    if let Entry::ToolCallStarted {
        name, input: given, ..
    } = &mut entry
    {
        "job".clone_into(name);
        **given = input;
    }
    entry
}

fn job_started(job: u32, call_id: &str) -> Entry {
    Entry::JobStarted {
        job,
        call_id: call_id.to_owned(),
        command: format!("make part{job}"),
        ports: Vec::new(),
        output_file: format!("outputs/job-{job}.txt"),
        workspace_before: None,
    }
}

fn job_ended(job: u32, ending: JobEnding) -> Entry {
    Entry::JobEnded {
        job,
        ending,
        ran_ms: Some(62_000),
        output_bytes: Some(0),
        network: None,
        workspace_after: None,
    }
}

const FAILED: JobEnding = JobEnding::Exited {
    exit_code: Some(2),
    signal: None,
};

/// A session in which the calls `call_1` and `call_2` started two jobs that run on.
fn two_jobs() -> Vec<Line> {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    let calls = vec![call("call_1"), call("call_2")];
    push(&mut lines, reply(StopReason::ToolUse, calls));
    for (job, call_id) in [(1, "call_1"), (2, "call_2")] {
        push(
            &mut lines,
            job_call_started(call_id, json!({"action": "start"})),
        );
        push(&mut lines, job_started(job, call_id));
        push(
            &mut lines,
            finished(call_id, ToolStatus::Completed, "running"),
        );
    }
    lines
}

/// The user messages of the request after `lines`, without the first prompt.
fn told_after(lines: &[Line]) -> Vec<String> {
    let messages = messages_after_prompt(lines);
    let texts = messages.into_iter().filter_map(|message| match message {
        Message::User { text, .. } => Some(text),
        _ => None,
    });
    texts.collect()
}

const FIRST_ENDED: &str = "Halter: job 1 (make part1) ended after 1m 2s with exit code 2. Wait for \
    it to get its output.";

#[test]
fn the_end_of_a_job_is_told_unless_the_result_of_a_call_about_it_does() {
    for (waited_for, status, told) in [
        (1, ToolStatus::Completed, &[][..]),
        (2, ToolStatus::Completed, &[FIRST_ENDED]),
        // Halter stopped before the call got its result, so the result says nothing of the job.
        (1, ToolStatus::Unknown, &[FIRST_ENDED]),
    ] {
        let mut lines = two_jobs();
        push(&mut lines, turn(2));
        push(&mut lines, reply(StopReason::ToolUse, vec![call("call_3")]));
        let wait = json!({"action": "wait", "job": waited_for});
        push(&mut lines, job_call_started("call_3", wait));
        push(&mut lines, job_ended(1, FAILED));
        push(&mut lines, finished("call_3", status, "the result"));
        assert_eq!(told_after(&lines), told, "{waited_for} {status:?}");
        assert!(matches!(
            messages_after_prompt(&lines).last(),
            Some(Message::User { .. } | Message::ToolResults { .. })
        ));
    }
}

#[test]
fn a_job_that_ends_as_it_starts_is_told_of_by_the_starts_result_only() {
    let mut lines = first_prompt();
    push(&mut lines, turn(1));
    push(&mut lines, reply(StopReason::ToolUse, vec![call("call_1")]));
    push(
        &mut lines,
        job_call_started("call_1", json!({"action": "start"})),
    );
    push(&mut lines, job_started(1, "call_1"));
    push(&mut lines, job_ended(1, FAILED));
    push(
        &mut lines,
        finished("call_1", ToolStatus::Completed, "it ended"),
    );
    assert_eq!(told_after(&lines), Vec::<String>::new());
}

#[test]
fn a_job_that_somebody_stopped_is_told_of_without_its_output() {
    let mut lines = two_jobs();
    push(&mut lines, job_ended(2, JobEnding::StoppedByUser));
    assert_eq!(
        told_after(&lines),
        ["Halter: job 2 (make part2) was stopped by the user after 1m 2s."]
    );
}

#[test]
fn a_job_whose_start_was_taken_back_is_not_told_of() {
    let mut lines = first_prompt();
    push(&mut lines, job_ended(1, FAILED));
    assert_eq!(told_after(&lines), Vec::<String>::new());
}
