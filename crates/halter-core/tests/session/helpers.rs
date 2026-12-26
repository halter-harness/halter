//! Sessions whose model asks a helper: what the helper is told, what it may do, how it is stopped
//! and what the record says of it.

#![expect(
    clippy::unwrap_used,
    reason = "the helpers belong to the tests, where a panic is a failed test"
)]

use halter_core::added_tool::AddedTool;
use halter_core::helper::{Helper, HelperTool, SharedModel};
use halter_core::helper_run::{HelperOutcome, HelperRole};
use halter_core::manifest::Manifest;
use halter_core::nested_git::{GitFinding, GitFindings};
use halter_core::policy::{PolicyRule, SourcedRule};
use halter_core::record::read_lines;

use super::*;

const INSTRUCTIONS: &str = "Find what the question asks for, and answer with the file and line.";

const QUESTION: &str = "Where are two dates subtracted?";

/// What one reply of the tests' models costs at the prices of the tests' profile: 1,000 input
/// tokens at $0.50 per million, 2,000 from the cache at $0.05, 300 into it at $0.60 and 100 output
/// tokens at $2.
const REPLY_USD: f64 = 0.000_98;

type Reply = Result<ModelReply, ModelFailure>;

fn helper(model: impl ModelClient + Send + Sync + 'static) -> Helper {
    Helper {
        role: HelperRole::Explorer,
        profile: Profile::from_toml(PROFILE).unwrap(),
        model: SharedModel::new(model),
        instructions: INSTRUCTIONS.to_owned(),
        max_turns: 20,
    }
}

/// The tool `explore`, which asks `helper` and gives it 60 seconds.
fn explore(helper: Helper) -> AddedTool {
    let tool = HelperTool {
        name: "explore".to_owned(),
        description: "Ask about the code.".to_owned(),
        question: "Everything it has to know.".to_owned(),
        limit: Duration::from_mins(1),
    };
    tool.asking(helper)
}

fn asks(id: &str) -> Block {
    call(id, "explore", json!({"question": QUESTION}))
}

/// A model that asks the helper once, then says it is done.
fn asks_once() -> ScriptedModel {
    ScriptedModel::new(vec![
        reply(StopReason::ToolUse, vec![asks("call_1")]),
        done("all done"),
    ])
}

fn runs(id: &str, command: &str) -> Reply {
    reply(StopReason::ToolUse, vec![shell(id, command)])
}

fn start_with(
    setup: SessionSetup<ManualClock>,
    helper: Helper,
    model: impl ModelClient + Send + Sync + 'static,
) -> Running {
    let setup = SessionSetup {
        added_tools: vec![explore(helper)],
        ..setup
    };
    let handle = start(setup, "fix the dates".to_owned(), model, None).unwrap();
    Running {
        handle,
        events: Vec::new(),
    }
}

/// Runs a session whose model asks a helper that answers with `script`, under `limits`.
async fn asked(script: Vec<Reply>, limits: Limits) -> (Ended, ScriptedModel, Scratch) {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(script);
    let setup = setup(&scratch, limits, &clock());
    let running = start_with(setup, helper(model.clone()), asks_once());
    (running.end().await, model, scratch)
}

/// The record of the session's helper number `number`.
fn own_record(scratch: &Scratch, number: u32) -> Vec<Line> {
    let folder = scratch.sessions().join(SESSION).join("helpers");
    read_lines(&folder, &number.to_string()).unwrap()
}

/// What the record says of the end of each helper: how, its turns and its cost.
fn helper_ends(lines: &[Line]) -> Vec<(HelperOutcome, u32, Option<f64>)> {
    let ended = |line: &Line| match &line.entry {
        Entry::HelperEnded { outcome, used, .. } => {
            Some((outcome.clone(), used.turns, used.cost_usd))
        }
        _ => None,
    };
    lines.iter().filter_map(ended).collect()
}

fn ended(end: EndReason) -> HelperOutcome {
    HelperOutcome::Ended { end }
}

