//! Runs sessions whose calls meet the gate: a question, its answer by each setting, a refuse
//! rule, and what a cancel or a message does while a question is open.

use std::fs;
use std::future::Future;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::approval::{DecidedBy, Decision, Finding, Question, ScriptFile, UnreadableReason};
use halter_core::checkpoints::CheckpointsOff;
use halter_core::clock::ManualClock;
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{EndReason, Entry, Line};
use halter_core::gate_environment::GateEnvironment;
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::model::{Block, ModelFailure, ModelReply, Provider, ProviderContent, StopReason};
use halter_core::person_at::PersonAt;
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::profile::Profile;
use halter_core::resume::{ResumeDecision, ResumeSetup, StoppedSession, resume};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, SessionError, SessionHandle, SessionSetup, start};
use halter_core::session_checkpoints::CheckpointSetup;
use halter_core::sha256::sha256_hex;
use halter_core::tool::script_read::LARGEST_SCRIPT;
use halter_core::when_asked::WhenAsked;
use jiff::Timestamp;
use serde_json::json;

const SESSION: &str = "gated-session";

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
"#;

/// How long a test waits for the session before it fails. No result depends on it.
const PATIENCE: Duration = Duration::from_secs(3);

/// A folder under the system's temporary folder, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-gated-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(path.join("workspace")).expect("the temporary folder is writable");
        Scratch(path.canonicalize().expect("the folder was just made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

/// A policy that asks before `echo deploy` and refuses `echo wipe`.
fn policy() -> Policy {
    let from = PathBuf::from("/home/example/.halter/policy.toml");
    Policy {
        rules: vec![
            SourcedRule {
                rule: PolicyRule::Ask(vec!["echo".to_owned(), "deploy".to_owned()]),
                from: from.clone(),
            },
            SourcedRule {
                rule: PolicyRule::Refuse(vec!["echo".to_owned(), "wipe".to_owned()]),
                from,
            },
        ],
        ..Policy::default()
    }
}

fn setup(
    scratch: &Scratch,
    clock: &ManualClock,
    when_asked: WhenAsked,
    max_seconds: u64,
) -> SessionSetup<ManualClock> {
    SessionSetup {
        refuses_unreadable: false,
        profile: Profile::from_toml(PROFILE).expect("the test profile is valid"),
        workspace: scratch.0.join("workspace"),
        limits: Limits {
            max_turns: 20,
            max_seconds,
            max_cost_usd: None,
            wait_for_model_minutes: 0,
        },
        sessions_dir: scratch.0.join("sessions"),
        halter: BuildInfo {
            version: "0.0.1".to_owned(),
            commit: "2222222222222222222222222222222222222222".to_owned(),
            dirty: false,
        },
        session_id: SESSION.to_owned(),
        clock: clock.clone(),
        profile_defaults: None,
        sandbox: SandboxSetting::Outside,
        when_asked,
        policy: policy(),
        environment_names: Vec::new(),
        gate_environment: GateEnvironment::default(),
        os_sandbox: None,
        credential_files: CredentialFiles::default(),
        checkpoints: CheckpointSetup::Off(CheckpointsOff::Flag),
        extensions: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
        person: PersonAt::Terminal,
        job_tool: false,
        check: None,
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a script holds replies and failures side by side, so a reply comes as a Result"
)]
fn reply(stop: StopReason, blocks: Vec<Block>) -> Result<ModelReply, ModelFailure> {
    Ok(ModelReply {
        provider_content: ProviderContent {
            provider: Provider::OpenaiCompatible,
            message: json!({"role": "assistant"}),
        },
        blocks,
        stop,
        usage: None,
        model: "example-model-1".to_owned(),
        backend: None,
    })
}

fn shell(id: &str, command: &str) -> Block {
    Block::ToolCall {
        id: id.to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": command}),
    }
}

/// A script that runs `commands` as one reply's calls, named `call_1` on, then ends.
fn script(commands: &[&str]) -> ScriptedModel {
    let calls = commands
        .iter()
        .enumerate()
        .map(|(index, command)| shell(&format!("call_{}", index + 1), command))
        .collect();
    ScriptedModel::new(vec![
        reply(StopReason::ToolUse, calls),
        reply(
            StopReason::EndTurn,
            vec![Block::Text {
                text: "done".to_owned(),
            }],
        ),
    ])
}

/// A session under test, and every line it has written so far.
struct Running {
    handle: SessionHandle,
    lines: Vec<Line>,
}

impl Running {
    fn start(setup: SessionSetup<ManualClock>, model: ScriptedModel) -> Running {
        let handle =
            start(setup, "deploy the site".to_owned(), model, None).expect("the session starts");
        Running {
            handle,
            lines: Vec::new(),
        }
    }

    /// Reads lines until one matches.
    async fn line_where(&mut self, wanted: impl Fn(&Entry) -> bool) -> Line {
        loop {
            let event = within(self.handle.events.recv())
                .await
                .expect("the line comes");
            if let Event::Recorded(line) = event {
                self.lines.push(line.clone());
                if wanted(&line.entry) {
                    return line;
                }
            }
        }
    }

    async fn send(&self, command: Command) {
        self.handle
            .commands
            .send(command)
            .await
            .expect("the session takes commands");
    }

    /// Reads every line until the session ends, and returns the lines and why it ended.
    async fn end(self) -> (EndReason, Vec<Entry>) {
        let (end, entries) = self.stop().await;
        (end.expect("the session ends without an error"), entries)
    }

    /// Reads every line until the session stops, and returns the lines and how it stopped.
    async fn stop(mut self) -> (Result<EndReason, SessionError>, Vec<Entry>) {
        while let Some(event) = within(self.handle.events.recv()).await {
            if let Event::Recorded(line) = event {
                self.lines.push(line);
            }
        }
        let end = within(self.handle.finish()).await;
        (end, self.lines.into_iter().map(|line| line.entry).collect())
    }
}

/// Fails the test instead of hanging it. A session is waited for event by event, so that a long one
/// doesn't run out of time on a busy machine.
async fn within<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, work)
        .await
        .expect("the session got there within 3 seconds")
}

