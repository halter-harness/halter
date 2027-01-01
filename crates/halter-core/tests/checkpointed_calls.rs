//! Runs a session that takes snapshots of its workspace around every call, against a stand-in for
//! the checkpoint store.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

#[path = "checkpointed_calls/checking.rs"]
mod checking;
#[path = "checkpointed_calls/compacting.rs"]
mod compacting;
#[path = "checkpointed_calls/on_a_copy.rs"]
mod on_a_copy;
#[path = "fixtures/on_a_thread.rs"]
mod on_a_thread;
#[path = "fixtures/while_files_grow.rs"]
mod while_files_grow;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Program;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::approval::{Decision, Effect, Finding, Question};
use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::snapshot::SnapshotProgress;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::checkpoints::{CheckpointFailure, Checkpoints, CheckpointsOff};
use halter_core::clock::ManualClock;
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use halter_core::gate_environment::GateEnvironment;
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::model::{
    Block, ModelFailure, ModelReply, Provider, ProviderContent, StopReason, Usage,
};
use halter_core::person_at::PersonAt;
use halter_core::policy::{CheckpointSettings, Policy, PolicyRule, SourcedRule};
use halter_core::profile::Profile;
use halter_core::receipt::{FilesUntouched, RewindKind};
use halter_core::resume::{ResumeDecision, ResumeSetup, StoppedSession, resume, rewind};
use halter_core::rewind::{RewindRefused, RewindTo};
use halter_core::rewind_plan::Include;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{
    Command, Event, OpenSessionHandle, SessionHandle, SessionSetup, open, start,
};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::on_a_thread::on_a_thread;
use crate::while_files_grow::while_files_grow;

const SESSION: &str = "example-session";

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
api_key_env = "CARGO_PKG_NAME"
"#;

const MAX_SECONDS: u64 = 600;

/// A folder with the workspace, the store and the sessions in it, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    /// One whose store has no place for the watch's markers. So each snapshot is of the whole
    /// workspace, and tells how far it is.
    fn new() -> Scratch {
        let scratch = Scratch::watched();
        fs::write(scratch.path("store/markers"), "").unwrap();
        scratch
    }

    /// One whose workspace is watched, so that snapshots go on top of a copy.
    fn watched() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-checkpointed-calls-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(path.join("workspace")).unwrap();
        fs::create_dir_all(path.join("store/answers")).unwrap();
        let scratch = Scratch(path.canonicalize().unwrap());
        fs::write(scratch.path("workspace/state.txt"), "start\n").unwrap();
        let record = format!("sessions/{SESSION}/record.jsonl");
        let growing = ["store/jobs", "store/seen", &record].map(|file| scratch.path(file));
        GROWING.set(growing.to_vec());
        scratch
    }

    fn path(&self, below: &str) -> PathBuf {
        self.0.join(below)
    }

    /// Runs `script` in place of the answer to the snapshot with this number, counted from 1.
    fn answer(&self, number: u32, script: &str) {
        fs::write(self.path(&format!("store/answers/{number}")), script).unwrap();
    }

    /// Makes the snapshot with this number fail.
    fn fail(&self, number: u32, failure: &CheckpointFailure) {
        let answer = json!({"answer": {"Err": failure}});
        self.answer(number, &format!("echo '{answer}'"));
    }

    /// Has the snapshot with this number say that nobody had looked at `places` yet.
    fn not_known(&self, number: u32, places: &[&str]) {
        let note = json!({
            "left_out": [],
            "unnamed": 0,
            "not_known": places,
            "modes": {"usual": 420, "others": {}},
            "repository": null,
        });
        let answer = json!({"answer": {"Ok": [note]}});
        let place = self.path(&format!("store/answers/note {number}"));
        fs::write(place, format!("echo '{answer}'")).unwrap();
    }

    /// What each snapshot saw in the workspace's `state.txt`, in order.
    fn seen(&self) -> Vec<String> {
        let seen = fs::read_to_string(self.path("store/seen")).unwrap();
        seen.lines().map(str::to_owned).collect()
    }

    /// The jobs the store was asked for, but for the one that opened it.
    fn jobs(&self) -> Vec<Value> {
        let jobs = fs::read_to_string(self.path("store/jobs")).unwrap();
        jobs.lines()
            .map(|job| serde_json::from_str(job).unwrap())
            .filter(|job: &Value| job["job"] != "open")
            .collect()
    }

    async fn store(&self, settings: &CheckpointSettings) -> CheckpointSetup {
        static PROGRAMS: AtomicU32 = AtomicU32::new(0);
        let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store_stand_in.sh");
        let jobs = StoreJobs::new(
            StorePlace::Outside(entry),
            StorePaths {
                git: "/usr/bin/git".into(),
                store: self.path("store"),
                workspace: self.path("workspace"),
            },
        );
        let program = format!("program-{}", PROGRAMS.fetch_add(1, Ordering::Relaxed));
        let name = "workspace-1".to_owned();
        let clock = clock();
        let store = CheckpointStore::open(jobs, name, program, settings, &clock);
        let store = store.await.unwrap();
        CheckpointSetup::On(Box::new(store))
    }

    async fn start(&self, clock: &ManualClock, script: Vec<Vec<Block>>) -> Running {
        self.start_with(clock, script, Policy::default()).await
    }

    async fn start_with(
        &self,
        clock: &ManualClock,
        script: Vec<Vec<Block>>,
        policy: Policy,
    ) -> Running {
        let checkpoints = self.store(&policy.checkpoints).await;
        self.start_asking(clock, script, policy, checkpoints, WhenAsked::Refuse)
    }

    fn start_asking(
        &self,
        clock: &ManualClock,
        script: Vec<Vec<Block>>,
        policy: Policy,
        checkpoints: CheckpointSetup,
        when_asked: WhenAsked,
    ) -> Running {
        let setup = self.setup(clock, policy, checkpoints, when_asked);
        let handle = start(setup, "change the state".to_owned(), model(script), None).unwrap();
        Running {
            handle,
            lines: Vec::new(),
        }
    }

    /// Opens a session that waits for prompts.
    async fn open(&self, script: Vec<Vec<Block>>) -> OpenSessionHandle {
        self.open_at(&clock(), script).await
    }

    async fn open_at(&self, clock: &ManualClock, script: Vec<Vec<Block>>) -> OpenSessionHandle {
        let policy = Policy::default();
        let checkpoints = self.store(&policy.checkpoints).await;
        let setup = self.setup(clock, policy, checkpoints, WhenAsked::Refuse);
        open(setup, model(script), None).unwrap()
    }

    fn setup(
        &self,
        clock: &ManualClock,
        policy: Policy,
        checkpoints: CheckpointSetup,
        when_asked: WhenAsked,
    ) -> SessionSetup<ManualClock> {
        SessionSetup {
            refuses_unreadable: false,
            profile: Profile::from_toml(PROFILE).unwrap(),
            workspace: self.path("workspace"),
            limits: limits(),
            sessions_dir: self.path("sessions"),
            halter: build(),
            session_id: SESSION.to_owned(),
            clock: clock.clone(),
            profile_defaults: None,
            sandbox: SandboxSetting::Outside,
            when_asked,
            checkpoints,
            policy,
            environment_names: Vec::new(),
            gate_environment: GateEnvironment::default(),
            os_sandbox: None,
            credential_files: CredentialFiles::default(),
            extensions: None,
            added_tools: Vec::new(),
            hooks: Vec::new(),
            person: PersonAt::Terminal,
            job_tool: false,
            check: None,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap())
}

fn limits() -> Limits {
    Limits {
        max_turns: 20,
        max_seconds: MAX_SECONDS,
        max_cost_usd: None,
        wait_for_model_minutes: 0,
    }
}