/// The status and the text of the result of each call in `lines`.
fn results_in(lines: &[Line]) -> Vec<(ToolStatus, &str)> {
    let mut results = Vec::new();
    for line in lines {
        if let Entry::ToolCallFinished { status, output, .. } = &line.entry {
            results.push((*status, output.as_str()));
        }
    }
    results
}

#[track_caller]
fn assert_costs(found: Option<f64>, replies: f64) {
    let found = found.unwrap();
    assert!((found - replies * REPLY_USD).abs() < 1e-9, "{found}");
}

/// Runs a session whose calls print 15,000 characters each, with `first` before them, and returns the
/// numbers of the results that remind it of the explorer.
async fn reminded_in(first: Vec<Block>, has_explorer: bool) -> Vec<(usize, String)> {
    let scratch = Scratch::new();
    let reads = "head -c 15000 /dev/zero | tr '\\0' x";
    let mut script = Vec::new();
    if !first.is_empty() {
        script.push(reply(StopReason::ToolUse, first));
    }
    script.extend((0..6).map(|number| runs(&format!("read_{number}"), reads)));
    script.push(done("all done"));
    let mut setup = setup(&scratch, limits(), &clock());
    if has_explorer {
        setup.added_tools = vec![explore(helper(ScriptedModel::new(vec![done("here")])))];
    }
    let handle = start(setup, "read".to_owned(), ScriptedModel::new(script), None).unwrap();
    let running = Running {
        handle,
        events: Vec::new(),
    };
    let lines = running.end().await.lines;
    let results = results_in(&lines);
    let reminders = results.iter().enumerate().filter_map(|(at, (_, text))| {
        let said = text.split_once("Halter: you have read ")?.1;
        Some((at, said.to_owned()))
    });
    reminders.collect()
}

#[tokio::test]
async fn a_lot_of_reading_brings_one_reminder_of_the_explorer() {
    let reminders = reminded_in(Vec::new(), true).await;
    assert_eq!(reminders.len(), 1, "{reminders:?}");
    let (at, said) = &reminders[0];
    assert_eq!(*at, 2);
    assert!(said.starts_with("45,0"), "{said}");
    assert!(said.ends_with("give the rest to `explore`, with what you know so far."));
}

#[tokio::test]
async fn nothing_reminds_a_prompt_that_asked_an_explorer_or_a_session_without_one() {
    assert_eq!(reminded_in(vec![asks("call_1")], true).await, []);
    assert_eq!(reminded_in(Vec::new(), false).await, []);
}

#[tokio::test]
async fn a_helper_knows_only_its_instructions_and_the_question_and_its_answer_is_the_result() {
    let script = vec![
        runs("h1", "grep -n 'end - start' src/dates.py"),
        done("src/dates.py:2 subtracts them."),
    ];
    let (session, model, scratch) = asked(script, limits()).await;

    assert_eq!(session.end, EndReason::Completed);
    let answer = "src/dates.py:2 subtracts them.".to_owned();
    assert_eq!(
        session.results(),
        [("call_1".to_owned(), ToolStatus::Completed, answer)]
    );
    let first = &model.requests()[0];
    assert_eq!(first.system, format!("{INSTRUCTIONS}\n"));
    let question = Message::User {
        text: QUESTION.to_owned(),
        pictures: Vec::new(),
    };
    assert_eq!(first.messages, [question]);
    let tools: Vec<&str> = first.tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(tools, ["shell"]);
    let own = own_record(&scratch, 1);
    let found = "2:    return end - start\n";
    assert!(results_in(&own)[0].1.contains(found), "{own:?}");
}

