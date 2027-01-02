//! Runs whole sessions whose model calls a tool beyond the shell and the edit tool, with a
//! stand-in that answers its calls.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

mod hooks_after;
mod hooks_before;
mod message_files;
mod more_tools;
mod note_proposals;
#[path = "../fixtures/on_a_thread.rs"]
mod on_a_thread;
mod shown_pages;
mod switched_hooks;
mod tool_questions;
mod viewed_files;
mod web_calls;

use std::fs;
use std::future::Future;
use std::panic::Location;
use std::path::{Path, PathBuf};
use std::process::Command as Program;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::added_tool::{
    AddedTool, AnsweredFile, CallEnding, EndingTool, OwnTool, RunTool, RunningCall, StopCall,
    ToolAnswer, ToolRunner,
};
use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::checkpoints::CheckpointsOff;
use halter_core::clock::ManualClock;
use halter_core::context::request_sha256;
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{CalledServer, EndReason, Entry, Line, SessionChange, ToolStatus};
use halter_core::extensions::{
    Extensions, HookTime, OfferedServer, OfferedSkill, OfferedTool, SearchService, SentNote,
    SetHook, SkillPlace,
};
use halter_core::gate_environment::GateEnvironment;
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::model::{
    Block, Message, ModelFailure, ModelReply, Provider, ProviderContent, StopReason, ToolResult,
    Usage,
};
use halter_core::network_use::{HostRefusal, NetworkUse, RefusedHost};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::profile::Profile;
use halter_core::resume::{ResumeSetup, StoppedSession, resume};
use halter_core::sandbox::file_rules::{SessionPaths, WorkspaceAccess};
use halter_core::sandbox::session_sandbox::{SandboxProgram, SessionSandbox};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, SessionHandle, SessionSetup, open, start};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::sha256::sha256_hex;
use halter_core::tool::ToolSpec;
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::on_a_thread::on_a_thread;

const SESSION: &str = "example-session";
const ISSUE: &str = "github__get_issue";
const TOKEN: &str = "made-up-token-0123456789";

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
"#;