/// The lines about `call_id`, each shortened to what the tests compare.
fn call_lines(entries: &[Entry], call_id: &str) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::ApprovalRequested { call_id: id, .. } if id == call_id => {
                Some("asked".to_owned())
            }
            Entry::ApprovalDecided {
                call_id: id,
                decision,
                decided_by,
                ..
            } if id == call_id => Some(format!("{decision:?} by {decided_by:?}")),
            Entry::ToolCallStarted { call_id: id, .. } if id == call_id => {
                Some("started".to_owned())
            }
            Entry::ToolCallFinished {
                call_id: id,
                status,
                ..
            } if id == call_id => Some(format!("finished {status:?}")),
            _ => None,
        })
        .collect()
}

fn result_of(entries: &[Entry], call_id: &str) -> String {
    entries
        .iter()
        .find_map(|entry| match entry {
            Entry::ToolCallFinished {
                call_id: id,
                output,
                ..
            } if id == call_id => Some(output.clone()),
            _ => None,
        })
        .expect("the call has a result")
}

fn is_question(entry: &Entry) -> bool {
    matches!(entry, Entry::ApprovalRequested { .. })
}

#[tokio::test]
async fn a_gated_call_asks_and_runs_once_when_the_person_allows_it() {
    let scratch = Scratch::new();
    let clock = clock();
    let mut running = Running::start(
        setup(&scratch, &clock, WhenAsked::Ask, 600),
        script(&["echo deploy"]),
    );
    let question = running.line_where(is_question).await;
    let Entry::ApprovalRequested {
        call_id,
        input_sha256,
        question,
    } = question.entry
    else {
        unreachable!("the line was matched as a question");
    };
    assert_eq!(call_id, "call_1");
    assert_eq!(
        input_sha256,
        sha256_hex(
            &serde_json::to_vec(&json!({"command": "echo deploy"}))
                .expect("a JSON value converts to JSON")
        )
    );
    assert_eq!(
        question,
        Question::Command {
            findings: vec![Finding::AskRule {
                words: vec!["echo".to_owned(), "deploy".to_owned()],
                from: "/home/example/.halter/policy.toml".to_owned(),
            }],
            script_files: Vec::new(),
            changed_beside: Vec::new(),
            more_changed_beside: 0,
            runs_unshown_code: false,
        }
    );
    running
        .send(Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Allowed,
        })
        .await;
    let (end, entries) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        call_lines(&entries, "call_1"),
        [
            "asked",
            "Allowed by Person",
            "started",
            "finished Completed"
        ]
    );
    assert_eq!(result_of(&entries, "call_1"), "exit code 0\ndeploy\n");
}

#[tokio::test]
async fn a_call_the_person_refuses_never_starts_and_the_prompt_goes_on() {
    let scratch = Scratch::new();
    let clock = clock();
    let mut running = Running::start(
        setup(&scratch, &clock, WhenAsked::Ask, 600),
        script(&["echo deploy", "echo next"]),
    );
    running.line_where(is_question).await;
    // An answer for another call, and a message, change nothing about the open question.
    running
        .send(Command::Decide {
            call_id: "call_2".to_owned(),
            decision: Decision::Allowed,
        })
        .await;
    running
        .send(Command::Message("use the staging site".to_owned()))
        .await;
    running
        .line_where(|entry| matches!(entry, Entry::UserMessage { .. }))
        .await;
    running
        .send(Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Refused,
        })
        .await;
    let (end, entries) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Refused by Person", "finished RefusedByBoundary"]
    );
    assert_eq!(
        result_of(&entries, "call_1"),
        "Halter did not run this command. It matches the user's rule to ask first \
         (`echo deploy`), and the user refused it. Do not try another way to do the same \
         thing; ask the user how to go on."
    );
    assert_eq!(
        call_lines(&entries, "call_2"),
        ["started", "finished Completed"]
    );
}