#[tokio::test]
async fn a_helpers_lines_stand_inside_its_call_and_its_cost_but_not_its_turns_is_the_sessions() {
    let script = vec![runs("h1", "true"), done("nothing")];
    let (session, _, scratch) = asked(script, limits()).await;

    let types: Vec<String> = checking::types(&session.lines);
    let start = types.iter().position(|name| name == "tool_call_started");
    let lines = &types[start.unwrap()..][..4];
    let expected = [
        "tool_call_started",
        "helper_started",
        "helper_ended",
        "tool_call_finished",
    ];
    assert_eq!(lines, expected);
    // Nothing keeps a helper from writing where there is no sandbox, whatever its role.
    let may_write = |line: &Line| {
        matches!(
            line.entry,
            Entry::ToolCallStarted {
                cannot_write_workspace: false,
                ..
            }
        )
    };
    assert!(session.lines.iter().any(may_write));
    let started = session.lines.iter().find_map(|line| match &line.entry {
        Entry::HelperStarted {
            helper,
            role,
            model,
            call_id,
            record,
            ..
        } => Some((*helper, *role, model.as_str(), call_id.as_deref(), record)),
        _ => None,
    });
    let (number, role, model, call_id, record) = started.unwrap();
    assert_eq!((number, role), (1, HelperRole::Explorer));
    assert_eq!((model, call_id), ("example-model-1", Some("call_1")));
    let record = scratch.sessions().join(SESSION).join(record);
    assert!(record.is_file(), "{}", record.display());

    let ends = helper_ends(&session.lines);
    assert_eq!((&ends[0].0, ends[0].1), (&ended(EndReason::Completed), 2));
    assert_costs(ends[0].2, 2.0);
    let Entry::PromptEnded {
        prompt_totals,
        session_totals,
        helper_totals,
        ..
    } = &session.lines.last().unwrap().entry
    else {
        panic!("the last line ends the prompt");
    };
    assert_eq!(prompt_totals.turns, 2);
    assert_costs(prompt_totals.cost_usd, 4.0);
    assert_costs(session_totals.cost_usd, 4.0);
    let helpers = helper_totals.as_ref().unwrap();
    assert_eq!(helpers.turns, 2);
    assert_costs(helpers.cost_usd, 2.0);
}

#[tokio::test]
async fn a_helper_can_use_no_tool_but_the_shell() {
    let edit = json!({"path": "src/dates.py", "old_text": "end", "new_text": "END"});
    let calls = vec![call("h1", "edit", edit), asks("h2")];
    let script = vec![reply(StopReason::ToolUse, calls), done("nothing")];
    let (session, _, scratch) = asked(script, limits()).await;

    assert_eq!(session.end, EndReason::Completed);
    let own = own_record(&scratch, 1);
    let no_tool = |name: &str| format!("there is no tool named \"{name}\"; the tools are shell");
    assert_eq!(
        results_in(&own),
        [
            (ToolStatus::Rejected, no_tool("edit").as_str()),
            (ToolStatus::Rejected, no_tool("explore").as_str()),
        ]
    );
    let dates = fs::read_to_string(scratch.workspace().join("src/dates.py")).unwrap();
    assert_eq!(dates, DATES);
}

#[tokio::test]
async fn a_helpers_command_that_needs_a_yes_is_refused_and_nobody_is_asked() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![runs("h1", "touch deployed"), done("refused")]);
    let mut setup = setup(&scratch, limits(), &clock());
    setup.policy.rules.push(SourcedRule {
        rule: PolicyRule::Ask(vec!["touch".to_owned()]),
        from: "/home/example/.halter/policy.toml".into(),
    });
    let session = start_with(setup, helper(model.clone()), asks_once())
        .end()
        .await;

    assert_eq!(session.end, EndReason::Completed);
    assert!(!scratch.workspace().join("deployed").exists());
    let asked = |line: &Line| matches!(line.entry, Entry::ApprovalRequested { .. });
    assert!(!session.lines.iter().any(asked));
    let own = own_record(&scratch, 1);
    assert_eq!(results_in(&own)[0].0, ToolStatus::RefusedByBoundary);
    let Message::ToolResults { results } = model.requests()[1].messages.last().unwrap().clone()
    else {
        panic!("the helper is told of the refusal");
    };
    assert!(
        results[0].output.contains("nobody to approve it"),
        "{results:?}"
    );
}

/// The status of the first command of a helper that runs `command` in the session of `setup`.
async fn status_of(
    scratch: &Scratch,
    setup: SessionSetup<ManualClock>,
    command: &str,
) -> ToolStatus {
    let model = ScriptedModel::new(vec![runs("h1", command), done("tried it")]);
    let session = start_with(setup, helper(model), asks_once()).end().await;
    assert_eq!(session.end, EndReason::Completed);
    results_in(&own_record(scratch, 1))[0].0
}