/// A temporary folder with a workspace, a sessions folder and Halter's home, removed when the test
/// ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-added-call-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        for folder in ["workspace", "store/answers", "halter/temp", "halter/cache"] {
            fs::create_dir_all(path.join(folder)).unwrap();
        }
        fs::write(path.join("workspace/state.txt"), "start\n").unwrap();
        Scratch(path.canonicalize().unwrap())
    }

    fn path(&self, below: &str) -> PathBuf {
        self.0.join(below)
    }

    fn record(&self) -> PathBuf {
        self.path(&format!("halter/sessions/{SESSION}/record.jsonl"))
    }

    /// The text of a file the session saved, which its line names as `output_file`.
    fn saved(&self, output_file: &str) -> String {
        let session = self.path(&format!("halter/sessions/{SESSION}"));
        fs::read_to_string(session.join(output_file)).unwrap()
    }

    /// A sandbox that starts no command in these tests, for a session that was granted a
    /// credential.
    fn sandbox(&self) -> SessionSandbox {
        self.sandbox_with(WorkspaceAccess::Writable)
    }

    /// The same for a session whose server writes, which Git repositories are looked at around where
    /// commands may write too. That needs a sandbox that starts.
    fn sandbox_that_looks_at_nothing(&self) -> SessionSandbox {
        self.sandbox_with(WorkspaceAccess::ReadOnly)
    }

    fn sandbox_with(&self, access: WorkspaceAccess) -> SessionSandbox {
        let paths = SessionPaths {
            pages: None,
            workspace: self.path("workspace"),
            temp: self.path("halter/temp"),
            cache: self.path("halter/cache"),
            home: self.path("home"),
            outputs: self.path(&format!("halter/sessions/{SESSION}/outputs")),
            skills: None,
            sessions: self.path("halter/sessions"),
            profile: self.path("halter/profile.toml"),
            halter_home: self.path("halter"),
        };
        SessionSandbox::new(
            SandboxProgram::Seatbelt {
                entry: "/usr/bin/true".into(),
            },
            &paths,
            &Policy::default(),
            &[],
            [],
            access,
        )
        .unwrap()
        .hiding(
            &["CI_TOKEN".to_owned()],
            [("CI_TOKEN".into(), TOKEN.into())],
        )
    }

    /// Checkpoints in a store that only counts them.
    async fn checkpoints(&self) -> CheckpointSetup {
        let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store_stand_in.sh");
        let jobs = StoreJobs::new(
            StorePlace::Outside(entry),
            StorePaths {
                git: "/usr/bin/git".into(),
                store: self.path("store"),
                workspace: self.path("workspace"),
            },
        );
        let settings = Policy::default().checkpoints;
        let program = "program-1".to_owned();
        let name = "workspace-1".to_owned();
        let clock = clock();
        let store = CheckpointStore::open(jobs, name, program, &settings, &clock);
        let store = store.await.unwrap();
        CheckpointSetup::On(Box::new(store))
    }

    fn setup(&self, added_tools: Vec<AddedTool>) -> SessionSetup<ManualClock> {
        SessionSetup {
            refuses_unreadable: false,
            profile: Profile::from_toml(PROFILE).unwrap(),
            workspace: self.path("workspace"),
            limits: limits(),
            sessions_dir: self.path("halter/sessions"),
            halter: build(),
            session_id: SESSION.to_owned(),
            clock: clock(),
            profile_defaults: None,
            sandbox: SandboxSetting::Os,
            when_asked: WhenAsked::Refuse,
            policy: Policy::default(),
            environment_names: Vec::new(),
            gate_environment: GateEnvironment::default(),
            os_sandbox: Some(self.sandbox()),
            credential_files: CredentialFiles::default(),
            checkpoints: CheckpointSetup::Off(CheckpointsOff::Flag),
            extensions: None,
            added_tools,
            hooks: Vec::new(),
            person: PersonAt::Terminal,
            job_tool: false,
            check: None,
        }
    }

    fn resume_setup(&self, added_tools: Vec<AddedTool>) -> ResumeSetup<ManualClock> {
        ResumeSetup {
            refuses_unreadable: false,
            limits: limits(),
            halter: build(),
            clock: clock(),
            policy: Policy::default(),
            when_asked: WhenAsked::Refuse,
            environment_names: Vec::new(),
            gate_environment: GateEnvironment::default(),
            os_sandbox: Some(self.sandbox()),
            checkpoints: CheckpointSetup::Off(CheckpointsOff::Flag),
            skills: None,
            person: PersonAt::Terminal,
            decision: None,
            check: None,
            added_tools,
            hooks: Vec::new(),
        }
    }

    fn stopped(&self) -> StoppedSession {
        StoppedSession::open(&self.path("halter/sessions"), SESSION).unwrap()
    }

    /// Leaves of the record only what comes before the end of its first line of this type, as when
    /// Halter was killed there.
    fn cut_after(&self, line_type: &str) {
        let text = fs::read_to_string(self.record()).unwrap();
        let wanted = format!(r#""type":"{line_type}""#);
        let at = text
            .lines()
            .position(|line| line.contains(&wanted))
            .unwrap();
        let left: String = text.split_inclusive('\n').take(at + 1).collect();
        fs::write(self.record(), left).unwrap();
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
        max_seconds: 7200,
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

/// A stand-in for what carries out a tool's calls.
#[derive(Debug, Default)]
struct StandIn {
    answers: Mutex<Vec<ToolAnswer>>,
    /// Each call's name, input and time limit.
    calls: Mutex<Vec<(String, Value, Duration)>>,
    /// Whether a call answers only once it is asked to stop.
    waits_for_the_stop: bool,
    /// The clock, and how far each call moves it.
    takes: Option<(ManualClock, Duration)>,
    /// Told when a call has begun.
    begun: Notify,
    /// How many calls it had got at each time it was told to rest.
    rested_after: Mutex<Vec<usize>>,
    /// How many calls it had got at each time it was ended.
    ended_after: Mutex<Vec<usize>>,
}

impl StandIn {
    fn answering(answers: impl IntoIterator<Item = ToolAnswer>) -> Arc<StandIn> {
        let mut answers: Vec<ToolAnswer> = answers.into_iter().collect();
        answers.reverse();
        Arc::new(StandIn {
            answers: Mutex::new(answers),
            ..StandIn::default()
        })
    }

    fn stopped_with(answer: ToolAnswer) -> Arc<StandIn> {
        Arc::new(StandIn {
            answers: Mutex::new(vec![answer]),
            waits_for_the_stop: true,
            ..StandIn::default()
        })
    }

    fn calls(&self) -> Vec<(String, Value, Duration)> {
        self.calls.lock().unwrap().clone()
    }
}

impl RunTool for StandIn {
    fn run<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let call = (name.to_owned(), input.clone(), limit);
            self.calls.lock().unwrap().push(call);
            self.begun.notify_one();
            if let Some((clock, takes)) = &self.takes {
                clock.advance(*takes);
            }
            if self.waits_for_the_stop {
                stop.await;
            }
            self.answers
                .lock()
                .unwrap()
                .pop()
                .expect("the stand-in has an answer left")
        })
    }

    fn rest(&self) -> EndingTool<'_> {
        Box::pin(async {
            tokio::task::yield_now().await;
            let calls = self.calls().len();
            self.rested_after.lock().unwrap().push(calls);
        })
    }

    fn end(&self) -> EndingTool<'_> {
        Box::pin(async {
            // Only a session that waits for this future gets here.
            tokio::task::yield_now().await;
            let calls = self.calls().len();
            self.ended_after.lock().unwrap().push(calls);
        })
    }
}

fn answer(ending: CallEnding) -> ToolAnswer {
    ToolAnswer {
        ending,
        files: Vec::new(),
        outside_text: true,
        addresses: Vec::new(),
        network: None,
    }
}

fn text(text: &str) -> ToolAnswer {
    answer(CallEnding::Answered {
        text: text.to_owned(),
        is_error: false,
    })
}

fn no_answer() -> ToolAnswer {
    answer(CallEnding::NoAnswer {
        why: "github closed its output before it answered.".to_owned(),
    })
}