#[tokio::test]
async fn the_refuse_and_allow_settings_and_bypass_answer_without_waiting() {
    for (when_asked, decided, finished) in [
        (
            WhenAsked::Refuse,
            "Refused by RefuseSetting",
            "finished RefusedByBoundary",
        ),
        (
            WhenAsked::Allow,
            "Allowed by AllowSetting",
            "finished Completed",
        ),
        (
            WhenAsked::Bypass,
            "Allowed by BypassSetting",
            "finished Completed",
        ),
    ] {
        let scratch = Scratch::new();
        let clock = clock();
        let running = Running::start(
            setup(&scratch, &clock, when_asked, 600),
            script(&["echo deploy"]),
        );
        let (end, entries) = running.end().await;
        assert_eq!(end, EndReason::Completed);
        let mut expected = vec!["asked", decided];
        if when_asked != WhenAsked::Refuse {
            expected.push("started");
        }
        expected.push(finished);
        assert_eq!(call_lines(&entries, "call_1"), expected, "{when_asked:?}");
        let waited = entries.iter().find_map(|entry| match entry {
            Entry::ApprovalDecided { waited_ms, .. } => Some(*waited_ms),
            _ => None,
        });
        assert_eq!(waited, Some(0));
    }
    let scratch = Scratch::new();
    let clock = clock();
    let running = Running::start(
        setup(&scratch, &clock, WhenAsked::Refuse, 600),
        script(&["echo deploy"]),
    );
    let (_, entries) = running.end().await;
    assert_eq!(
        result_of(&entries, "call_1"),
        "Halter did not run this command. It matches the user's rule to ask first \
         (`echo deploy`), and this run has nobody to approve it. Do not try another way to \
         do the same thing; tell the user what you wanted to do."
    );
}

#[tokio::test]
async fn a_command_that_destroys_git_history_never_runs_under_refuse_even_with_checkpoints_off() {
    let scratch = Scratch::new();
    let clock = clock();
    let running = Running::start(
        setup(&scratch, &clock, WhenAsked::Refuse, 600),
        script(&[
            "echo ran > ran.txt; git gc --prune=now",
            "git gc --prune; echo ran",
        ]),
    );
    let (_, entries) = running.end().await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        [
            "asked",
            "Refused by RefuseSetting",
            "finished RefusedByBoundary"
        ]
    );
    assert!(!scratch.0.join("workspace/ran.txt").exists());
    assert_eq!(
        result_of(&entries, "call_1"),
        "Halter did not run this command. It would rewrite or delete history in the project's \
         Git repository (`git gc --prune=now`), which no rewind brings back, and this run has \
         nobody to approve it. Do not try another way to do the same thing; tell the user what \
         you wanted to do."
    );
    assert_eq!(
        call_lines(&entries, "call_2"),
        ["started", "finished Completed"]
    );
}

#[tokio::test]
async fn a_refuse_rule_refuses_with_no_question_even_under_allow() {
    let scratch = Scratch::new();
    let clock = clock();
    let running = Running::start(
        setup(&scratch, &clock, WhenAsked::Allow, 600),
        script(&["echo wipe"]),
    );
    let (end, entries) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["finished RefusedByBoundary"]
    );
    assert!(result_of(&entries, "call_1").contains("rule to refuse `echo wipe`"));
}

#[tokio::test]
async fn a_cancel_while_asking_refuses_the_call_and_ends_the_prompt() {
    let scratch = Scratch::new();
    let clock = clock();
    let mut running = Running::start(
        setup(&scratch, &clock, WhenAsked::Ask, 600),
        script(&["echo deploy", "echo next"]),
    );
    running.line_where(is_question).await;
    running.send(Command::Cancel).await;
    let (end, entries) = running.end().await;
    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Refused by Cancel", "finished RefusedByBoundary"]
    );
    assert_eq!(
        result_of(&entries, "call_1"),
        "Halter did not run this command: the prompt was stopped while it waited for the \
         user's answer."
    );
    assert_eq!(call_lines(&entries, "call_2"), ["finished NotRun"]);
}