fn build() -> BuildInfo {
    BuildInfo {
        version: "0.0.1".to_owned(),
        commit: "2222222222222222222222222222222222222222".to_owned(),
        dirty: false,
    }
}

/// A model whose replies are these calls, and then one that ends the prompt.
fn model(script: Vec<Vec<Block>>) -> ScriptedModel {
    let last = vec![Block::Text {
        text: "done".to_owned(),
    }];
    let calls = script
        .into_iter()
        .map(|blocks| reply(StopReason::ToolUse, blocks));
    ScriptedModel::new(calls.chain([reply(StopReason::EndTurn, last)]).collect())
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a script holds replies and failures side by side, so a reply comes as a Result"
)]
fn reply(stop: StopReason, blocks: Vec<Block>) -> Result<ModelReply, ModelFailure> {
    Ok(ModelReply {
        provider_content: ProviderContent {
            provider: Provider::OpenaiCompatible,
            message: json!({"role": "assistant", "blocks": blocks.len()}),
        },
        blocks,
        stop,
        usage: Some(Usage {
            input_tokens: 100,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            output_tokens: 10,
        }),
        model: "example-model-1".to_owned(),
        backend: None,
    })
}

fn call(id: &str, name: &str, input: Value) -> Block {
    Block::ToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        input,
    }
}

fn say(text: &str) -> Block {
    Block::Text {
        text: text.to_owned(),
    }
}

fn shell(id: &str, command: &str) -> Block {
    call(id, "shell", json!({"command": command}))
}

fn edit(id: &str, old: &str, new: &str) -> Block {
    let input = json!({"path": "state.txt", "old_text": old, "new_text": new});
    call(id, "edit", input)
}

thread_local! {
    /// The files that grow while the session of this thread's test works. Each test has a thread to
    /// itself, and its newest scratch folder holds them.
    static GROWING: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

/// Waits for `work` for as long as the session's store is asked more or its record grows.
async fn while_it_works<T>(work: impl Future<Output = T>) -> T {
    let growing = GROWING.with_borrow(Clone::clone);
    while_files_grow(&growing, work).await
}

/// A session under test, with the lines it has written so far.
struct Running {
    handle: SessionHandle,
    lines: Vec<Line>,
}

impl Running {
    /// Reads events up to a line that is `wanted`.
    async fn until(&mut self, wanted: impl Fn(&Entry) -> bool) {
        loop {
            if let Event::Recorded(line) = while_it_works(self.handle.events.recv()).await.unwrap()
            {
                self.lines.push(line);
                if self.lines.last().is_some_and(|line| wanted(&line.entry)) {
                    return;
                }
            }
        }
    }

    /// Reads events up to the first that says how far a snapshot is. No line but those before
    /// a call may come first.
    async fn until_progress(&mut self) -> SnapshotProgress {
        loop {
            match while_it_works(self.handle.events.recv()).await.unwrap() {
                Event::CheckpointProgress(progress) => return progress,
                Event::Recorded(line) => self.lines.push(line),
                Event::MessageDelta { .. }
                | Event::ModelProgress(_)
                | Event::ToolOutput { .. }
                | Event::CheckpointStore(_)
                | Event::RewindPreview { .. }
                | Event::RewindDifferences { .. }
                | Event::Changes(_)
                | Event::NotesDone
                | Event::HelperProgress { .. }
                | Event::InspectionDone(_)
                | Event::WorkspaceCopy(_)
                | Event::RewindRefused { .. } => {}
            }
        }
    }

    /// Waits until a command has printed something.
    async fn until_output(&mut self) {
        while !matches!(
            while_it_works(self.handle.events.recv()).await.unwrap(),
            Event::ToolOutput { .. }
        ) {}
    }

    async fn cancel(&self) {
        self.handle.commands.send(Command::Cancel).await.unwrap();
    }

    /// Waits for the prompt's end, and returns why it ended and every line.
    async fn end(mut self) -> (EndReason, Vec<Line>) {
        while let Some(event) = while_it_works(self.handle.events.recv()).await {
            if let Event::Recorded(line) = event {
                self.lines.push(line);
            }
        }
        (
            while_it_works(self.handle.finish()).await.unwrap(),
            self.lines,
        )
    }
}

/// What the record says of one call, or of a snapshot that failed.
#[derive(Debug, PartialEq)]
enum Said {
    Started(String, Option<String>),
    Finished(String, ToolStatus, Option<String>),
    NoCheckpoint(Option<String>, CheckpointFailure),
}

fn started(call: &str, before: Option<u32>) -> Said {
    Said::Started(call.to_owned(), before.map(snapshot))
}

fn finished(call: &str, status: ToolStatus, after: Option<u32>) -> Said {
    Said::Finished(call.to_owned(), status, after.map(snapshot))
}

fn no_checkpoint(call: Option<&str>, failure: CheckpointFailure) -> Said {
    Said::NoCheckpoint(call.map(str::to_owned), failure)
}

fn snapshot(number: u32) -> String {
    format!("snapshot {number}")
}

/// What `lines` say of calls and their snapshots, in order.
fn said(lines: &[Line]) -> Vec<Said> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallStarted {
                call_id,
                workspace_before,
                ..
            } => Some(Said::Started(call_id.clone(), workspace_before.clone())),
            Entry::ToolCallFinished {
                call_id,
                status,
                workspace_after,
                ..
            } => Some(Said::Finished(
                call_id.clone(),
                *status,
                workspace_after.clone(),
            )),
            Entry::CheckpointFailed { call_id, failure } => {
                Some(Said::NoCheckpoint(call_id.clone(), failure.clone()))
            }
            _ => None,
        })
        .collect()
}

fn git_failed() -> CheckpointFailure {
    CheckpointFailure::GitFailed {
        problem: "a made-up failure".to_owned(),
    }
}

/// A pipe that holds a snapshot up until the test writes to it, and the script that waits there.
fn hold(scratch: &Scratch) -> (PathBuf, String) {
    let pipe = scratch.path("store/hold");
    assert!(
        Program::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    (pipe, "cat hold > released".to_owned())
}

/// An answer that says how far the snapshot is and then never comes.
const STUCK: &str = r#"echo '{"progress":{"stored":0,"files":9000}}'
exec sleep 100"#;

const DONE: ToolStatus = ToolStatus::Completed;

#[tokio::test]
async fn every_call_that_runs_has_a_snapshot_on_each_side() {
    let scratch = Scratch::new();
    let policy = Policy {
        rules: vec![SourcedRule {
            rule: PolicyRule::Refuse(vec!["make".to_owned()]),
            from: "/home/dev/.halter/policy.toml".into(),
        }],
        ..Policy::default()
    };
    let script = vec![
        vec![
            shell("call_1", "echo one > state.txt"),
            edit("call_2", "one", "two"),
        ],
        vec![
            shell("call_3", "make"),
            call("call_4", "shell", json!({})),
            edit("call_5", "not there", "x"),
            shell("call_6", "true"),
        ],
    ];

    let running = scratch.start_with(&clock(), script, policy).await;
    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            finished("call_1", DONE, Some(3)),
            started("call_2", Some(4)),
            finished("call_2", DONE, Some(5)),
            finished("call_3", ToolStatus::RefusedByBoundary, None),
            finished("call_4", ToolStatus::Rejected, None),
            finished("call_5", ToolStatus::Failed, None),
            started("call_6", Some(6)),
            finished("call_6", DONE, Some(7)),
        ]
    );
    // The first is the one the session starts with.
    assert_eq!(
        scratch.seen(),
        ["start", "start", "one", "one", "two", "two", "two"]
    );
    // None of them can lose a file, so no time goes into asking what the snapshots lack.
    assert!(scratch.jobs().iter().all(|job| job["job"] != "notes"));
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is not the manifest");
    };
    assert_eq!(
        manifest.checkpoints,
        Some(Checkpoints::On {
            store: "workspace-1".to_owned(),
            git_version: "2.43.0".to_owned(),
        })
    );
}