/// GitHub's made-up tool, which `runner` carries out.
fn issue_tool(runner: &Arc<StandIn>) -> AddedTool {
    AddedTool {
        spec: ToolSpec {
            name: ISSUE.to_owned(),
            description: "Get an issue.".to_owned(),
            input_schema: json!({"type": "object"}),
        },
        server: Some(CalledServer {
            name: "github".to_owned(),
            tool: "get_issue".to_owned(),
            host: None,
        }),
        own: None,
        word: ToolWord::Read,
        writes_workspace: false,
        limit: Duration::from_secs(60),
        runner: ToolRunner::Tool(Arc::clone(runner) as Arc<dyn RunTool>),
    }
}

fn call(id: &str, name: &str, input: Value) -> Block {
    Block::ToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        input,
    }
}

fn issue(id: &str) -> Block {
    call(id, ISSUE, json!({"number": 413}))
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
        usage: Some(Usage::default()),
        model: "example-model-1".to_owned(),
        backend: None,
    })
}

/// Waits for `work` for at most 3 seconds of real time, which no result depends on. When it takes
/// longer, the panic names the line that waited.
#[track_caller]
fn within_3_seconds<T>(work: impl Future<Output = T>) -> impl Future<Output = T> {
    let waited_at = Location::caller();
    async move {
        tokio::time::timeout(Duration::from_secs(3), work)
            .await
            .unwrap_or_else(|_| panic!("the session did not get past {waited_at} within 3 seconds"))
    }
}

/// Reads the session to its end, and returns why its prompt ended and its lines. Each event has
/// 3 seconds of its own, so a long session doesn't run out of them on a busy machine.
async fn end(mut handle: SessionHandle) -> (EndReason, Vec<Line>) {
    let mut lines = Vec::new();
    while let Some(event) = within_3_seconds(handle.events.recv()).await {
        if let Event::Recorded(line) = event {
            lines.push(line);
        }
    }
    (within_3_seconds(handle.finish()).await.unwrap(), lines)
}

/// Runs a session to its end and returns its lines, with the model it ran.
async fn run(
    setup: SessionSetup<ManualClock>,
    script: Vec<Vec<Block>>,
) -> (Vec<Line>, ScriptedModel) {
    let model = model(script);
    let handle = start(setup, "read issue 413".to_owned(), model.clone(), None).unwrap();
    let (ended, lines) = end(handle).await;
    assert_eq!(ended, EndReason::Completed);
    (lines, model)
}

/// The status and the text of each call's result.
fn results(lines: &[Line]) -> Vec<(ToolStatus, String)> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished { status, output, .. } => Some((*status, output.clone())),
            _ => None,
        })
        .collect()
}

fn started(lines: &[Line]) -> usize {
    lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::ToolCallStarted { .. }))
        .count()
}

/// The results in the last request the model got.
fn results_read(model: &ScriptedModel) -> Vec<ToolResult> {
    let requests = model.requests();
    let last = requests.last().unwrap().messages.last().unwrap();
    let Message::ToolResults { results } = last else {
        panic!("the last message is {last:?}");
    };
    results.clone()
}

/// The text a result ends with when nobody knows whether the call was carried out.
const MAY_HAVE_BEEN_DONE: &str = "The call was sent, so what it asks for may have been done. \
    Check before you make the same call again.";

#[tokio::test]
async fn an_added_tool_is_offered_and_its_answer_is_recorded_and_saved_whole() {
    let scratch = Scratch::new();
    let network = NetworkUse {
        reached: vec!["api.github.com".to_owned()],
        ..NetworkUse::default()
    };
    let found = ToolAnswer {
        addresses: vec!["https://example.org/413".to_owned()],
        network: Some(network.clone()),
        ..text("Uploader retries forever on 413")
    };
    let runner = StandIn::answering([found]);
    let tool = issue_tool(&runner);
    let extensions = Extensions {
        servers: vec![OfferedServer {
            name: "github".to_owned(),
            pin_sha256: "9c41".to_owned(),
            tools: vec![OfferedTool {
                name: ISSUE.to_owned(),
                tool: "get_issue".to_owned(),
                word: ToolWord::Read,
            }],
        }],
        ..Extensions::default()
    };
    let setup = SessionSetup {
        extensions: Some(extensions.clone()),
        ..scratch.setup(vec![tool.clone()])
    };

    let (lines, model) = run(setup, vec![vec![issue("call_1")]]).await;

    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is {:?}", lines[0].entry);
    };
    let names: Vec<&str> = manifest
        .tools
        .iter()
        .map(|spec| spec.name.as_str())
        .collect();
    assert_eq!(names, ["shell", "edit", ISSUE]);
    assert_eq!(manifest.extensions, Some(extensions));
    assert_eq!(model.requests()[0].tools, manifest.tools);
    let more = "This session has more tools than those.";
    assert!(manifest.prompt.text.contains(more));
    assert_eq!(
        runner.calls(),
        [(
            ISSUE.to_owned(),
            json!({"number": 413}),
            Duration::from_secs(60)
        )]
    );
    let at = lines
        .iter()
        .position(|line| matches!(line.entry, Entry::ToolCallStarted { .. }))
        .unwrap();
    assert_eq!(
        lines[at].entry,
        Entry::ToolCallStarted {
            call_id: "call_1".to_owned(),
            name: ISSUE.to_owned(),
            input: Box::new(json!({"number": 413})),
            before_sha256: None,
            after_sha256: None,
            workspace_before: None,
            server: tool.server,
            cannot_write_workspace: true,
            settled_by: None,
        }
    );
    let file = format!("outputs/{}.txt", lines[at].seq);
    assert_eq!(
        lines[at + 1].entry,
        Entry::ToolCallFinished {
            page: None,
            call_id: "call_1".to_owned(),
            status: ToolStatus::Completed,
            output: "Uploader retries forever on 413".to_owned(),
            exit_code: None,
            duration_ms: Some(0),
            bytes_left_out: 0,
            output_file: Some(file.clone()),
            network: Some(Box::new(network)),
            workspace_after: None,
            closed_late: false,
            outside_text: true,
            addresses: vec!["https://example.org/413".to_owned()],
            pictures: Vec::new(),
        }
    );
    assert_eq!(scratch.saved(&file), "Uploader retries forever on 413");
}