#[tokio::test]
async fn with_no_sandbox_a_helper_runs_an_unreadable_command_only_where_the_session_would_not_ask()
{
    for (when_asked, expected) in [
        (WhenAsked::Ask, ToolStatus::RefusedByBoundary),
        (WhenAsked::Allow, ToolStatus::RefusedByBoundary),
        (WhenAsked::Refuse, ToolStatus::Completed),
    ] {
        let scratch = Scratch::new();
        let mut setup = setup(&scratch, limits(), &clock());
        setup.when_asked = when_asked;
        let status = status_of(&scratch, setup, "eval \"$(echo true)\"").await;
        assert_eq!(status, expected, "{when_asked:?}");
    }
}

#[tokio::test]
async fn a_helper_deletes_no_file_that_the_session_would_ask_about() {
    for (off, expected, is_left) in [
        (
            CheckpointsOff::GitMissing,
            ToolStatus::RefusedByBoundary,
            true,
        ),
        (CheckpointsOff::Flag, ToolStatus::Completed, false),
    ] {
        let scratch = Scratch::new();
        let mut setup = setup(&scratch, limits(), &clock());
        setup.checkpoints = CheckpointSetup::Off(off);
        let status = status_of(&scratch, setup, "rm -rf src").await;
        assert_eq!(status, expected);
        assert_eq!(scratch.workspace().join("src").exists(), is_left);
    }
}

#[tokio::test]
async fn a_helper_stops_when_the_session_has_spent_all_it_may() {
    let script = vec![
        runs("h1", "true"),
        runs("h2", "true"),
        runs("h3", "true"),
        done("never sent"),
    ];
    // The session's first reply leaves room for one more and a part of a second.
    let capped = Limits {
        max_cost_usd: Some(2.5 * REPLY_USD),
        ..limits()
    };
    let (session, model, _) = asked(script, capped).await;

    assert_eq!(model.requests().len(), 2);
    let ends = helper_ends(&session.lines);
    assert_eq!((&ends[0].0, ends[0].1), (&ended(EndReason::CostCap), 2));
    let expected = "The helper stopped before it was done: it has spent all it may.";
    assert_eq!(session.results()[0].1, ToolStatus::Failed);
    assert_eq!(session.results()[0].2, expected);
    assert_eq!(session.end, EndReason::CostCap);
}

#[tokio::test]
async fn no_helper_starts_when_its_cost_could_not_be_counted_against_the_cap() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![done("never sent")]);
    let mut unpriced = helper(model.clone());
    unpriced.profile.price_usd_per_million_tokens = None;
    let capped = Limits {
        max_cost_usd: Some(1.0),
        ..limits()
    };
    let setup = setup(&scratch, capped, &clock());
    let session = start_with(setup, unpriced, asks_once()).end().await;

    assert_eq!(session.end, EndReason::Completed);
    let (_, status, text) = &session.results()[0];
    assert_eq!(*status, ToolStatus::Failed);
    assert!(text.starts_with("No helper was started: "), "{text}");
    assert_eq!(model.requests().len(), 0);
    assert!(!scratch.record().contains("helper_started"));
}

#[tokio::test]
async fn a_call_with_no_question_starts_no_helper() {
    let scratch = Scratch::new();
    let calls = vec![
        call("call_1", "explore", json!({})),
        call("call_2", "explore", json!({"question": " "})),
        call("call_3", "explore", json!({"question": 1})),
    ];
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, calls), done("all done")]);
    let setup = setup(&scratch, limits(), &clock());
    let session = start_with(setup, helper(SilentModel), model).end().await;

    let statuses: Vec<ToolStatus> = session.results().iter().map(|result| result.1).collect();
    assert_eq!(statuses, [ToolStatus::Failed; 3]);
    assert_eq!(helper_ends(&session.lines), []);
}