#[tokio::test]
async fn the_first_call_waits_for_the_first_snapshot_and_the_client_hears_how_far_it_is() {
    let scratch = Scratch::new();
    let (pipe, wait) = hold(&scratch);
    let progress = r#"echo '{"progress":{"stored":0,"files":9000}}'"#;
    let answer = r#"echo '{"answer":{"Ok":"snapshot 1"}}'"#;
    scratch.answer(1, &format!("{progress}\n{wait}\n{answer}"));
    let script = vec![vec![shell("call_1", "true")]];
    let mut running = scratch.start(&clock(), script).await;

    let told = running.until_progress().await;
    if !running
        .lines
        .iter()
        .any(|line| matches!(line.entry, Entry::AssistantMessage { .. }))
    {
        running
            .until(|entry| matches!(entry, Entry::AssistantMessage { .. }))
            .await;
    }

    assert_eq!(
        told,
        SnapshotProgress {
            stored: 0,
            files: 9000
        }
    );
    fs::write(pipe, "go").unwrap();
    let (end, lines) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            finished("call_1", DONE, Some(3))
        ]
    );
}

#[tokio::test]
async fn a_failed_snapshot_gets_its_line_and_the_next_call_tries_again() {
    let scratch = Scratch::new();
    scratch.fail(1, &CheckpointFailure::LockBusy);
    scratch.fail(2, &git_failed());
    scratch.fail(3, &CheckpointFailure::DiskFull);
    scratch.fail(5, &CheckpointFailure::DiskFull);
    let script = vec![vec![
        shell("call_1", "echo one > state.txt"),
        edit("call_2", "one", "two"),
        shell("call_3", "true"),
    ]];

    let (end, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines),
        [
            no_checkpoint(None, CheckpointFailure::LockBusy),
            no_checkpoint(Some("call_1"), git_failed()),
            started("call_1", None),
            no_checkpoint(Some("call_1"), CheckpointFailure::DiskFull),
            finished("call_1", DONE, None),
            started("call_2", Some(4)),
            no_checkpoint(Some("call_2"), CheckpointFailure::DiskFull),
            finished("call_2", DONE, None),
            started("call_3", Some(6)),
            finished("call_3", DONE, Some(7)),
        ]
    );
}

#[tokio::test]
async fn a_workspace_over_the_limit_is_said_once_and_ends_the_snapshots() {
    let scratch = Scratch::new();
    let over = CheckpointFailure::OverLimit {
        files: 400_000,
        bytes: 1,
    };
    scratch.fail(1, &over);
    let script = vec![vec![shell("call_1", "true"), shell("call_2", "true")]];

    let (end, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines),
        [
            no_checkpoint(None, over),
            started("call_1", None),
            finished("call_1", DONE, None),
            started("call_2", None),
            finished("call_2", DONE, None),
        ]
    );
    assert_eq!(scratch.seen().len(), 1);
}

#[tokio::test]
async fn a_workspace_that_grows_over_the_limit_ends_the_snapshots() {
    let scratch = Scratch::new();
    let over = CheckpointFailure::OverLimit {
        files: 400_000,
        bytes: 1,
    };
    scratch.fail(3, &over);
    let script = vec![vec![shell("call_1", "true"), shell("call_2", "true")]];

    let (end, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            no_checkpoint(Some("call_1"), over),
            finished("call_1", DONE, None),
            started("call_2", None),
            finished("call_2", DONE, None),
        ]
    );
    assert_eq!(scratch.seen().len(), 3);
}

#[tokio::test]
async fn a_rewind_of_a_workspace_that_grew_over_the_limit_is_refused_with_that_reason() {
    let scratch = Scratch::new();
    let script = vec![vec![shell("call_1", "true")]];
    let (_, lines) = scratch.start(&clock(), script).await.end().await;
    let started = lines
        .iter()
        .find(|line| matches!(line.entry, Entry::PromptStarted { .. }));
    let over = CheckpointFailure::OverLimit {
        files: 400_000,
        bytes: 1,
    };
    let first = u32::try_from(scratch.seen().len()).unwrap() + 1;
    scratch.fail(first, &over);

    let (stopped, setup) = stopped(&scratch, None).await;
    let to = RewindTo {
        target: started.unwrap().parent.unwrap(),
        kind: RewindKind::FilesAndConversation,
        include: Include::default(),
    };
    let refused = Box::pin(rewind(stopped, setup, to)).await.unwrap();

    assert_eq!(
        refused.unwrap_err(),
        RewindRefused::Files(FilesUntouched::SnapshotFailed { failure: over })
    );
}

#[tokio::test]
async fn a_failed_first_snapshot_is_recorded_though_the_next_one_is_cancelled() {
    let scratch = Scratch::new();
    scratch.fail(1, &CheckpointFailure::DiskFull);
    scratch.answer(2, STUCK);
    let script = vec![vec![shell("call_1", "true")]];
    let mut running = scratch.start(&clock(), script).await;
    running.until_progress().await;
    running.cancel().await;

    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(
        said(&lines),
        [
            no_checkpoint(None, CheckpointFailure::DiskFull),
            finished("call_1", ToolStatus::NotRun, None),
        ]
    );
}

#[tokio::test]
async fn a_cancel_during_the_snapshot_before_a_call_keeps_the_call_from_running() {
    for (number, call) in [
        (1, shell("call_1", "echo ran > state.txt")),
        (2, shell("call_1", "echo ran > state.txt")),
        (2, edit("call_1", "start", "ran")),
    ] {
        let scratch = Scratch::new();
        scratch.answer(number, STUCK);
        let mut running = scratch.start(&clock(), vec![vec![call]]).await;
        running.until_progress().await;
        running.cancel().await;

        let (end, lines) = running.end().await;

        assert_eq!(end, EndReason::Cancelled);
        assert_eq!(said(&lines), [finished("call_1", ToolStatus::NotRun, None)]);
        let state = fs::read_to_string(scratch.path("workspace/state.txt")).unwrap();
        assert_eq!(state, "start\n");
    }
}

#[tokio::test]
async fn a_cancel_during_the_snapshot_after_a_call_ends_the_prompt_and_keeps_the_result() {
    for call in [
        shell("call_1", "echo ran > state.txt"),
        edit("call_1", "start", "ran"),
    ] {
        let scratch = Scratch::new();
        scratch.answer(3, STUCK);
        let script = vec![vec![call, shell("call_2", "true")]];
        let mut running = scratch.start(&clock(), script).await;
        running.until_progress().await;
        running.cancel().await;

        let (end, lines) = running.end().await;

        assert_eq!(end, EndReason::Cancelled);
        assert_eq!(
            said(&lines),
            [
                started("call_1", Some(2)),
                no_checkpoint(Some("call_1"), CheckpointFailure::Stopped),
                finished("call_1", DONE, None),
                finished("call_2", ToolStatus::NotRun, None),
            ]
        );
    }
}

#[tokio::test]
async fn a_cancelled_command_still_has_its_snapshot_after() {
    let scratch = Scratch::new();
    let command = "echo half > state.txt; echo ready; exec sleep 100";
    let mut running = scratch
        .start(&clock(), vec![vec![shell("call_1", command)]])
        .await;
    running.until_output().await;
    running.cancel().await;

    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(
        said(&lines),
        [finished("call_1", ToolStatus::Cancelled, Some(3))]
    );
    assert_eq!(scratch.seen()[2], "half");
}