#[tokio::test]
async fn a_long_answer_is_cut_in_the_middle_and_a_credential_in_it_is_hidden() {
    let scratch = Scratch::new();
    let long = format!("{TOKEN}{}{TOKEN}{}", "a".repeat(10_000), "b".repeat(10_000));
    let runner = StandIn::answering([ToolAnswer {
        addresses: vec![format!("https://example.org/?key={TOKEN}")],
        network: Some(NetworkUse {
            reached: vec![format!("{TOKEN}.example.org")],
            refused: vec![RefusedHost {
                host: format!("a.{TOKEN}.example.net"),
                reason: HostRefusal::NotAllowed,
            }],
            left_out: 0,
            with_keys: Vec::new(),
        }),
        ..text(&long)
    }]);

    let (lines, _) = run(
        scratch.setup(vec![issue_tool(&runner)]),
        vec![vec![issue("call_1")]],
    )
    .await;

    let Some(Entry::ToolCallFinished {
        output,
        bytes_left_out,
        output_file: Some(file),
        addresses,
        network: Some(network),
        ..
    }) = lines
        .iter()
        .map(|line| &line.entry)
        .find(|entry| matches!(entry, Entry::ToolCallFinished { .. }))
    else {
        panic!("the answer was saved");
    };
    let whole = long.replace(TOKEN, "[CI_TOKEN]");
    let left_out = whole.len() - 16 * 1024;
    let (head, tail) = (&whole[..8192], &whole[whole.len() - 8192..]);
    let name = file.strip_prefix("outputs/").unwrap();
    assert_eq!(*bytes_left_out, left_out as u64);
    assert_eq!(
        *output,
        format!(
            "{head}\n[{left_out} bytes left out. The full output is in $HALTER_OUTPUTS/{name}]\n\
             {tail}"
        )
    );
    assert_eq!(scratch.saved(file), whole);
    assert_eq!(*addresses, ["https://example.org/?key=[CI_TOKEN]"]);
    assert_eq!(network.reached, ["[CI_TOKEN].example.org"]);
    assert_eq!(network.refused[0].host, "a.[CI_TOKEN].example.net");
}

#[tokio::test]
async fn a_long_answer_shows_twice_as_much_where_the_conversation_can_grow() {
    let scratch = Scratch::new();
    let long = format!("{}{}", "a".repeat(20_000), "b".repeat(20_000));
    let runner = StandIn::answering([text(&long)]);
    let mut setup = scratch.setup(vec![issue_tool(&runner)]);
    setup.profile.model.window_tokens = Some(200_000);

    let (lines, _) = run(setup, vec![vec![issue("call_1")]]).await;

    let shown = &results(&lines)[0].1;
    let start = format!(
        "{}\n[{} bytes left out.",
        "a".repeat(16_384),
        40_000 - 32_768
    );
    assert!(shown.starts_with(&start), "{shown}");
    assert!(
        shown.ends_with(&format!("]\n{}", "b".repeat(16_384))),
        "{shown}"
    );
}

#[tokio::test]
async fn the_files_of_an_answer_are_saved_and_the_model_reads_where() {
    let scratch = Scratch::new();
    let file = |mime_type: &str, bytes: &[u8]| AnsweredFile {
        mime_type: mime_type.to_owned(),
        bytes: bytes.to_vec(),
    };
    let note = format!("key {TOKEN}");
    let runner = StandIn::answering([ToolAnswer {
        files: vec![
            file("image/png", b"\x89PNG\0\xff"),
            file("../../x", note.as_bytes()),
            // The kind is cut in the middle of the credential.
            file(&format!("{}{TOKEN}", "k".repeat(50)), b""),
        ],
        ..text("Two files.")
    }]);

    let (lines, model) = run(
        scratch.setup(vec![issue_tool(&runner)]),
        vec![vec![issue("call_1")]],
    )
    .await;

    let seq = lines
        .iter()
        .find(|line| matches!(line.entry, Entry::ToolCallStarted { .. }))
        .unwrap()
        .seq;
    assert_eq!(
        results_read(&model)[0].output,
        format!(
            "Two files.\n\
             [A file of 6 bytes, image/png, is in $HALTER_OUTPUTS/{seq}-1.png]\n\
             [A file of 28 bytes, ../../x, is in $HALTER_OUTPUTS/{seq}-2.bin]\n\
             [A file of 0 bytes, {}[CI_TOKEN], is in $HALTER_OUTPUTS/{seq}-3.bin]",
            "k".repeat(50)
        )
    );
    let outputs = scratch.path(&format!("halter/sessions/{SESSION}/outputs"));
    let png = fs::read(outputs.join(format!("{seq}-1.png"))).unwrap();
    assert_eq!(png, b"\x89PNG\0\xff");
    let note = fs::read_to_string(outputs.join(format!("{seq}-2.bin"))).unwrap();
    assert_eq!(note, "key [CI_TOKEN]");
}