#[tokio::test]
async fn a_helper_that_used_all_its_turns_hands_over_the_last_it_wrote() {
    let scratch = Scratch::new();
    let blocks = vec![say("It is not in the tests."), shell("h1", "true")];
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, blocks)]);
    let short = Helper {
        max_turns: 1,
        ..helper(model)
    };
    let setup = setup(&scratch, limits(), &clock());
    let session = start_with(setup, short, asks_once()).end().await;

    assert_eq!(session.end, EndReason::Completed);
    let (_, status, text) = &session.results()[0];
    assert_eq!(*status, ToolStatus::Failed);
    let expected = "The helper stopped before it was done: it used all its turns. The last it wrote \
                    was:\nIt is not in the tests.";
    assert_eq!(text, expected);
}

#[tokio::test]
async fn a_helper_gets_the_tools_time_and_no_more_than_the_prompt_has_left() {
    for (prompt_seconds, helper_seconds) in [(7200, 60), (40, 40)] {
        let scratch = Scratch::new();
        let clock = clock();
        let short = Limits {
            max_seconds: prompt_seconds,
            ..limits()
        };
        let setup = setup(&scratch, short, &clock);
        let mut running = start_with(setup, helper(SilentModel), asks_once());
        running
            .line_where(|entry| matches!(entry, Entry::HelperStarted { .. }))
            .await;
        let limit = Duration::from_secs(helper_seconds);
        within_3_seconds(clock.advance_through_sleep(limit)).await;
        let session = running.end().await;
        let ends = helper_ends(&session.lines);
        assert_eq!(ends[0].0, ended(EndReason::TimeCap));
    }
}

#[tokio::test]
async fn a_cancel_stops_the_helper_and_its_command() {
    let scratch = Scratch::new();
    let ready = NamedPipe::new(&scratch, "ready");
    let model = ScriptedModel::new(vec![runs("h1", &ready.then_sleep()), done("never sent")]);
    let setup = setup(&scratch, limits(), &clock());
    let running = start_with(setup, helper(model.clone()), asks_once());

    ready.closed().await;
    running.handle.commands.send(Command::Cancel).await.unwrap();
    let session = running.end().await;

    assert_eq!(session.end, EndReason::Cancelled);
    let ends = helper_ends(&session.lines);
    assert_eq!((&ends[0].0, ends[0].1), (&ended(EndReason::Cancelled), 1));
    let (_, status, text) = &session.results()[0];
    assert_eq!(*status, ToolStatus::Cancelled);
    assert_eq!(text, "The user stopped the helper.");
    let own = own_record(&scratch, 1);
    assert_eq!(results_in(&own)[0].0, ToolStatus::Cancelled);
    assert!(matches!(
        own.last().unwrap().entry,
        Entry::PromptEnded { .. }
    ));
    assert_eq!(model.requests().len(), 1);
}

#[tokio::test]
async fn a_message_that_comes_while_a_helper_runs_is_written_and_the_helper_never_sees_it() {
    let scratch = Scratch::new();
    let ready = NamedPipe::new(&scratch, "ready");
    let go_on = NamedPipe::new(&scratch, "go-on");
    let waits = format!(
        "echo > '{}'; cat '{}'",
        ready.0.display(),
        go_on.0.display()
    );
    let model = ScriptedModel::new(vec![runs("h1", &waits), done("found it")]);
    let setup = setup(&scratch, limits(), &clock());
    let mut running = start_with(setup, helper(model.clone()), asks_once());

    ready.closed().await;
    let message = Command::Message("leave the tests alone".to_owned());
    running.handle.commands.send(message).await.unwrap();
    running
        .line_where(|entry| matches!(entry, Entry::UserMessage { .. }))
        .await;
    fs::write(&go_on.0, "").unwrap();
    let session = running.end().await;

    assert_eq!(session.end, EndReason::Completed);
    assert_eq!(session.results()[0].2, "found it");
    let seen = format!("{:?}", model.requests());
    assert!(!seen.contains("leave the tests alone"), "{seen}");
}