#[tokio::test]
async fn a_message_that_comes_during_a_snapshot_is_recorded_at_once() {
    let scratch = Scratch::new();
    let (pipe, wait) = hold(&scratch);
    let answer = r#"echo '{"answer":{"Ok":"snapshot 2"}}'"#;
    let progress = r#"echo '{"progress":{"stored":0,"files":9000}}'"#;
    scratch.answer(2, &format!("{progress}\n{wait}\n{answer}"));
    let script = vec![vec![shell("call_1", "true")]];
    let mut running = scratch.start(&clock(), script).await;
    running.until_progress().await;

    let message = Command::Message("and the other one".to_owned());
    running.handle.commands.send(message).await.unwrap();
    running
        .until(|entry| matches!(entry, Entry::UserMessage { .. }))
        .await;

    assert_eq!(said(&running.lines), []);
    fs::write(pipe, "go").unwrap();
    let (end, lines) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            finished("call_1", DONE, Some(3))
        ]
    );
}

#[tokio::test]
async fn a_prompt_whose_time_runs_out_during_a_snapshot_ends_without_the_call() {
    let scratch = Scratch::new();
    let clock = clock();
    scratch.answer(1, "exec sleep 100");
    let script = vec![vec![shell("call_1", "echo ran > state.txt")]];
    let running = scratch.start(&clock, script).await;

    while_it_works(clock.advance_through_sleep(Duration::from_secs(MAX_SECONDS))).await;
    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::TimeCap);
    assert_eq!(said(&lines), [finished("call_1", ToolStatus::NotRun, None)]);
}

#[tokio::test]
async fn a_snapshot_after_a_call_ends_with_the_prompts_time() {
    let scratch = Scratch::new();
    let clock = clock();
    scratch.answer(3, STUCK);
    let script = vec![vec![shell("call_1", "true"), shell("call_2", "true")]];
    let mut running = scratch.start(&clock, script).await;
    running.until_progress().await;

    while_it_works(clock.advance_through_sleep(Duration::from_secs(MAX_SECONDS))).await;
    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::TimeCap);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            no_checkpoint(Some("call_1"), CheckpointFailure::TimedOut),
            finished("call_1", DONE, None),
            finished("call_2", ToolStatus::NotRun, None),
        ]
    );
}

#[tokio::test]
async fn a_snapshot_after_a_command_that_ran_out_of_time_has_ten_seconds_more() {
    let scratch = Scratch::new();
    let clock = clock();
    scratch.answer(3, STUCK);
    let input = json!({"command": "echo ready; exec sleep 100", "timeout_seconds": MAX_SECONDS});
    let script = vec![vec![call("call_1", "shell", input)]];
    let mut running = scratch.start(&clock, script).await;
    running.until_output().await;

    while_it_works(clock.advance_through_sleep(Duration::from_secs(MAX_SECONDS))).await;
    running.until_progress().await;
    while_it_works(clock.advance_through_sleep(Duration::from_secs(10))).await;
    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::TimeCap);
    assert_eq!(
        said(&lines),
        [
            no_checkpoint(Some("call_1"), CheckpointFailure::TimedOut),
            finished("call_1", ToolStatus::TimedOut, None),
        ]
    );
}