#[tokio::test]
async fn a_call_whose_arguments_hold_a_credential_is_refused_and_never_made() {
    let inputs = [
        json!({"body": format!("see {TOKEN}")}),
        json!({"items": [1, {"deep": [TOKEN]}]}),
        json!({TOKEN: true}),
    ];
    for input in inputs {
        let scratch = Scratch::new();
        let runner = StandIn::answering([]);
        let (lines, _) = run(
            scratch.setup(vec![issue_tool(&runner)]),
            vec![vec![call("call_1", ISSUE, input)]],
        )
        .await;

        let results = results(&lines);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, ToolStatus::RefusedByBoundary);
        assert!(results[0].1.contains("the value of a credential"));
        assert_eq!(runner.calls(), []);
        assert_eq!(started(&lines), 0);
    }
}

#[tokio::test]
async fn every_tool_is_ended_once_the_session_makes_no_more_calls() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("one"), text("two")]);
    run(
        scratch.setup(vec![issue_tool(&runner)]),
        vec![vec![issue("call_1")], vec![issue("call_2")]],
    )
    .await;
    assert_eq!(*runner.ended_after.lock().unwrap(), [2]);

    // A session that is carried on has tools of its own to end.
    let again = StandIn::answering([]);
    let setup = scratch.resume_setup(vec![issue_tool(&again)]);
    let prompt = Some("again".to_owned());
    let handle = resume(scratch.stopped(), setup, prompt, model(vec![]), None).unwrap();
    end(handle).await;
    assert_eq!(*again.ended_after.lock().unwrap(), [0]);
}

#[tokio::test]
async fn how_a_call_ended_gives_its_status() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([
        answer(CallEnding::Answered {
            text: "no such issue".to_owned(),
            is_error: true,
        }),
        answer(CallEnding::NotSent {
            why: "github did not start.".to_owned(),
        }),
        no_answer(),
        answer(CallEnding::Answered {
            text: "\n".to_owned(),
            is_error: true,
        }),
    ]);
    let calls = ["call_1", "call_2", "call_3", "call_4"].map(issue).into();

    let (lines, model) = run(scratch.setup(vec![issue_tool(&runner)]), vec![calls]).await;

    assert_eq!(
        results(&lines),
        [
            (ToolStatus::Failed, "no such issue".to_owned()),
            (ToolStatus::Failed, "github did not start.".to_owned()),
            (
                ToolStatus::Unknown,
                format!("github closed its output before it answered. {MAY_HAVE_BEEN_DONE}")
            ),
            (
                ToolStatus::Failed,
                "The tool answered with no text.".to_owned()
            ),
        ]
    );
    assert!(results_read(&model).iter().all(|result| result.is_error));
}

/// Runs a session whose first call `stand_in` answers once it is asked to stop, cancels it while
/// the call runs, and returns its results.
async fn results_of_a_cancel(answer: ToolAnswer) -> Vec<(ToolStatus, String)> {
    let scratch = Scratch::new();
    let runner = StandIn::stopped_with(answer);
    let setup = scratch.setup(vec![issue_tool(&runner)]);
    let script = model(vec![vec![issue("call_1"), issue("call_2")]]);
    let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
    within_3_seconds(runner.begun.notified()).await;
    let message = Command::Message("hurry".to_owned());
    handle.commands.send(message).await.unwrap();
    handle.commands.send(Command::Cancel).await.unwrap();

    let (ended, lines) = end(handle).await;

    assert_eq!(ended, EndReason::Cancelled);
    assert_eq!(runner.calls().len(), 1);
    // The message is written while the call runs, not after it.
    let place = |wanted: fn(&Entry) -> bool| lines.iter().position(|line| wanted(&line.entry));
    let message = place(|entry| matches!(entry, Entry::UserMessage { .. })).unwrap();
    let result = place(|entry| matches!(entry, Entry::ToolCallFinished { .. })).unwrap();
    assert!(message < result);
    results(&lines)
}