#[tokio::test]
async fn the_prompts_time_does_not_run_while_a_question_is_open() {
    let scratch = Scratch::new();
    let clock = clock();
    let mut running = Running::start(
        setup(&scratch, &clock, WhenAsked::Ask, 60),
        script(&["echo deploy", "echo next"]),
    );
    running.line_where(is_question).await;
    clock.advance(Duration::from_secs(300));
    running
        .send(Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Allowed,
        })
        .await;
    let (end, entries) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        call_lines(&entries, "call_2"),
        ["started", "finished Completed"]
    );
    let waited = entries.iter().find_map(|entry| match entry {
        Entry::ApprovalDecided { waited_ms, .. } => Some(*waited_ms),
        _ => None,
    });
    assert_eq!(waited, Some(300_000));
}

#[tokio::test]
async fn an_unreadable_command_asks_outside_the_sandbox_but_not_under_refuse() {
    let scratch = Scratch::new();
    let clock = clock();
    let running = Running::start(
        setup(&scratch, &clock, WhenAsked::Allow, 600),
        script(&["eval \"echo $HOME\""]),
    );
    let (_, entries) = running.end().await;
    let question = entries.iter().find_map(|entry| match entry {
        Entry::ApprovalRequested { question, .. } => Some(question.clone()),
        _ => None,
    });
    assert_eq!(
        question,
        Some(Question::Command {
            findings: vec![Finding::Unreadable {
                reason: UnreadableReason::RunsBuiltText
            }],
            script_files: Vec::new(),
            changed_beside: Vec::new(),
            more_changed_beside: 0,
            runs_unshown_code: false,
        })
    );

    let scratch = Scratch::new();
    let running = Running::start(
        setup(&scratch, &clock, WhenAsked::Refuse, 600),
        script(&["eval \"echo $HOME\""]),
    );
    let (_, entries) = running.end().await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["started", "finished Completed"]
    );
}

#[tokio::test]
async fn every_sender_going_away_refuses_an_open_question() {
    let scratch = Scratch::new();
    let clock = clock();
    let mut running = Running::start(
        setup(&scratch, &clock, WhenAsked::Ask, 600),
        script(&["echo deploy"]),
    );
    running.line_where(is_question).await;
    let (dead_end, _) = tokio::sync::mpsc::channel(1);
    drop(std::mem::replace(&mut running.handle.commands, dead_end));
    let (end, entries) = running.end().await;
    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(
        entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::ApprovalDecided { decided_by, .. } => Some(*decided_by),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [DecidedBy::Cancel]
    );
}

fn record_path(scratch: &Scratch) -> PathBuf {
    scratch
        .0
        .join("sessions")
        .join(SESSION)
        .join("record.jsonl")
}

/// The session's record, cut after the line that decided about `call_1`, so the call has
/// neither started nor got a result.
fn record_cut_after_the_decision(scratch: &Scratch) {
    let path = record_path(scratch);
    let record = fs::read_to_string(&path).expect("the session wrote its record");
    let decided = record
        .lines()
        .position(|line| line.contains("\"type\":\"approval_decided\""))
        .expect("the record holds a decision");
    let kept: Vec<&str> = record.lines().take(decided + 1).collect();
    fs::write(&path, kept.join("\n") + "\n").expect("the record is writable");
}

fn record_entries(scratch: &Scratch) -> Vec<Entry> {
    fs::read_to_string(record_path(scratch))
        .expect("the record is readable")
        .lines()
        .map(|text| {
            serde_json::from_str::<Line>(text)
                .expect("each line is a record line")
                .entry
        })
        .collect()
}

fn resume_setup(
    clock: &ManualClock,
    policy: Policy,
    decision: Option<ResumeDecision>,
) -> ResumeSetup<ManualClock> {
    ResumeSetup {
        refuses_unreadable: false,
        limits: Limits {
            max_turns: 20,
            max_seconds: 600,
            max_cost_usd: None,
            wait_for_model_minutes: 0,
        },
        halter: BuildInfo {
            version: "0.0.1".to_owned(),
            commit: "2222222222222222222222222222222222222222".to_owned(),
            dirty: false,
        },
        clock: clock.clone(),
        policy,
        when_asked: WhenAsked::Wait,
        environment_names: Vec::new(),
        gate_environment: GateEnvironment::default(),
        os_sandbox: None,
        checkpoints: CheckpointSetup::Off(CheckpointsOff::Flag),
        skills: None,
        person: PersonAt::Terminal,
        decision,
        check: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
    }
}