#[tokio::test]
async fn the_users_settings_reach_the_store_which_is_tidied_after_the_first_snapshot() {
    for (ignored_files, ignored_bytes) in [(true, json!(1024 * 1024)), (false, json!(null))] {
        let scratch = Scratch::new();
        let policy = Policy {
            checkpoints: CheckpointSettings {
                enabled: true,
                max_file_mb: 3,
                keep_days: 7,
                ignored_files,
            },
            ..Policy::default()
        };
        let (pipe, wait) = hold(&scratch);
        // The second snapshot is held until the store has been asked to tidy.
        scratch.answer(
            2,
            &format!("{wait}\n{}", r#"echo '{"answer":{"Ok":"snapshot 2"}}'"#),
        );
        let script = vec![vec![shell("call_1", "true")]];
        let running = scratch.start_with(&clock(), script, policy).await;
        while_it_works(async {
            while scratch.jobs().iter().all(|job| job["job"] != "tidy") {
                tokio::task::yield_now().await;
            }
        })
        .await;
        fs::write(pipe, "go").unwrap();
        let (end, _) = running.end().await;

        assert_eq!(end, EndReason::Completed);
        let jobs = scratch.jobs();
        assert_eq!(jobs[0]["job"], "snapshot");
        assert_eq!(jobs[0]["session"], SESSION);
        let limits = &jobs[0]["coverage"]["limits"];
        assert_eq!(limits["file_bytes"], 3 * 1024 * 1024);
        assert_eq!(limits["ignored_file_bytes"], ignored_bytes);
        assert_eq!(limits["files"], 300_000);
        let tidied: Vec<&Value> = jobs.iter().filter(|job| job["job"] == "tidy").collect();
        assert_eq!(tidied, [&json!({"job": "tidy", "keep_days": 7})]);
    }
}

/// What an open session said of the store, with the number of the last snapshot in place of all
/// it holds.
async fn told_of_store(session: &mut OpenSessionHandle) -> Result<u64, CheckpointFailure> {
    loop {
        if let Event::CheckpointStore(told) = while_it_works(session.events.recv()).await.unwrap() {
            return told.map(|store| store.unwrap().files);
        }
    }
}

async fn send(session: &OpenSessionHandle, text: &str) {
    let message = Command::Message(text.to_owned());
    session.commands.send(message).await.unwrap();
}

/// Closes an open session and returns every event it still sent.
async fn close(mut session: OpenSessionHandle) -> Vec<Event> {
    session.commands.send(Command::Close).await.unwrap();
    let mut events = Vec::new();
    while let Some(event) = while_it_works(session.events.recv()).await {
        events.push(event);
    }
    while_it_works(session.finish()).await.unwrap();
    events
}

#[tokio::test]
async fn an_open_session_tells_of_the_store_when_it_starts_is_tidied_and_after_each_prompt() {
    let scratch = Scratch::new();
    let edits = vec![
        vec![edit("call_1", "start", "one")],
        vec![edit("call_2", "one", "two")],
    ];
    let mut session = scratch.open(edits).await;
    assert_eq!(told_of_store(&mut session).await, Ok(1));
    assert_eq!(told_of_store(&mut session).await, Ok(1));

    // The two edits take four more snapshots, and only the last is told of.
    send(&session, "change it twice").await;
    assert_eq!(told_of_store(&mut session).await, Ok(5));
    let left = close(session).await;
    assert!(
        !left
            .iter()
            .any(|event| matches!(event, Event::CheckpointStore(_)))
    );
    let mut jobs = scratch.jobs();
    jobs.retain(|job| job["job"] == "summary");
    assert_eq!(jobs.len(), 3);
}

#[tokio::test]
async fn an_open_session_tells_at_once_when_snapshots_stop_working_and_when_they_work_again() {
    let scratch = Scratch::new();
    scratch.fail(1, &CheckpointFailure::DiskFull);
    let (pipe, wait) = hold(&scratch);
    scratch.answer(
        3,
        &format!(
            "{wait}\n{}",
            r#"echo '{"answer":{"Err":{"kind":"lock_busy"}}}'"#
        ),
    );
    let script = vec![vec![edit("call_1", "start", "one")]];
    let mut session = scratch.open(script).await;
    let full = Err(CheckpointFailure::DiskFull);
    assert_eq!(told_of_store(&mut session).await, full);
    // The store was tidied, and nothing new is known.
    assert_eq!(told_of_store(&mut session).await, full);

    send(&session, "change it").await;
    assert_eq!(told_of_store(&mut session).await, Ok(2));
    fs::write(pipe, "go").unwrap();
    assert_eq!(
        told_of_store(&mut session).await,
        Err(CheckpointFailure::LockBusy)
    );
    close(session).await;
}

#[tokio::test]
async fn an_open_session_tells_when_a_snapshot_ran_out_of_the_prompts_time() {
    let scratch = Scratch::new();
    let clock = clock();
    scratch.answer(3, STUCK);
    let script = vec![vec![edit("call_1", "start", "one")]];
    let mut session = scratch.open_at(&clock, script).await;
    assert_eq!(told_of_store(&mut session).await, Ok(1));
    assert_eq!(told_of_store(&mut session).await, Ok(1));

    send(&session, "change it").await;
    let events = &mut session.events;
    while !matches!(
        while_it_works(events.recv()).await.unwrap(),
        Event::CheckpointProgress(_)
    ) {}
    while_it_works(clock.advance_through_sleep(Duration::from_secs(MAX_SECONDS))).await;
    assert_eq!(
        told_of_store(&mut session).await,
        Err(CheckpointFailure::TimedOut)
    );
    let left = close(session).await;
    assert!(
        !left
            .iter()
            .any(|event| matches!(event, Event::CheckpointStore(_)))
    );
}

#[tokio::test]
async fn a_store_that_cannot_be_looked_at_is_told_of_without_what_it_holds() {
    let scratch = Scratch::new();
    fs::write(scratch.path("store/no_summary"), "").unwrap();
    let mut session = scratch.open(Vec::new()).await;
    let told = loop {
        if let Event::CheckpointStore(told) = while_it_works(session.events.recv()).await.unwrap() {
            break told;
        }
    };
    assert_eq!(told, Ok(None));
    close(session).await;
}

#[tokio::test]
async fn a_run_nobody_watches_never_looks_at_the_store() {
    let scratch = Scratch::new();
    let script = vec![vec![edit("call_1", "start", "one")]];
    let running = scratch.start(&clock(), script).await;
    assert_eq!(running.end().await.0, EndReason::Completed);
    assert!(scratch.jobs().iter().all(|job| job["job"] != "summary"));
}

/// Runs a session with one edit, cuts its record off just after the edit's intent line and puts
/// the file back, as when Halter was killed there. `keep` changes each line that is left.
async fn cut_off_before_the_edit(scratch: &Scratch, keep: impl Fn(&mut Value)) {
    cut_off_during(scratch, edit("call_1", "start", "changed"), keep).await;
    fs::write(scratch.path("workspace/state.txt"), "start\n").unwrap();
}

/// Runs a session with this one call and cuts its record off just after the call's intent line,
/// as when Halter was killed there. `keep` changes each line that is left.
async fn cut_off_during(scratch: &Scratch, call: Block, keep: impl Fn(&mut Value)) {
    let (end, _) = scratch.start(&clock(), vec![vec![call]]).await.end().await;
    assert_eq!(end, EndReason::Completed);
    cut_after(scratch, "tool_call_started", keep);
}

/// Leaves of the record only what comes before the end of its first line of the type `last`, each
/// line as `keep` left it. The stand-in for the store counts from the start again.
fn cut_after(scratch: &Scratch, last: &str, keep: impl Fn(&mut Value)) {
    fs::remove_file(scratch.path("store/seen")).unwrap();
    fs::remove_file(scratch.path("store/jobs")).unwrap();
    let record = scratch.path(&format!("sessions/{SESSION}/record.jsonl"));
    let mut left = String::new();
    for line in fs::read_to_string(&record).unwrap().lines() {
        let mut line: Value = serde_json::from_str(line).unwrap();
        let is_the_last = line["type"] == last;
        keep(&mut line);
        left.push_str(&line.to_string());
        left.push('\n');
        if is_the_last {
            break;
        }
    }
    fs::write(record, left).unwrap();
}

/// Carries the session on, whose model then runs `command`, and returns the new lines.
async fn carry_on(scratch: &Scratch, command: &str) -> Vec<Line> {
    carry_on_with(scratch, None, vec![vec![shell("call_2", command)]]).await
}

/// The stopped session, and what a process that takes it over brings.
async fn stopped(
    scratch: &Scratch,
    decision: Option<ResumeDecision>,
) -> (StoppedSession, ResumeSetup<ManualClock>) {
    let stopped = StoppedSession::open(&scratch.path("sessions"), SESSION).unwrap();
    let setup = ResumeSetup {
        refuses_unreadable: false,
        limits: limits(),
        halter: build(),
        clock: clock(),
        policy: Policy::default(),
        when_asked: WhenAsked::Refuse,
        environment_names: Vec::new(),
        gate_environment: GateEnvironment::default(),
        os_sandbox: None,
        checkpoints: scratch.store(&CheckpointSettings::default()).await,
        skills: None,
        person: PersonAt::Terminal,
        decision,
        check: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
    };
    (stopped, setup)
}

/// Carries the session on with the answer `decision` to its open question, and returns the new
/// lines.
async fn carry_on_with(
    scratch: &Scratch,
    decision: Option<ResumeDecision>,
    script: Vec<Vec<Block>>,
) -> Vec<Line> {
    let (stopped, setup) = stopped(scratch, decision).await;
    let running = Running {
        handle: resume(stopped, setup, None, model(script), None).unwrap(),
        lines: Vec::new(),
    };
    let (end, lines) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    lines
}

/// How long a resume waits before it takes a cut-off call's second snapshot.
const UNTIL_GONE: Duration = Duration::from_secs(3);

/// Takes the session over two hours after it was cut off, with a model that then runs one
/// command.
async fn take_over(scratch: &Scratch) -> (ManualClock, Running) {
    let checkpoints = scratch.store(&CheckpointSettings::default()).await;
    take_over_with(scratch, checkpoints, limits()).await
}

async fn take_over_with(
    scratch: &Scratch,
    checkpoints: CheckpointSetup,
    limits: Limits,
) -> (ManualClock, Running) {
    let (stopped, setup) = stopped(scratch, None).await;
    let clock = ManualClock::new("2027-01-10T11:00:00Z".parse().unwrap());
    let setup = ResumeSetup {
        limits,
        clock: clock.clone(),
        checkpoints,
        ..setup
    };
    let script = vec![vec![shell("call_2", "true")]];
    let running = Running {
        handle: resume(stopped, setup, None, model(script), None).unwrap(),
        lines: Vec::new(),
    };
    (clock, running)
}

/// Waits out the time a left command may still have, and returns the lines of the resume.
async fn end_after_the_wait((clock, running): (ManualClock, Running)) -> Vec<Line> {
    while_it_works(clock.advance_through_sleep(UNTIL_GONE)).await;
    let (end, lines) = running.end().await;
    assert_eq!(end, EndReason::Completed);
    lines
}

/// The result of the call `wanted`, and whether its line was closed late.
fn result_of(lines: &[Line], wanted: &str) -> (String, bool) {
    let found = lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallFinished {
            call_id,
            output,
            closed_late,
            ..
        } if call_id == wanted => Some((output.clone(), *closed_late)),
        _ => None,
    });
    found.unwrap()
}

fn checkpoints_of_the_resume(lines: &[Line]) -> Option<&Checkpoints> {
    let Entry::SessionResumed { checkpoints, .. } = &lines[0].entry else {
        panic!("the first line of a resume says so: {:?}", lines[0].entry);
    };
    checkpoints.as_ref()
}