#[tokio::test]
async fn a_cancel_asks_the_call_to_stop_and_runs_no_call_after_it() {
    let not_run = (
        ToolStatus::NotRun,
        "not run: the prompt ended before this call's turn came".to_owned(),
    );

    let sent = results_of_a_cancel(no_answer()).await;
    assert_eq!(sent[0].0, ToolStatus::Unknown);
    assert!(sent[0].1.ends_with(MAY_HAVE_BEEN_DONE), "{}", sent[0].1);
    assert_eq!(sent[1], not_run);

    let why = "stopped before the call was sent.".to_owned();
    let not_sent = answer(CallEnding::NotSent { why: why.clone() });
    let not_sent = results_of_a_cancel(not_sent).await;
    assert_eq!(not_sent, [(ToolStatus::Cancelled, why), not_run.clone()]);

    let answered = results_of_a_cancel(text("open")).await;
    let open = (ToolStatus::Completed, "open".to_owned());
    assert_eq!(answered, [open, not_run]);
}

#[tokio::test]
async fn a_tool_that_is_off_is_refused_and_never_called() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([]);
    let tool = AddedTool {
        word: ToolWord::Off,
        ..issue_tool(&runner)
    };

    let (lines, _) = run(scratch.setup(vec![tool]), vec![vec![issue("call_1")]]).await;

    let (status, text) = &results(&lines)[0];
    assert_eq!(*status, ToolStatus::RefusedByBoundary);
    let reason = format!("the user switched the tool {ISSUE} off");
    assert!(text.contains(&reason), "{text}");
    assert_eq!(started(&lines), 0);
    assert_eq!(runner.calls(), []);
}

/// Switches the made-up server on or off in the open session.
fn switch_github(on: bool) -> Command {
    Command::Change(SessionChange {
        servers: [("github".to_owned(), on)].into(),
        ..SessionChange::default()
    })
}

#[tokio::test]
async fn a_server_that_is_switched_off_gets_no_call_until_it_is_on_again_a_resume_included() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("closed")]);
    let tools = || vec![issue_tool(&runner)];
    let first = model(vec![vec![issue("call_1")]]);
    let prompt = "read issue 413".to_owned();
    let handle = start(scratch.setup(tools()), prompt, first.clone(), None).unwrap();
    handle.commands.send(switch_github(false)).await.unwrap();
    let (_, lines) = end(handle).await;

    let (status, refused) = &results(&lines)[0];
    assert_eq!(*status, ToolStatus::RefusedByBoundary);
    let reason = "the user switched the MCP server github off";
    assert!(refused.contains(reason), "{refused}");
    assert_eq!(started(&lines), 0);
    // The tools stay as they are, so the provider's cache still holds them.
    for request in first.requests() {
        assert!(request.tools.iter().any(|tool| tool.name == ISSUE));
    }

    let resumed = |id: &str| {
        let setup = scratch.resume_setup(tools());
        let again = model(vec![vec![issue(id)]]);
        resume(
            scratch.stopped(),
            setup,
            Some("again".to_owned()),
            again,
            None,
        )
        .unwrap()
    };
    let (_, lines) = end(resumed("call_2")).await;
    assert_eq!(&results(&lines)[0].1, refused);
    assert_eq!(runner.calls(), []);

    let handle = resumed("call_3");
    handle.commands.send(switch_github(true)).await.unwrap();
    let (_, lines) = end(handle).await;
    let answered = (ToolStatus::Completed, "closed".to_owned());
    assert_eq!(results(&lines), [answered]);
}

/// The lines of a session where the user makes `change` while the snapshot before the call to a
/// tool that may write is taken. `when_asked` answers a question.
async fn changed_during_the_snapshot(
    change: Command,
    when_asked: WhenAsked,
    runner: &Arc<StandIn>,
) -> Vec<Line> {
    let scratch = Scratch::new();
    let (started, go_on) = (scratch.path("started"), scratch.path("go-on"));
    let made = Program::new("mkfifo").args([&started, &go_on]).status();
    assert!(made.unwrap().success());
    // The session's own first snapshot is number 1, and the call's is number 2.
    let held = format!(
        "echo > '{}'; cat '{}' > released\necho '{{\"answer\":{{\"Ok\":\"snapshot 2\"}}}}'\n",
        started.display(),
        go_on.display()
    );
    fs::write(scratch.path("store/answers/2"), held).unwrap();
    let writer = AddedTool {
        writes_workspace: true,
        ..issue_tool(runner)
    };
    let setup = SessionSetup {
        when_asked,
        checkpoints: scratch.checkpoints().await,
        os_sandbox: Some(scratch.sandbox_that_looks_at_nothing()),
        ..scratch.setup(vec![writer])
    };
    let script = model(vec![vec![issue("call_1")]]);
    let mut handle = start(setup, "write it".to_owned(), script, None).unwrap();

    let begun = on_a_thread(move || fs::read(started));
    within_3_seconds(begun).await.unwrap().unwrap();
    handle.commands.send(change).await.unwrap();
    within_3_seconds(async {
        while let Some(event) = handle.events.recv().await {
            if matches!(&event, Event::Recorded(line) if matches!(line.entry, Entry::SessionChanged(_)))
            {
                break;
            }
        }
    })
    .await;
    let released = on_a_thread(move || fs::write(go_on, "\n"));
    within_3_seconds(released).await.unwrap().unwrap();
    end(handle).await.1
}