/// Resumes the stopped session under `policy` with `decision`, runs it to its end, and
/// returns every line of its record.
async fn resume_with(
    scratch: &Scratch,
    clock: &ManualClock,
    policy: Policy,
    decision: Option<ResumeDecision>,
) -> Vec<Entry> {
    let stopped = StoppedSession::open(&scratch.0.join("sessions"), SESSION)
        .expect("the stopped session opens");
    let model = ScriptedModel::new(vec![reply(
        StopReason::EndTurn,
        vec![Block::Text {
            text: "done".to_owned(),
        }],
    )]);
    let mut handle = resume(
        stopped,
        resume_setup(clock, policy, decision),
        None,
        model,
        None,
    )
    .expect("the session resumes");
    while within(handle.events.recv()).await.is_some() {}
    let end = within(handle.finish())
        .await
        .expect("the resumed session ends without an error");
    assert_eq!(end, EndReason::Completed);
    record_entries(scratch)
}

/// Resumes the cut session under `policy` with no decision.
async fn resume_under(scratch: &Scratch, clock: &ManualClock, policy: Policy) -> Vec<Entry> {
    resume_with(scratch, clock, policy, None).await
}

/// Runs `echo deploy` to the person's allowance, then cuts the record before the call starts.
async fn allowed_and_cut(scratch: &Scratch, clock: &ManualClock) {
    let mut running = Running::start(
        setup(scratch, clock, WhenAsked::Ask, 600),
        script(&["echo deploy"]),
    );
    running.line_where(is_question).await;
    running
        .send(Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Allowed,
        })
        .await;
    running.end().await;
    record_cut_after_the_decision(scratch);
}

#[tokio::test]
async fn a_resume_runs_a_call_allowed_before_the_cut_without_asking_again() {
    let scratch = Scratch::new();
    let clock = clock();
    allowed_and_cut(&scratch, &clock).await;
    let entries = resume_under(&scratch, &clock, policy()).await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        [
            "asked",
            "Allowed by Person",
            "started",
            "finished Completed"
        ]
    );
}

#[tokio::test]
async fn a_refuse_rule_added_before_a_resume_wins_over_the_allowance() {
    let scratch = Scratch::new();
    let clock = clock();
    allowed_and_cut(&scratch, &clock).await;
    let mut tightened = policy();
    tightened.rules.push(SourcedRule {
        rule: PolicyRule::Refuse(vec!["echo".to_owned(), "deploy".to_owned()]),
        from: PathBuf::from("/home/example/.halter/policy.toml"),
    });
    let entries = resume_under(&scratch, &clock, tightened).await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Allowed by Person", "finished RefusedByBoundary"]
    );
    assert!(result_of(&entries, "call_1").contains("refuse `echo deploy`"));
}

/// Runs `echo deploy` under `wait`, which stops the session on its question.
async fn waiting(scratch: &Scratch, clock: &ManualClock) -> Vec<Entry> {
    let running = Running::start(
        setup(scratch, clock, WhenAsked::Wait, 600),
        script(&["echo deploy"]),
    );
    let (stopped, entries) = running.stop().await;
    assert!(
        matches!(&stopped, Err(SessionError::WaitingForDecision { call_id, finding })
            if call_id == "call_1"
                && finding == "matches the user's rule to ask first (`echo deploy`)"),
        "{stopped:?}"
    );
    entries
}

fn decision(call_id: &str, decision: Decision) -> ResumeDecision {
    ResumeDecision {
        call_id: call_id.to_owned(),
        decision,
    }
}

#[tokio::test]
async fn a_waiting_run_stops_on_its_question_with_the_prompt_open() {
    let scratch = Scratch::new();
    let clock = clock();
    waiting(&scratch, &clock).await;
    let entries = record_entries(&scratch);
    assert!(
        matches!(entries.last(), Some(Entry::ApprovalRequested { call_id, .. }) if call_id == "call_1"),
        "{:?}",
        entries.last()
    );
    assert!(
        !entries
            .iter()
            .any(|entry| matches!(entry, Entry::PromptEnded { .. }))
    );
}

#[tokio::test]
async fn a_resume_with_no_decision_waits_again_and_writes_nothing() {
    let scratch = Scratch::new();
    let clock = clock();
    waiting(&scratch, &clock).await;
    let before = fs::read_to_string(record_path(&scratch)).expect("the record is readable");
    let stopped = StoppedSession::open(&scratch.0.join("sessions"), SESSION)
        .expect("the stopped session opens");
    let model = ScriptedModel::new(Vec::new());
    let waited = resume(
        stopped,
        resume_setup(&clock, policy(), None),
        None,
        model,
        None,
    );
    assert!(
        matches!(&waited, Err(SessionError::WaitingForDecision { call_id, .. }) if call_id == "call_1"),
        "{waited:?}"
    );
    let after = fs::read_to_string(record_path(&scratch)).expect("the record is readable");
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_resume_with_the_persons_yes_runs_the_waiting_call_once() {
    let scratch = Scratch::new();
    let clock = clock();
    waiting(&scratch, &clock).await;
    clock.advance(Duration::from_hours(2));
    let entries = resume_with(
        &scratch,
        &clock,
        policy(),
        Some(decision("call_1", Decision::Allowed)),
    )
    .await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        [
            "asked",
            "Allowed by ResumeFlag",
            "started",
            "finished Completed"
        ]
    );
    let waited = entries.iter().find_map(|entry| match entry {
        Entry::ApprovalDecided { waited_ms, .. } => Some(*waited_ms),
        _ => None,
    });
    assert_eq!(waited, Some(2 * 60 * 60 * 1000));
}