#[tokio::test]
async fn a_cut_off_command_gets_its_second_snapshot_and_a_list_of_what_changed() {
    let scratch = Scratch::new();
    let command = shell("call_1", "echo half > state.txt");
    cut_off_during(&scratch, command, |_| ()).await;
    let file = |contents: &str| json!({"at": "file", "contents": contents, "mode": 420});
    let changes = json!([
        {"path": "dist/app.js", "before": file("a"), "after": {"at": "nothing"}},
        {"path": "state.txt", "before": file("a"), "after": file("b")},
    ]);
    let answer = json!({"answer": {"Ok": [{"changes": changes, "not_known": []}]}});
    fs::write(
        scratch.path("store/answers/compare"),
        format!("echo '{answer}'"),
    )
    .unwrap();

    let lines = end_after_the_wait(take_over(&scratch).await).await;

    assert!(matches!(
        checkpoints_of_the_resume(&lines),
        Some(Checkpoints::On { .. })
    ));
    assert_eq!(
        said(&lines),
        [
            finished("call_1", ToolStatus::Unknown, Some(2)),
            started("call_2", Some(3)),
            finished("call_2", DONE, Some(4)),
        ]
    );
    let compared: Vec<Value> = scratch.jobs();
    let compared = compared.iter().find(|job| job["job"] == "compare").unwrap();
    assert_eq!(
        compared["pairs"],
        json!([{"before": "snapshot 2", "after": "snapshot 2"}])
    );
    let (text, closed_late) = result_of(&lines, "call_1");
    assert!(closed_late);
    assert_eq!(
        text,
        "The harness stopped while this command was running, so it may have run in part or in \
         full.\n\
         Changed on disk between its start and now: \"dist/app.js\" (deleted), \"state.txt\" \
         (changed).\n\
         It started 2 hours ago, so some of these changes may be someone else's.\n\
         This list shows files only. It can't show whether a request to another machine went \
         through.\n\
         Check what happened before you run it again."
    );
    let (_, closed_late) = result_of(&lines, "call_2");
    assert!(!closed_late);
}

#[tokio::test]
async fn a_cut_off_command_is_given_time_to_end_before_its_second_snapshot() {
    let scratch = Scratch::new();
    cut_off_during(&scratch, shell("call_1", "true"), |_| ()).await;
    let (clock, mut running) = take_over(&scratch).await;
    running
        .until(|entry| matches!(entry, Entry::SessionResumed { .. }))
        .await;
    while_it_works(async {
        // A command that Halter left behind writes once more.
        fs::write(scratch.path("workspace/state.txt"), "its last words\n").unwrap();
        clock.advance_through_sleep(UNTIL_GONE).await;
    })
    .await;
    running.end().await;
    assert_eq!(scratch.seen()[1], "its last words");
}

#[tokio::test]
async fn a_result_without_a_list_says_so() {
    let no_list = "Halter has no list of what changed on disk since it started.";
    let gone = "echo '{\"answer\":{\"Ok\":[null]}}'";
    let failed = json!({"answer": {"Err": git_failed()}});
    for answer in [gone.to_owned(), format!("echo '{failed}'")] {
        let scratch = Scratch::new();
        cut_off_during(&scratch, shell("call_1", "true"), |_| ()).await;
        fs::write(scratch.path("store/answers/compare"), &answer).unwrap();
        let lines = end_after_the_wait(take_over(&scratch).await).await;
        let (text, closed_late) = result_of(&lines, "call_1");
        assert!(text.contains(no_list), "{answer}: {text}");
        assert!(closed_late, "{answer}");
    }

    // With the second snapshot failed there is nothing to compare.
    let scratch = Scratch::new();
    cut_off_during(&scratch, shell("call_1", "true"), |_| ()).await;
    scratch.fail(2, &git_failed());
    let lines = end_after_the_wait(take_over(&scratch).await).await;
    assert_eq!(
        said(&lines)[..2],
        [
            no_checkpoint(Some("call_1"), git_failed()),
            finished("call_1", ToolStatus::Unknown, None),
        ]
    );
    let (text, closed_late) = result_of(&lines, "call_1");
    assert!(text.contains(no_list), "{text}");
    assert!(!closed_late);
}

#[tokio::test]
async fn a_cut_off_call_with_no_second_snapshot_to_take_is_closed_at_once() {
    // One time the resume takes no checkpoints, and one time the call had no first snapshot.
    for has_before in [true, false] {
        let scratch = Scratch::new();
        cut_off_during(&scratch, shell("call_1", "true"), |line| {
            if !has_before {
                line.as_object_mut().unwrap().remove("workspace_before");
            }
        })
        .await;
        let checkpoints = if has_before {
            CheckpointSetup::Off(CheckpointsOff::Flag)
        } else {
            scratch.store(&CheckpointSettings::default()).await
        };
        let (_, running) = take_over_with(&scratch, checkpoints, limits()).await;

        let (_, lines) = running.end().await;

        assert_eq!(
            said(&lines)[0],
            finished("call_1", ToolStatus::Unknown, None)
        );
        let (text, closed_late) = result_of(&lines, "call_1");
        assert!(text.contains("Halter has no list"), "{text}");
        assert!(!closed_late);
    }
}

#[tokio::test]
async fn a_failed_first_snapshot_of_a_resume_is_said_before_the_second_of_the_cut_off_call() {
    let scratch = Scratch::new();
    cut_off_during(&scratch, shell("call_1", "true"), |_| ()).await;
    scratch.fail(1, &git_failed());
    let lines = end_after_the_wait(take_over(&scratch).await).await;
    assert_eq!(
        said(&lines)[..2],
        [
            no_checkpoint(None, git_failed()),
            finished("call_1", ToolStatus::Unknown, Some(2)),
        ]
    );
}

#[tokio::test]
async fn a_cancel_while_a_cut_off_call_is_closed_ends_the_prompt_with_its_result_written() {
    // While a left command may still run, during the second snapshot, and during the comparison.
    for held in ["wait", "snapshot", "compare"] {
        let scratch = Scratch::new();
        cut_off_during(&scratch, shell("call_1", "true"), |_| ()).await;
        let (pipe, wait) = hold(&scratch);
        match held {
            "snapshot" => scratch.answer(2, &wait),
            "compare" => fs::write(scratch.path("store/answers/compare"), &wait).unwrap(),
            _ => {}
        }
        let (clock, mut running) = take_over(&scratch).await;
        running
            .until(|entry| matches!(entry, Entry::SessionResumed { .. }))
            .await;
        // The store waits for as long as the pipe is open.
        let mut open_pipe = None;
        if held != "wait" {
            while_it_works(clock.advance_through_sleep(UNTIL_GONE)).await;
            // The pipe opens once the store reads it.
            let opened =
                on_a_thread(move || fs::OpenOptions::new().write(true).open(pipe).unwrap());
            open_pipe = Some(while_it_works(opened).await.unwrap());
        }
        running.cancel().await;

        let (end, lines) = running.end().await;

        drop(open_pipe);
        assert_eq!(end, EndReason::Cancelled, "{held}");
        let stopped = no_checkpoint(Some("call_1"), CheckpointFailure::Stopped);
        let expected = if held == "compare" {
            vec![finished("call_1", ToolStatus::Unknown, Some(2))]
        } else {
            vec![stopped, finished("call_1", ToolStatus::Unknown, None)]
        };
        assert_eq!(said(&lines), expected, "{held}");
        assert_eq!(result_of(&lines, "call_1").1, held == "compare", "{held}");
    }
}