#[tokio::test]
async fn a_server_switched_off_while_a_snapshot_is_taken_gets_no_call() {
    let runner = StandIn::answering([]);
    let off = switch_github(false);

    let lines = changed_during_the_snapshot(off, WhenAsked::Refuse, &runner).await;

    let results = results(&lines);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, ToolStatus::RefusedByBoundary);
    assert!(results[0].1.contains("switched the MCP server github off"));
    assert_eq!(started(&lines), 0);
    assert_eq!(runner.calls(), []);
}

#[tokio::test]
async fn a_servers_program_is_ended_while_it_is_switched_off_and_at_no_other_time() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("open")]);
    let script = model(vec![vec![issue("call_1")]]);
    let setup = scratch.setup(vec![issue_tool(&runner)]);
    let mut handle = open(setup, script, None).unwrap();
    let recorded = |wanted: fn(&Entry) -> bool| move |event: &Event| matches!(event, Event::Recorded(line) if wanted(&line.entry));
    let prompt = Command::Message("read issue 413".to_owned());
    handle.commands.send(prompt).await.unwrap();
    let ended = recorded(|entry| matches!(entry, Entry::PromptEnded { .. }));
    within_3_seconds(async { while !ended(&handle.events.recv().await.unwrap()) {} }).await;
    assert!(runner.rested_after.lock().unwrap().is_empty());

    handle.commands.send(switch_github(false)).await.unwrap();
    handle.commands.send(Command::Close).await.unwrap();
    within_3_seconds(async { while handle.events.recv().await.is_some() {} }).await;
    handle.finish().await.unwrap();
    assert_eq!(*runner.rested_after.lock().unwrap(), [1]);
    assert_eq!(*runner.ended_after.lock().unwrap(), [1]);
}

#[tokio::test]
async fn a_call_that_fits_no_tool_is_rejected_with_the_names_there_are() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([]);
    let calls = vec![
        call("call_1", "github__close_issue", json!({})),
        call("call_2", ISSUE, json!([413])),
    ];

    let (lines, _) = run(scratch.setup(vec![issue_tool(&runner)]), vec![calls]).await;

    assert_eq!(
        results(&lines),
        [
            (
                ToolStatus::Rejected,
                "there is no tool named \"github__close_issue\"; the tools are shell, edit and \
                 github__get_issue"
                    .to_owned()
            ),
            (
                ToolStatus::Rejected,
                "the input does not fit the github__get_issue tool: it is not a JSON object"
                    .to_owned()
            ),
        ]
    );
    assert_eq!(started(&lines), 0);
}

#[tokio::test]
async fn a_call_gets_no_more_time_than_the_prompt_has_left() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("open")]);
    let mut setup = scratch.setup(vec![issue_tool(&runner)]);
    setup.limits.max_seconds = 40;

    run(setup, vec![vec![issue("call_1")]]).await;

    assert_eq!(runner.calls()[0].2, Duration::from_secs(40));
}

#[tokio::test]
async fn only_a_tool_that_can_write_gets_a_snapshot_before_and_after() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("read"), text("written")]);
    let writer = AddedTool {
        spec: ToolSpec {
            name: "files__write".to_owned(),
            ..issue_tool(&runner).spec
        },
        writes_workspace: true,
        ..issue_tool(&runner)
    };
    let setup = SessionSetup {
        checkpoints: scratch.checkpoints().await,
        os_sandbox: Some(scratch.sandbox_that_looks_at_nothing()),
        ..scratch.setup(vec![issue_tool(&runner), writer])
    };
    let calls = vec![issue("call_1"), call("call_2", "files__write", json!({}))];

    let (lines, _) = run(setup, vec![calls]).await;

    let snapshots: Vec<Option<&str>> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallStarted {
                workspace_before: snapshot,
                ..
            }
            | Entry::ToolCallFinished {
                workspace_after: snapshot,
                ..
            } => Some(snapshot.as_deref()),
            _ => None,
        })
        .collect();
    let cannot_write: Vec<bool> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallStarted {
                cannot_write_workspace,
                ..
            } => Some(*cannot_write_workspace),
            _ => None,
        })
        .collect();
    assert_eq!(cannot_write, [true, false]);
    // The session's own first snapshot is number 1.
    assert_eq!(
        snapshots,
        [None, None, Some("snapshot 2"), Some("snapshot 3")]
    );
}

#[tokio::test]
async fn a_call_cut_off_by_a_kill_is_unknown_and_is_not_made_again() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("open")]);
    run(
        scratch.setup(vec![issue_tool(&runner)]),
        vec![vec![issue("call_1")]],
    )
    .await;
    scratch.cut_after("tool_call_started");
    let again = StandIn::answering([text("still open")]);
    let model = model(vec![vec![issue("call_2")]]);

    let setup = scratch.resume_setup(vec![issue_tool(&again)]);
    let handle = resume(scratch.stopped(), setup, None, model, None).unwrap();
    let (ended, lines) = end(handle).await;

    assert_eq!(ended, EndReason::Completed);
    assert_eq!(
        results(&lines),
        [
            (
                ToolStatus::Unknown,
                format!("Halter stopped while this call ran. {MAY_HAVE_BEEN_DONE}")
            ),
            (ToolStatus::Completed, "still open".to_owned()),
        ]
    );
    assert_eq!(again.calls().len(), 1);
}