#[tokio::test]
async fn no_command_gets_the_key_of_a_helpers_model() {
    let scratch = Scratch::new();
    // Cargo sets this one for each test, so a command would get it with nothing to hold it back.
    let shows_it = "echo \"[$CARGO_PKG_VERSION]\"";
    let model = ScriptedModel::new(vec![runs("h1", shows_it), done("nothing")]);
    let mut other = helper(model);
    other.profile.model.api_key_env = Some("CARGO_PKG_VERSION".to_owned());
    let own = ScriptedModel::new(vec![
        reply(
            StopReason::ToolUse,
            vec![shell("call_1", shows_it), asks("call_2")],
        ),
        done("all done"),
    ]);
    let setup = setup(&scratch, limits(), &clock());
    let session = start_with(setup, other, own).end().await;

    let helpers = own_record(&scratch, 1);
    for text in [&session.results()[0].2, results_in(&helpers)[0].1] {
        assert!(text.contains("[]\n"), "{text}");
    }
}

/// Resumes the session of `scratch`, whose model asks a helper with `script` once more.
async fn resumed(scratch: &Scratch, script: Vec<Reply>) -> Ended {
    resumed_with(scratch, resume_setup(limits()), None, script).await
}

/// Resumes it with `setup` and the prompt `again`.
async fn resumed_with(
    scratch: &Scratch,
    setup: ResumeSetup<ManualClock>,
    again: Option<&str>,
    script: Vec<Reply>,
) -> Ended {
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let setup = ResumeSetup {
        added_tools: vec![explore(helper(ScriptedModel::new(script)))],
        ..setup
    };
    let again = again.map(str::to_owned);
    let handle = resume(stopped, setup, again, asks_once(), None).unwrap();
    let running = Running {
        handle,
        events: Vec::new(),
    };
    running.end().await
}

/// Leaves of the record of `scratch` what comes before the end of its `helper_started` line.
fn cut_after_the_helper_started(scratch: &Scratch) {
    let record = scratch.record();
    let lines = record.split_inclusive('\n');
    let at = lines
        .clone()
        .position(|line| line.contains("\"helper_started\""));
    let left: String = lines.take(at.unwrap() + 1).collect();
    let path = scratch.sessions().join(SESSION).join("record.jsonl");
    fs::write(path, left).unwrap();
}

#[tokio::test]
async fn a_helper_that_was_cut_off_is_ended_on_a_resume_with_what_its_own_record_says_it_used() {
    let script = vec![runs("h1", "true"), done("nothing")];
    let (_, _, scratch) = asked(script, limits()).await;
    cut_after_the_helper_started(&scratch);

    let session = resumed(&scratch, vec![done("found it")]).await;

    assert_eq!(session.end, EndReason::Completed);
    let ends = helper_ends(&session.lines);
    assert_eq!((&ends[0].0, ends[0].1), (&HelperOutcome::CutOff, 2));
    assert_costs(ends[0].2, 2.0);
    assert_eq!((&ends[1].0, ends[1].1), (&ended(EndReason::Completed), 1));
    let types = checking::types(&session.lines);
    assert_eq!(types[..2], ["session_resumed", "helper_ended"]);
    let statuses: Vec<ToolStatus> = session.results().iter().map(|result| result.1).collect();
    assert_eq!(statuses, [ToolStatus::Unknown, ToolStatus::Completed]);
    assert_eq!(own_record(&scratch, 2).len(), 5);
}

#[tokio::test]
async fn what_a_cut_off_helper_had_told_about_git_is_told_in_the_session_on_a_resume() {
    let (_, _, scratch) = asked(vec![done("nothing")], limits()).await;
    cut_after_the_helper_started(&scratch);
    let findings = GitFindings {
        left: vec![GitFinding {
            folder: "lib".to_owned(),
            names: vec!["core.pager".to_owned()],
        }],
        ..GitFindings::default()
    };
    let own = own_record(&scratch, 1);
    let last = own.last().unwrap();
    let told = Line {
        seq: last.seq + 1,
        entry: Entry::GitChecked {
            call_id: Some("h1".to_owned()),
            findings: findings.clone(),
        },
        ..last.clone()
    };
    let path = scratch
        .sessions()
        .join(SESSION)
        .join("helpers/1/record.jsonl");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str(&serde_json::to_string(&told).unwrap());
    text.push('\n');
    fs::write(&path, text).unwrap();

    let session = resumed(&scratch, vec![done("found it")]).await;

    let expected = Entry::GitChecked {
        call_id: Some("call_1".to_owned()),
        findings,
    };
    assert!(session.entries().contains(&&expected));
}