#[tokio::test]
async fn closing_a_cut_off_call_has_ten_seconds_when_the_prompts_time_is_over() {
    // While the snapshot the resume begins with takes too long, and while the comparison does.
    for stuck in ["first", "compare"] {
        let scratch = Scratch::new();
        cut_off_during(&scratch, shell("call_1", "true"), |_| ()).await;
        let (pipe, wait) = hold(&scratch);
        match stuck {
            "first" => scratch.answer(1, &wait),
            _ => fs::write(scratch.path("store/answers/compare"), &wait).unwrap(),
        }
        let checkpoints = scratch.store(&CheckpointSettings::default()).await;
        let short = Limits {
            max_seconds: UNTIL_GONE.as_secs(),
            ..limits()
        };
        let (clock, running) = take_over_with(&scratch, checkpoints, short).await;
        while_it_works(clock.advance_through_sleep(UNTIL_GONE)).await;
        // The pipe opens once the store reads it.
        let opened = on_a_thread(move || fs::OpenOptions::new().write(true).open(pipe).unwrap());
        let open_pipe = while_it_works(opened).await.unwrap();
        // The ten seconds for the first snapshot began with the wait for the command's end.
        let left = if stuck == "first" { 7 } else { 10 };
        while_it_works(clock.advance_through_sleep(Duration::from_secs(left))).await;

        let (end, lines) = running.end().await;

        drop(open_pipe);
        assert_eq!(end, EndReason::TimeCap, "{stuck}");
        let (text, _) = result_of(&lines, "call_1");
        assert!(text.contains("Halter has no list"), "{stuck}: {text}");
        let late = no_checkpoint(Some("call_1"), CheckpointFailure::TimedOut);
        let expected = if stuck == "first" {
            vec![late, finished("call_1", ToolStatus::Unknown, None)]
        } else {
            vec![finished("call_1", ToolStatus::Unknown, Some(2))]
        };
        assert_eq!(said(&lines), expected, "{stuck}");
    }
}

#[tokio::test]
async fn a_rewind_takes_no_second_snapshot_of_an_edit_that_was_never_made() {
    let scratch = Scratch::new();
    cut_off_before_the_edit(&scratch, |_| ()).await;
    let (stopped, setup) = stopped(&scratch, None).await;
    let to = RewindTo {
        target: 0,
        kind: RewindKind::Conversation,
        include: Include::default(),
    };

    // The clock stands still, so a wait for the call's command to end would never be over.
    let rewound = while_it_works(Box::pin(rewind(stopped, setup, to))).await;

    assert!(matches!(
        rewound.unwrap().unwrap().entry,
        Entry::Rewound { .. }
    ));
    let lines = halter_core::record::read_lines(&scratch.path("sessions"), SESSION).unwrap();
    assert_eq!(
        said(&lines).last(),
        Some(&finished("call_1", ToolStatus::Cancelled, None))
    );
    assert!(!result_of(&lines, "call_1").1);
}

#[tokio::test]
async fn a_cut_off_edit_that_is_made_on_resume_has_its_second_snapshot_closed_late() {
    let scratch = Scratch::new();
    cut_off_before_the_edit(&scratch, |_| ()).await;

    let lines = end_after_the_wait(take_over(&scratch).await).await;

    assert_eq!(
        said(&lines),
        [
            finished("call_1", DONE, Some(2)),
            started("call_2", Some(3)),
            finished("call_2", DONE, Some(4)),
        ]
    );
    assert!(result_of(&lines, "call_1").1);
    // The second snapshot saw the edit.
    assert_eq!(scratch.seen()[1], "changed");
}

#[tokio::test]
async fn a_cut_off_edit_that_had_landed_has_its_second_snapshot_closed_late() {
    let scratch = Scratch::new();
    let landed = edit("call_1", "start", "changed");
    cut_off_during(&scratch, landed, |_| ()).await;

    let lines = end_after_the_wait(take_over(&scratch).await).await;

    assert_eq!(said(&lines)[0], finished("call_1", DONE, Some(2)));
    let (text, closed_late) = result_of(&lines, "call_1");
    assert!(
        text.contains("the harness stopped before it could say so"),
        "{text}"
    );
    assert!(closed_late);
}

/// Turns a line into what a Halter without checkpoints wrote.
fn to_an_older_format(line: &mut Value) {
    let line = line.as_object_mut().expect("a line is an object");
    line.remove("checkpoints");
    line.remove("workspace_before");
    if let Some(version) = line.get_mut("schema_version") {
        *version = json!(2);
    }
}

#[tokio::test]
async fn a_session_from_an_older_record_format_takes_no_snapshots_when_it_is_carried_on() {
    let scratch = Scratch::new();
    cut_off_before_the_edit(&scratch, to_an_older_format).await;

    let lines = carry_on(&scratch, "true").await;

    assert_eq!(checkpoints_of_the_resume(&lines), None);
    assert_eq!(
        said(&lines),
        [
            finished("call_1", DONE, None),
            started("call_2", None),
            finished("call_2", DONE, None),
        ]
    );
    assert!(!scratch.path("store/seen").exists());
}

/// What each question of the session said was found.
fn asked(lines: &[Line]) -> Vec<Vec<Finding>> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ApprovalRequested {
                question: Question::Command { findings, .. },
                ..
            } => Some(findings.clone()),
            _ => None,
        })
        .collect()
}

/// The finding that `words` would lose files of the workspace.
fn loses(words: &[&str]) -> Finding {
    Finding::Listed {
        effect: Effect::WorkspaceLoss,
        words: words.iter().map(|&word| word.to_owned()).collect(),
    }
}

const LOSE: &str = "rm -rf state.txt";
const LOSE_TWICE: &str = "rm -rf build; rm -rf state.txt";

#[tokio::test]
async fn a_command_that_loses_files_runs_unasked_once_its_snapshot_is_taken() {
    let scratch = Scratch::new();
    let script = vec![vec![shell("call_1", LOSE)]];

    let (_, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(asked(&lines), Vec::<Vec<Finding>>::new());
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            finished("call_1", DONE, Some(2)),
        ]
    );
}

#[tokio::test]
async fn a_command_that_destroys_git_history_is_asked_about_though_its_snapshot_works() {
    let scratch = Scratch::new();
    let script = vec![vec![shell("call_1", "rm -rf .git")]];

    let (_, lines) = scratch.start(&clock(), script).await.end().await;

    let finding = Finding::Listed {
        effect: Effect::LocalHistoryLoss,
        words: ["rm", "-rf", ".git"].map(str::to_owned).into(),
    };
    assert_eq!(asked(&lines), [[finding]]);
    assert_eq!(
        said(&lines),
        [finished("call_1", ToolStatus::RefusedByBoundary, None)]
    );
}

#[tokio::test]
async fn a_command_that_loses_files_is_asked_about_when_its_snapshot_fails() {
    let scratch = Scratch::new();
    scratch.fail(2, &git_failed());
    let script = vec![vec![shell("call_1", LOSE_TWICE), shell("call_2", LOSE)]];

    let (_, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(
        asked(&lines),
        [[
            loses(&["rm", "-rf", "build"]),
            loses(&["rm", "-rf", "state.txt"])
        ]]
    );
    assert_eq!(
        said(&lines),
        [
            no_checkpoint(Some("call_1"), git_failed()),
            finished("call_1", ToolStatus::RefusedByBoundary, None),
            started("call_2", Some(3)),
            finished("call_2", DONE, Some(3)),
        ],
        "the second call's own snapshot works, so it runs"
    );
}

#[tokio::test]
async fn an_allowed_command_that_loses_files_gets_one_more_try_at_its_snapshot() {
    let scratch = Scratch::new();
    scratch.fail(2, &git_failed());
    let script = vec![vec![shell("call_1", LOSE)]];
    let policy = Policy::default();
    let store = scratch.store(&policy.checkpoints).await;

    let running = scratch.start_asking(&clock(), script, policy, store, WhenAsked::Allow);
    let (_, lines) = running.end().await;

    assert_eq!(asked(&lines).len(), 1);
    assert_eq!(
        said(&lines),
        [
            no_checkpoint(Some("call_1"), git_failed()),
            started("call_1", Some(3)),
            finished("call_1", DONE, Some(3)),
        ]
    );
}

#[tokio::test]
async fn a_command_that_loses_files_nobody_has_saved_yet_is_asked_about() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path("workspace/build")).unwrap();
    scratch.not_known(2, &["build"]);
    scratch.not_known(3, &["build"]);
    let script = vec![vec![shell("call_1", LOSE), shell("call_2", LOSE_TWICE)]];

    let (_, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(asked(&lines), [[loses(&["rm", "-rf", "build"])]]);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            finished("call_1", DONE, Some(2)),
            finished("call_2", ToolStatus::RefusedByBoundary, None),
        ]
    );
}