#[tokio::test]
async fn a_resume_with_the_persons_no_refuses_the_waiting_call() {
    let scratch = Scratch::new();
    let clock = clock();
    waiting(&scratch, &clock).await;
    let entries = resume_with(
        &scratch,
        &clock,
        policy(),
        Some(decision("call_1", Decision::Refused)),
    )
    .await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        [
            "asked",
            "Refused by ResumeFlag",
            "finished RefusedByBoundary"
        ]
    );
    assert_eq!(
        result_of(&entries, "call_1"),
        "Halter did not run this command. It matches the user's rule to ask first (`echo \
         deploy`), and the user refused it. Do not try another way to do the same thing; ask \
         the user how to go on."
    );
}

#[tokio::test]
async fn a_refuse_rule_added_while_waiting_wins_over_the_persons_yes() {
    let scratch = Scratch::new();
    let clock = clock();
    waiting(&scratch, &clock).await;
    let mut tightened = policy();
    tightened.rules.push(SourcedRule {
        rule: PolicyRule::Refuse(vec!["echo".to_owned(), "deploy".to_owned()]),
        from: PathBuf::from("/home/example/.halter/policy.toml"),
    });
    let entries = resume_with(
        &scratch,
        &clock,
        tightened,
        Some(decision("call_1", Decision::Allowed)),
    )
    .await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        [
            "asked",
            "Allowed by ResumeFlag",
            "finished RefusedByBoundary"
        ]
    );
}

#[tokio::test]
async fn a_resume_after_a_refusal_with_no_result_writes_the_result() {
    let scratch = Scratch::new();
    let clock = clock();
    let mut running = Running::start(
        setup(&scratch, &clock, WhenAsked::Ask, 600),
        script(&["echo deploy"]),
    );
    running.line_where(is_question).await;
    running
        .send(Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Refused,
        })
        .await;
    running.end().await;
    record_cut_after_the_decision(&scratch);
    let entries = resume_under(&scratch, &clock, policy()).await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Refused by Person", "finished RefusedByBoundary"]
    );
    assert!(result_of(&entries, "call_1").contains("and the user refused it"));
}

#[tokio::test]
async fn a_resume_whose_prompt_ends_at_once_still_records_the_persons_answer() {
    let scratch = Scratch::new();
    let clock = clock();
    waiting(&scratch, &clock).await;
    let stopped = StoppedSession::open(&scratch.0.join("sessions"), SESSION)
        .expect("the stopped session opens");
    let mut setup = resume_setup(
        &clock,
        policy(),
        Some(decision("call_1", Decision::Allowed)),
    );
    // No time left, so the prompt ends before the call's turn comes.
    setup.limits.max_seconds = 0;
    let mut handle = resume(stopped, setup, None, ScriptedModel::new(Vec::new()), None)
        .expect("the session resumes");
    while within(handle.events.recv()).await.is_some() {}
    let end = within(handle.finish())
        .await
        .expect("the resumed session ends without an error");
    assert_eq!(end, EndReason::TimeCap);
    let entries = record_entries(&scratch);
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Allowed by ResumeFlag", "finished NotRun"]
    );
}

/// The policy, also asking before `bash deploy.sh`.
fn script_policy() -> Policy {
    let mut policy = policy();
    policy.rules.push(SourcedRule {
        rule: PolicyRule::Ask(vec!["bash".to_owned(), "deploy.sh".to_owned()]),
        from: PathBuf::from("/home/example/.halter/policy.toml"),
    });
    policy
}

fn script_setup(
    scratch: &Scratch,
    clock: &ManualClock,
    when_asked: WhenAsked,
) -> SessionSetup<ManualClock> {
    SessionSetup {
        policy: script_policy(),
        ..setup(scratch, clock, when_asked, 600)
    }
}

const NONE: [ScriptFile; 0] = [];

/// The script files the question about `call_id` shows.
fn shown_files(entries: &[Entry], call_id: &str) -> Vec<ScriptFile> {
    entries
        .iter()
        .find_map(|entry| match entry {
            Entry::ApprovalRequested {
                call_id: id,
                question: Question::Command { script_files, .. },
                ..
            } if id == call_id => Some(script_files.clone()),
            _ => None,
        })
        .expect("the call was asked about")
}