#[tokio::test]
async fn a_tool_that_is_no_longer_set_up_is_refused_and_a_new_one_is_not_called() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("open")]);
    run(
        scratch.setup(vec![issue_tool(&runner)]),
        vec![vec![issue("call_1")]],
    )
    .await;
    let new = StandIn::answering([]);
    let new_tool = AddedTool {
        spec: ToolSpec {
            name: "web_search".to_owned(),
            ..issue_tool(&new).spec
        },
        ..issue_tool(&new)
    };
    let calls = vec![issue("call_2"), call("call_3", "web_search", json!({}))];

    let setup = scratch.resume_setup(vec![new_tool]);
    let prompt = Some("again".to_owned());
    let handle = resume(scratch.stopped(), setup, prompt, model(vec![calls]), None).unwrap();
    let (_, lines) = end(handle).await;

    let results = results(&lines);
    assert_eq!(results[0].0, ToolStatus::RefusedByBoundary);
    assert!(results[0].1.contains("is not set up now"), "{results:?}");
    assert_eq!(results[1].0, ToolStatus::Rejected);
    assert_eq!(new.calls(), []);
}

#[tokio::test]
async fn a_cut_off_call_that_could_write_gets_its_second_snapshot_on_the_resume() {
    let scratch = Scratch::new();
    let writer = |runner: &Arc<StandIn>| AddedTool {
        writes_workspace: true,
        ..issue_tool(runner)
    };
    let setup = SessionSetup {
        checkpoints: scratch.checkpoints().await,
        ..scratch.setup(vec![writer(&StandIn::answering([text("open")]))])
    };
    run(setup, vec![vec![issue("call_1")]]).await;
    scratch.cut_after("tool_call_started");
    let clock = clock();
    let setup = ResumeSetup {
        clock: clock.clone(),
        checkpoints: scratch.checkpoints().await,
        ..scratch.resume_setup(vec![writer(&StandIn::answering([]))])
    };

    let handle = resume(scratch.stopped(), setup, None, model(Vec::new()), None).unwrap();
    // What the call started may still run for this long.
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(3))).await;
    let (_, lines) = end(handle).await;

    let closed: Vec<(&Option<String>, bool)> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished {
                workspace_after,
                closed_late,
                ..
            } => Some((workspace_after, *closed_late)),
            _ => None,
        })
        .collect();
    assert!(matches!(closed[..], [(Some(_), true)]), "{closed:?}");
}

/// A session with nobody at the terminal, whose commands run with no sandbox of Halter's, as in a
/// container.
fn outside(scratch: &Scratch) -> SessionSetup<ManualClock> {
    SessionSetup {
        sandbox: SandboxSetting::Outside,
        os_sandbox: None,
        ..scratch.setup(Vec::new())
    }
}

// A benchmark's sessions run this way, and a provider's cache holds the start of the request. A
// changed hash means every such session sends something else than before.
#[tokio::test]
async fn with_nothing_set_up_the_first_request_and_the_tool_list_stay_the_same_bytes() {
    let (lines, model) = run(outside(&Scratch::new()), Vec::new()).await;

    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is {:?}", lines[0].entry);
    };
    let tools = serde_json::to_vec(&manifest.tools).unwrap();
    assert_eq!(
        sha256_hex(&tools),
        "a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c"
    );
    assert_eq!(
        request_sha256(&model.requests()[0]),
        "96456056d4e51d3b8ea97df662e8c77290b42f45ca5d5b344984e763dedfe053"
    );
    let line = serde_json::to_value(&lines[0]).unwrap();
    assert!(line.get("extensions").is_none(), "{line}");
}

#[tokio::test]
async fn with_a_container_as_the_boundary_nothing_that_is_set_up_is_offered() {
    let runner = StandIn::answering([]);
    let everything = Extensions {
        servers: vec![OfferedServer {
            name: "github".to_owned(),
            pin_sha256: "9c41".to_owned(),
            tools: Vec::new(),
        }],
        search: Some(SearchService::Parallel),
        hooks: vec![SetHook {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec!["/opt/hooks/check.sh".to_owned()],
            pin_sha256: "77aa".to_owned(),
        }],
        skills: vec![OfferedSkill {
            name: "release".to_owned(),
            description: "Cut a release.".to_owned(),
            from: SkillPlace::Home,
            pin_sha256: "5b0e".to_owned(),
        }],
        notes: vec![SentNote {
            date: "2027-01-09".to_owned(),
            text: "The tests need a database.".to_owned(),
        }],
    };
    // One folder for both, so their paths are the same.
    let scratch = Scratch::new();
    let (nothing, nothing_model) = run(outside(&scratch), Vec::new()).await;
    fs::remove_dir_all(scratch.path("halter/sessions")).unwrap();
    let setup = SessionSetup {
        extensions: Some(everything),
        added_tools: vec![issue_tool(&runner)],
        person: PersonAt::Terminal,
        ..outside(&scratch)
    };

    let (all, all_model) = run(setup, Vec::new()).await;

    assert_eq!(all[0], nothing[0]);
    assert_eq!(all_model.requests(), nothing_model.requests());
}