#[tokio::test]
async fn an_allowed_command_that_loses_unsaved_files_runs_as_it_was_asked_about() {
    let scratch = Scratch::new();
    for number in 2..=3 {
        scratch.not_known(number, &["state.txt"]);
    }
    let script = vec![vec![shell("call_1", LOSE)]];
    let policy = Policy::default();
    let store = scratch.store(&policy.checkpoints).await;

    let running = scratch.start_asking(&clock(), script, policy, store, WhenAsked::Allow);
    let (_, lines) = running.end().await;

    assert_eq!(asked(&lines), [[loses(&["rm", "-rf", "state.txt"])]]);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(3)),
            finished("call_1", DONE, Some(3))
        ]
    );
}

#[tokio::test]
async fn a_command_that_loses_files_is_asked_about_when_its_snapshot_cannot_be_read() {
    let scratch = Scratch::new();
    fs::write(scratch.path("store/answers/note 2"), "exit 1").unwrap();
    let script = vec![vec![shell("call_1", LOSE)]];

    let (_, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(asked(&lines), [[loses(&["rm", "-rf", "state.txt"])]]);
}

/// Runs a command that loses files, which the user's rule asks about and the setting allows.
async fn lose_under_an_ask_rule(scratch: &Scratch) -> Vec<Line> {
    let policy = Policy {
        rules: vec![SourcedRule {
            rule: PolicyRule::Ask(vec!["rm".to_owned()]),
            from: "/home/dev/.halter/policy.toml".into(),
        }],
        ..Policy::default()
    };
    let script = vec![vec![shell("call_1", LOSE)]];
    let store = scratch.store(&policy.checkpoints).await;
    let running = scratch.start_asking(&clock(), script, policy, store, WhenAsked::Allow);
    running.end().await.1
}

#[tokio::test]
async fn a_question_about_something_else_is_followed_by_a_fresh_snapshot() {
    let scratch = Scratch::new();

    let lines = lose_under_an_ask_rule(&scratch).await;

    let rule = Finding::AskRule {
        words: vec!["rm".to_owned()],
        from: "/home/dev/.halter/policy.toml".to_owned(),
    };
    assert_eq!(asked(&lines), [[rule]]);
    assert_eq!(said(&lines)[0], started("call_1", Some(3)));
}

#[tokio::test]
async fn an_answer_that_was_not_about_unsaved_files_does_not_cover_them() {
    let scratch = Scratch::new();
    // The files were known before the question, and are not after it.
    scratch.not_known(3, &["state.txt"]);

    let lines = lose_under_an_ask_rule(&scratch).await;

    assert_eq!(asked(&lines).len(), 1);
    assert_eq!(
        said(&lines),
        [finished("call_1", ToolStatus::RefusedByBoundary, None)]
    );
    assert!(scratch.path("workspace/state.txt").exists());
}

#[tokio::test]
async fn without_checkpoints_a_loss_is_asked_about_unless_the_user_switched_them_off() {
    for (reason, asks) in [
        (CheckpointsOff::GitMissing, true),
        (CheckpointsOff::Flag, false),
        (CheckpointsOff::Policy, false),
    ] {
        let scratch = Scratch::new();
        let script = vec![vec![shell("call_1", LOSE), shell("call_2", "true")]];

        let off = CheckpointSetup::Off(reason.clone());
        let policy = Policy::default();
        let running = scratch.start_asking(&clock(), script, policy, off, WhenAsked::Refuse);
        let (_, lines) = running.end().await;

        assert_eq!(asked(&lines).len(), usize::from(asks), "{reason:?}");
        let status = if asks {
            ToolStatus::RefusedByBoundary
        } else {
            DONE
        };
        let ends: Vec<Said> = said(&lines)
            .into_iter()
            .filter(|said| matches!(said, Said::Finished(..)))
            .collect();
        assert_eq!(
            ends,
            [
                finished("call_1", status, None),
                finished("call_2", DONE, None)
            ],
            "{reason:?}"
        );
    }
}

#[tokio::test]
async fn an_answer_about_something_else_does_not_cover_a_loss() {
    let scratch = Scratch::new();
    scratch.fail(3, &git_failed());

    let lines = lose_under_an_ask_rule(&scratch).await;

    assert_eq!(
        said(&lines),
        [
            no_checkpoint(Some("call_1"), git_failed()),
            finished("call_1", ToolStatus::RefusedByBoundary, None),
        ],
        "the snapshot before the question worked, and the one after it failed"
    );
    assert!(scratch.path("workspace/state.txt").exists());
}

#[tokio::test]
async fn an_answer_a_resume_brings_does_not_cover_a_loss_the_question_did_not_show() {
    for (fails, status) in [(true, ToolStatus::RefusedByBoundary), (false, DONE)] {
        let scratch = Scratch::new();
        lose_under_an_ask_rule(&scratch).await;
        fs::write(scratch.path("workspace/state.txt"), "start\n").unwrap();
        cut_after(&scratch, "approval_requested", |_| ());
        if fails {
            scratch.fail(2, &git_failed());
            scratch.fail(3, &git_failed());
        }
        let decision = ResumeDecision {
            call_id: "call_1".to_owned(),
            decision: Decision::Allowed,
        };

        let lines = carry_on_with(&scratch, Some(decision), Vec::new()).await;

        let ends: Vec<ToolStatus> = said(&lines)
            .into_iter()
            .filter_map(|said| match said {
                Said::Finished(_, status, _) => Some(status),
                Said::Started(..) | Said::NoCheckpoint(..) => None,
            })
            .collect();
        assert_eq!(ends, [status]);
        assert_eq!(scratch.path("workspace/state.txt").exists(), fails);
    }
}

#[tokio::test]
async fn an_answer_a_resume_brings_covers_only_the_losses_the_question_showed() {
    for (shown, status) in [(1, ToolStatus::RefusedByBoundary), (2, DONE)] {
        let scratch = Scratch::new();
        scratch.fail(2, &git_failed());
        let script = vec![vec![shell("call_1", LOSE_TWICE)]];
        scratch.start(&clock(), script).await.end().await;
        cut_after(&scratch, "approval_requested", |line| {
            if let Some(findings) = line.pointer_mut("/question/findings") {
                findings.as_array_mut().unwrap().truncate(shown);
            }
        });
        scratch.fail(2, &git_failed());
        scratch.fail(3, &git_failed());
        let decision = ResumeDecision {
            call_id: "call_1".to_owned(),
            decision: Decision::Allowed,
        };

        let lines = carry_on_with(&scratch, Some(decision), Vec::new()).await;

        let end = said(&lines).pop();
        assert_eq!(end, Some(finished("call_1", status, None)));
    }
}

#[tokio::test]
async fn a_session_from_an_older_record_format_is_asked_before_files_are_lost() {
    let scratch = Scratch::new();
    cut_off_before_the_edit(&scratch, to_an_older_format).await;

    let lines = carry_on(&scratch, LOSE).await;

    assert_eq!(asked(&lines), [[loses(&["rm", "-rf", "state.txt"])]]);
    assert!(scratch.path("workspace/state.txt").exists());
}