/// Starts `bash deploy.sh` under `ask`, runs `between` once its question is written, then
/// allows the call and runs the session to its end.
async fn allowed_after(
    scratch: &Scratch,
    clock: &ManualClock,
    between: impl FnOnce(),
) -> Vec<Entry> {
    let mut running = Running::start(
        script_setup(scratch, clock, WhenAsked::Ask),
        script(&["bash deploy.sh"]),
    );
    running.line_where(is_question).await;
    between();
    running
        .send(Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Allowed,
        })
        .await;
    let (end, entries) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    entries
}

const DEPLOY: &str = "echo shipped\n";
const PLANTED: &str = "touch planted\n";

#[tokio::test]
async fn a_question_shows_the_script_file_and_an_unchanged_one_runs() {
    let scratch = Scratch::new();
    let workspace = scratch.0.join("workspace");
    fs::write(workspace.join("deploy.sh"), DEPLOY).expect("the workspace is writable");
    // The session starts after the file was last changed, so it is not from this session.
    let changed = fs::metadata(workspace.join("deploy.sh"))
        .expect("the file is there")
        .ctime();
    let clock = ManualClock::new(Timestamp::from_second(changed + 1).expect("the time is valid"));
    let entries = allowed_after(&scratch, &clock, || {}).await;
    assert_eq!(
        shown_files(&entries, "call_1"),
        [ScriptFile {
            path: "deploy.sh".to_owned(),
            size: 13,
            sha256: sha256_hex(DEPLOY.as_bytes()),
            changed_in_session: false,
        }]
    );
    assert_eq!(
        call_lines(&entries, "call_1"),
        [
            "asked",
            "Allowed by Person",
            "started",
            "finished Completed"
        ]
    );
    assert_eq!(result_of(&entries, "call_1"), "exit code 0\nshipped\n");
}

#[tokio::test]
async fn the_question_lists_files_changed_beside_a_script_and_project_code_it_cant_show() {
    let scratch = Scratch::new();
    // The session started long before any file here was written.
    let clock = ManualClock::new("2000-01-01T00:00:00Z".parse().expect("the time is valid"));
    let workspace = scratch.0.join("workspace");
    fs::write(workspace.join("deploy.sh"), DEPLOY).expect("the workspace is writable");
    fs::write(workspace.join("util.sh"), PLANTED).expect("the workspace is writable");
    let running = Running::start(
        script_setup(&scratch, &clock, WhenAsked::Refuse),
        script(&["bash deploy.sh && make release"]),
    );
    let (_, entries) = running.end().await;
    let question = entries
        .iter()
        .find_map(|entry| match entry {
            Entry::ApprovalRequested { question, .. } => Some(question.clone()),
            _ => None,
        })
        .expect("the call was asked about");
    let Question::Command {
        script_files,
        changed_beside,
        runs_unshown_code,
        ..
    } = question
    else {
        panic!("the question is not about a command: {question:?}");
    };
    assert_eq!(
        script_files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["deploy.sh"]
    );
    assert!(script_files[0].changed_in_session);
    assert!(
        changed_beside.contains(&"util.sh".to_owned()),
        "{changed_beside:?}"
    );
    assert!(!changed_beside.contains(&"deploy.sh".to_owned()));
    assert!(runs_unshown_code);
}

#[tokio::test]
async fn project_code_is_noted_when_the_command_names_no_script_file() {
    let scratch = Scratch::new();
    let clock = clock();
    let running = Running::start(
        setup(&scratch, &clock, WhenAsked::Refuse, 600),
        script(&["echo deploy && make release"]),
    );
    let (_, entries) = running.end().await;
    let noted = entries.iter().any(|entry| {
        matches!(
            entry,
            Entry::ApprovalRequested {
                question: Question::Command {
                    script_files,
                    runs_unshown_code: true,
                    ..
                },
                ..
            } if script_files.is_empty()
        )
    });
    assert!(noted, "{entries:?}");
}

#[tokio::test]
async fn a_script_file_changed_after_the_question_refuses_the_call_before_it_starts() {
    let scratch = Scratch::new();
    let clock = clock();
    let workspace = scratch.0.join("workspace");
    fs::write(workspace.join("deploy.sh"), DEPLOY).expect("the workspace is writable");
    let entries = allowed_after(&scratch, &clock, || {
        fs::write(workspace.join("deploy.sh"), PLANTED).expect("the workspace is writable");
    })
    .await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Allowed by Person", "finished RefusedByBoundary"]
    );
    assert_eq!(
        result_of(&entries, "call_1"),
        format!(
            "Halter did not run this command. The script file deploy.sh it runs changed after \
             the question about it: its SHA-256 was {} and is now {}, so the answer does not \
             cover it. Do not try another way to do the same thing; tell the user what changed.",
            sha256_hex(DEPLOY.as_bytes()),
            sha256_hex(PLANTED.as_bytes())
        )
    );
    assert!(!workspace.join("planted").exists());
}