#[tokio::test]
async fn a_helper_that_was_cut_off_before_its_first_line_used_nothing() {
    let (_, _, scratch) = asked(vec![done("nothing")], limits()).await;
    cut_after_the_helper_started(&scratch);
    let own = scratch.sessions().join(SESSION).join("helpers/1");
    fs::remove_dir_all(own).unwrap();

    let session = resumed(&scratch, vec![done("found it")]).await;

    assert_eq!(session.end, EndReason::Completed);
    let Some(Entry::HelperEnded {
        outcome,
        used,
        outside_text,
        ..
    }) = session.entries().get(1)
    else {
        panic!("the second line ends the helper");
    };
    assert_eq!((outcome, used.turns), (&HelperOutcome::CutOff, 0));
    assert!(!outside_text);
}

#[tokio::test]
async fn a_helper_that_was_cut_off_with_a_damaged_record_may_have_read_and_spent_anything() {
    let (_, _, scratch) = asked(vec![done("nothing")], limits()).await;
    cut_after_the_helper_started(&scratch);
    let own = scratch
        .sessions()
        .join(SESSION)
        .join("helpers/1/record.jsonl");
    fs::write(own, "{}\n{}\n").unwrap();

    let capped = Limits {
        max_cost_usd: Some(1.0),
        ..limits()
    };
    let script = vec![done("never sent")];
    let session = resumed_with(&scratch, resume_setup(capped), None, script).await;

    assert_eq!(session.end, EndReason::CostUnknown);
    let ended = session.entries()[1].clone();
    let Entry::HelperEnded { outside_text, .. } = ended else {
        panic!("the second line ends the helper");
    };
    assert!(outside_text);
}

/// Line 0 of a helper's own record.
fn own_manifest(scratch: &Scratch, number: u32) -> Manifest {
    let Entry::SessionStarted(manifest) = own_record(scratch, number)[0].entry.clone() else {
        panic!("line 0 starts the helper's record");
    };
    *manifest
}

/// The rules it names, as text.
fn own_rules(scratch: &Scratch, number: u32) -> String {
    let boundary = own_manifest(scratch, number).boundary;
    format!("{:?}", boundary.expect("it names a boundary").rules)
}

#[tokio::test]
async fn after_a_resume_a_helpers_record_names_the_rules_and_the_build_of_now() {
    let ask_first = |words: &str| SourcedRule {
        rule: PolicyRule::Ask(vec![words.to_owned()]),
        from: "/home/example/.halter/policy.toml".into(),
    };
    let scratch = Scratch::new();
    let mut first = setup(&scratch, limits(), &clock());
    first.policy.rules.push(ask_first("touch"));
    let model = ScriptedModel::new(vec![done("nothing")]);
    start_with(first, helper(model), asks_once()).end().await;
    assert!(own_rules(&scratch, 1).contains("touch"));
    for (words, number) in [("chmod", 2), ("touch", 3)] {
        let mut setup = resume_setup(limits());
        setup.policy.rules.push(ask_first(words));
        setup.environment_names = vec!["HOME".to_owned(), "PATH".to_owned()];
        setup.halter.version = format!("0.0.{number}");
        let script = vec![done("nothing")];
        let session = resumed_with(&scratch, setup, Some("again"), script).await;
        // The earlier ones have ended, so the resume ends none of them again.
        assert_eq!(helper_ends(&session.lines).len(), 1);

        let rules = own_rules(&scratch, number);
        assert!(rules.contains(words), "{number}: {rules}");
        let version = own_manifest(&scratch, number).halter.version;
        assert_eq!(version, format!("0.0.{number}"));
    }
}