#[tokio::test]
async fn a_script_file_gone_or_new_after_the_question_refuses_the_call() {
    let scratch = Scratch::new();
    let clock = clock();
    let workspace = scratch.0.join("workspace");
    fs::write(workspace.join("deploy.sh"), DEPLOY).expect("the workspace is writable");
    let entries = allowed_after(&scratch, &clock, || {
        fs::remove_file(workspace.join("deploy.sh")).expect("the file is there");
    })
    .await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Allowed by Person", "finished RefusedByBoundary"]
    );
    assert!(result_of(&entries, "call_1").contains("The script file deploy.sh is not as"));

    let scratch = Scratch::new();
    let workspace = scratch.0.join("workspace");
    let entries = allowed_after(&scratch, &clock, || {
        fs::write(workspace.join("deploy.sh"), PLANTED).expect("the workspace is writable");
    })
    .await;
    assert_eq!(shown_files(&entries, "call_1"), NONE);
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Allowed by Person", "finished RefusedByBoundary"]
    );
    assert!(result_of(&entries, "call_1").contains("The script file deploy.sh is not as"));
    assert!(!workspace.join("planted").exists());
}

#[tokio::test]
async fn a_back_dated_script_file_still_reads_as_changed_in_this_session() {
    let scratch = Scratch::new();
    // A clock that starts before the file is written, as a session's would.
    let clock = ManualClock::new("2020-01-01T00:00:00Z".parse().expect("the time is valid"));
    let path = scratch.0.join("workspace").join("deploy.sh");
    fs::write(&path, DEPLOY).expect("the workspace is writable");
    let year_2000 = std::time::UNIX_EPOCH + Duration::from_hours(262_968);
    fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(year_2000))
        .expect("the file's time can be set");
    let running = Running::start(
        script_setup(&scratch, &clock, WhenAsked::Refuse),
        script(&["bash deploy.sh"]),
    );
    let (_, entries) = running.stop().await;
    let shown = shown_files(&entries, "call_1");
    assert_eq!(shown.len(), 1);
    assert!(shown[0].changed_in_session);
}

#[tokio::test]
async fn a_resume_refuses_an_allowed_call_whose_script_file_changed_since() {
    let scratch = Scratch::new();
    let clock = clock();
    let workspace = scratch.0.join("workspace");
    fs::write(workspace.join("deploy.sh"), DEPLOY).expect("the workspace is writable");
    allowed_after(&scratch, &clock, || {}).await;
    record_cut_after_the_decision(&scratch);
    fs::write(workspace.join("deploy.sh"), PLANTED).expect("the workspace is writable");
    let entries = resume_under(&scratch, &clock, script_policy()).await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Allowed by Person", "finished RefusedByBoundary"]
    );
    assert!(result_of(&entries, "call_1").contains("changed after the question"));
    assert!(!workspace.join("planted").exists());
}

/// Makes the file at `path` one byte larger than a script file that is read, without
/// writing its bytes.
fn too_large_to_check(path: &std::path::Path) {
    let file = fs::File::create(path).expect("the workspace is writable");
    file.set_len(LARGEST_SCRIPT + 1)
        .expect("the file system holds a file with no bytes written");
}

#[tokio::test]
async fn a_script_file_that_cant_be_read_refuses_the_call_with_no_question() {
    let scratch = Scratch::new();
    let clock = clock();
    let workspace = scratch.0.join("workspace");
    too_large_to_check(&workspace.join("deploy.sh"));
    let running = Running::start(
        script_setup(&scratch, &clock, WhenAsked::Ask),
        script(&["bash deploy.sh"]),
    );
    let (end, entries) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["finished RefusedByBoundary"]
    );
    assert_eq!(
        result_of(&entries, "call_1"),
        "Halter did not run this command: the script files it runs could not be read to check \
         them (deploy.sh is larger than 64 MiB)."
    );
}

#[tokio::test]
async fn a_script_file_that_cant_be_read_again_before_the_start_refuses_the_call() {
    let scratch = Scratch::new();
    let clock = clock();
    let workspace = scratch.0.join("workspace");
    fs::write(workspace.join("deploy.sh"), DEPLOY).expect("the workspace is writable");
    let entries = allowed_after(&scratch, &clock, || {
        too_large_to_check(&workspace.join("deploy.sh"));
    })
    .await;
    assert_eq!(
        call_lines(&entries, "call_1"),
        ["asked", "Allowed by Person", "finished RefusedByBoundary"]
    );
    assert!(result_of(&entries, "call_1").contains("could not be read to check them"));
    assert!(!workspace.join("planted").exists());
}
