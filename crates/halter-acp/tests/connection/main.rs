//! Runs real sessions for an editor made of JSON lines, with a scripted model.

#![expect(
    clippy::unwrap_used,
    reason = "a helper that panics is a failed test, as in a test function"
)]

mod pictures;
mod questions;
mod sessions;

use std::fs;
use std::future::{Future, pending};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_acp::{ConnectionError, EarlierSession, OpenedSession, Opening, Questions, serve};
use halter_core::checkpoints::CheckpointsOff;
use halter_core::clock::ManualClock;
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{EndReason, Entry, Line};
use halter_core::gate_environment::GateEnvironment;
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::model::{
    Block, DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest, Provider,
    ProviderContent, StopReason, Usage,
};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::profile::Profile;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, OpenSessionHandle, SessionSetup, open};
use halter_core::session_checkpoints::CheckpointSetup;
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, DuplexStream, Lines};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
"#;

/// How long a test waits before it fails. No result depends on it.
const PATIENCE: Duration = Duration::from_secs(3);

/// A folder of the test's own, removed when it ends, with a workspace in it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-acp-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(path.join("work")).unwrap();
        Scratch(path.canonicalize().unwrap())
    }

    fn work(&self) -> PathBuf {
        self.0.join("work")
    }

    /// The record of the session `id`.
    fn entries(&self, id: &str) -> Vec<Entry> {
        let record = self.0.join("sessions").join(id).join("record.jsonl");
        let text = fs::read_to_string(record).unwrap();
        text.lines()
            .map(|line| serde_json::from_str::<Line>(line).unwrap().entry)
            .collect()
    }

    /// Why the last prompt of the session `id` ended.
    fn last_end(&self, id: &str) -> Option<EndReason> {
        match self.entries(id).pop() {
            Some(Entry::PromptEnded { end, .. }) => Some(end),
            _ => None,
        }
    }

    /// A named pipe, by its absolute path.
    fn pipe(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn setup(scratch: &Scratch, id: &str, workspace: PathBuf) -> SessionSetup<ManualClock> {
    SessionSetup {
        refuses_unreadable: false,
        profile: Profile::from_toml(PROFILE).unwrap(),
        workspace,
        limits: Limits {
            max_turns: 3,
            max_seconds: 7200,
            max_cost_usd: None,
            wait_for_model_minutes: 0,
        },
        sessions_dir: scratch.0.join("sessions"),
        halter: BuildInfo {
            version: "0.0.1".to_owned(),
            commit: "2222222222222222222222222222222222222222".to_owned(),
            dirty: false,
        },
        session_id: id.to_owned(),
        clock: clock(),
        profile_defaults: None,
        sandbox: SandboxSetting::Outside,
        when_asked: WhenAsked::Refuse,
        policy: Policy::default(),
        environment_names: Vec::new(),
        gate_environment: GateEnvironment::default(),
        os_sandbox: None,
        credential_files: CredentialFiles::default(),
        checkpoints: CheckpointSetup::Off(CheckpointsOff::Flag),
        extensions: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
        person: PersonAt::Nowhere,
        job_tool: false,
        check: None,
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap())
}

fn reply(stop: StopReason, blocks: Vec<Block>) -> ModelReply {
    ModelReply {
        provider_content: ProviderContent {
            provider: Provider::OpenaiCompatible,
            message: json!({"role": "assistant", "blocks": blocks.len()}),
        },
        blocks,
        stop,
        usage: Some(Usage::default()),
        model: "example-model-1".to_owned(),
        backend: None,
    }
}

fn text(text: &str) -> Block {
    Block::Text {
        text: text.to_owned(),
    }
}

fn call(id: &str, name: &str, input: Value) -> Block {
    Block::ToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        input,
    }
}

fn done(words: &str) -> ModelReply {
    reply(StopReason::EndTurn, vec![text(words)])
}

fn calls(blocks: Vec<Block>) -> ModelReply {
    reply(StopReason::ToolUse, blocks)
}

fn shell(command: &str) -> ModelReply {
    calls(vec![call("call_1", "shell", json!({"command": command}))])
}

/// 400 calls of a tool there is not, each with a long input: far more to tell than the pipe to
/// the editor and the queue before it hold.
fn unknown_calls() -> ModelReply {
    let words = "word ".repeat(400);
    calls(
        (0..400)
            .map(|number| call(&format!("call_{number}"), "fly", json!({"to": words})))
            .collect(),
    )
}

/// A command that writes `words`, then to the pipe `ready`, and then sleeps far longer than any
/// test runs.
fn sleeping_command(words: &str, ready: &Path) -> String {
    format!("echo {words}; echo > '{}'; exec sleep 30", ready.display())
}

/// Waits until something has written to the named pipe. A plain thread opens it, since that
/// blocks until a writer comes.
async fn written(pipe: &Path) {
    let (sender, receiver) = oneshot::channel();
    let path = pipe.to_owned();
    std::thread::spawn(move || {
        fs::read(path).unwrap();
        // The test may have ended already, and then nobody is waiting.
        let _ = sender.send(());
    });
    within_patience(receiver).await.unwrap();
}

/// Fails the test instead of hanging it.
async fn within_patience<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, work).await.unwrap()
}

/// An editor connected to Halter.
struct Editor {
    to_halter: DuplexStream,
    from_halter: Lines<BufReader<DuplexStream>>,
    served: JoinHandle<Result<(), ConnectionError>>,
    asked: u32,
}

impl Editor {
    /// Connects an editor to Halter, which opens its sessions with `open`.
    fn new<O, F>(open: O, stop: impl Future<Output = ()> + Send + 'static) -> Editor
    where
        O: Fn(Opening) -> F + Send + Sync + 'static,
        F: Future<Output = Result<OpenedSession, String>> + Send + 'static,
    {
        Editor::with_clock(open, stop, clock())
    }

    /// As `new`, for a Halter whose own waits run on `clock`.
    fn with_clock<O, F>(
        open: O,
        stop: impl Future<Output = ()> + Send + 'static,
        clock: ManualClock,
    ) -> Editor
    where
        O: Fn(Opening) -> F + Send + Sync + 'static,
        F: Future<Output = Result<OpenedSession, String>> + Send + 'static,
    {
        let list = |folder: Option<PathBuf>| {
            let none: Result<Vec<EarlierSession>, String> = Ok(Vec::new());
            assert_eq!(folder, None, "nothing is listed here");
            std::future::ready(none)
        };
        Editor::connected(open, list, stop, clock)
    }

    /// As `with_clock`, for a Halter that lists the user's sessions with `list`.
    fn connected<O, F, L, G>(
        open: O,
        list: L,
        stop: impl Future<Output = ()> + Send + 'static,
        clock: ManualClock,
    ) -> Editor
    where
        O: Fn(Opening) -> F + Send + Sync + 'static,
        F: Future<Output = Result<OpenedSession, String>> + Send + 'static,
        L: Fn(Option<PathBuf>) -> G + Send + Sync + 'static,
        G: Future<Output = Result<Vec<EarlierSession>, String>> + Send + 'static,
    {
        let (to_halter, input) = tokio::io::duplex(64 * 1024);
        let (output, from_halter) = tokio::io::duplex(64 * 1024);
        let served = tokio::spawn(serve(input, output, "0.0.1", clock, open, list, stop));
        Editor {
            to_halter,
            from_halter: BufReader::new(from_halter).lines(),
            served,
            asked: 0,
        }
    }

    async fn write(&mut self, message: Value) {
        let line = format!("{message}\n");
        within_patience(self.to_halter.write_all(line.as_bytes()))
            .await
            .unwrap();
    }

    /// Sends a request and returns its id.
    async fn send(&mut self, method: &str, params: Value) -> u32 {
        self.asked += 1;
        let id = self.asked;
        self.write(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        id
    }

    async fn next(&mut self) -> Value {
        let line = within_patience(self.from_halter.next_line()).await.unwrap();
        serde_json::from_str(&line.unwrap()).unwrap()
    }

    /// The answer to the request `id`, and the updates that came before it.
    async fn answer(&mut self, id: u32) -> (Vec<Value>, Value) {
        let mut updates = Vec::new();
        loop {
            let message = self.next().await;
            if message["id"] == id {
                return (updates, message);
            }
            assert_eq!(message["method"], "session/update", "{message}");
            updates.push(message["params"]["update"].clone());
        }
    }

    async fn ask(&mut self, method: &str, params: Value) -> (Vec<Value>, Value) {
        let id = self.send(method, params).await;
        self.answer(id).await
    }

    async fn greet(&mut self) {
        let info = json!({"name": "Example Editor", "version": "1.2"});
        self.ask(
            "initialize",
            json!({"protocolVersion": 1, "clientInfo": info}),
        )
        .await;
    }

    /// Greets Halter and opens the session `s1` in the workspace of `scratch`.
    async fn open(&mut self, scratch: &Scratch) {
        self.greet().await;
        let params = json!({"cwd": scratch.work(), "mcpServers": []});
        let (_, answer) = self.ask("session/new", params).await;
        assert_eq!(answer["result"]["sessionId"], "s1", "{answer}");
    }

    /// Closes the connection and waits until Halter is done.
    async fn leave(self) {
        drop(self.to_halter);
        within_patience(self.served).await.unwrap().unwrap();
    }
}

/// An editor whose sessions, named `s1`, `s2` and so on, run on `model`.
fn editor(
    scratch: &Arc<Scratch>,
    model: impl ModelClient + Clone + Send + Sync + 'static,
) -> Editor {
    Editor::new(opener(scratch, model), pending())
}

fn opener(
    scratch: &Arc<Scratch>,
    model: impl ModelClient + Clone + Send + Sync + 'static,
) -> impl Fn(Opening) -> std::future::Ready<Result<OpenedSession, String>> + Send + Sync + 'static {
    let scratch = Arc::clone(scratch);
    let count = AtomicU32::new(0);
    move |opening| {
        let id = format!("s{}", count.fetch_add(1, Ordering::Relaxed) + 1);
        let setup = setup(&scratch, &id, opening.workspace);
        std::future::ready(
            open(setup, model.clone(), None)
                .map(|handle| new_session(&id, handle))
                .map_err(|error| error.to_string()),
        )
    }
}

/// The session `id` with no skills and nothing to say, which puts no question to anybody.
fn new_session(id: &str, handle: OpenSessionHandle) -> OpenedSession {
    OpenedSession {
        id: id.to_owned(),
        handle,
        earlier: Vec::new(),
        notices: Vec::new(),
        skills: Vec::new(),
        questions: Questions {
            when_asked: WhenAsked::Refuse,
            certain_person: false,
            words: |asked| panic!("nothing is asked here: {asked:?}"),
            answered: Box::new(|question, _| panic!("nothing was asked: {question:?}")),
        },
        tidy: Box::pin(std::future::ready(())),
        hears: Box::new(|_| ()),
        folder: PathBuf::new(),
        reads_picture: Arc::new(|name, _| panic!("no picture is read here: {name}")),
    }
}

fn prompt(session: &str, words: &str) -> Value {
    json!({"sessionId": session, "prompt": [{"type": "text", "text": words}]})
}

fn message(id: &str, words: &str) -> Value {
    json!({
        "sessionUpdate": "agent_message_chunk", "messageId": id,
        "content": {"type": "text", "text": words},
    })
}

/// What Halter itself says, for an editor that shows no notices apart.
fn said(words: &str) -> Value {
    json!({
        "sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": format!("\n\n**Halter:** {words}\n\n")},
    })
}

/// `updates` without the output of commands that were still running, which comes in pieces of any
/// size.
fn without_live_output(updates: Vec<Value>) -> Vec<Value> {
    let live = |update: &Value| {
        update["sessionUpdate"] == "tool_call_update" && update["status"].is_null()
    };
    updates.into_iter().filter(|update| !live(update)).collect()
}

#[tokio::test]
async fn halter_introduces_itself_and_what_it_takes() {
    let scratch = Arc::new(Scratch::new());
    let mut editor = editor(&scratch, ScriptedModel::new(Vec::new()));
    let params = json!({"protocolVersion": 1, "clientCapabilities": {}});
    let (_, answer) = editor.ask("initialize", params).await;
    let result = &answer["result"];
    assert_eq!(result["protocolVersion"], 1);
    assert_eq!(
        result["agentInfo"],
        json!({"name": "halter", "title": "Halter", "version": "0.0.1"})
    );
    let takes = &result["agentCapabilities"];
    assert_eq!(takes["promptCapabilities"]["embeddedContext"], true);
    assert_eq!(takes["promptCapabilities"]["image"], true);
    assert_eq!(takes["loadSession"], true);
    assert_eq!(
        takes["sessionCapabilities"],
        json!({"list": {}, "resume": {}, "close": {}})
    );
    editor.leave().await;
}

#[tokio::test]
async fn a_prompt_shows_the_reply_and_each_call_and_ends_with_its_reason() {
    let scratch = Arc::new(Scratch::new());
    let edit = json!({"path": "tax.py", "old_text": "", "new_text": "tax = 2\n"});
    let model = ScriptedModel::new(vec![
        Ok(calls(vec![
            text("I look first."),
            call("call_1", "shell", json!({"command": "echo listed"})),
            call("call_2", "edit", edit.clone()),
            call("call_3", "fly", json!({"to": "moon"})),
        ])),
        Ok(done("Done.")),
    ]);
    let mut editor = editor(&scratch, model.clone());
    editor.open(&scratch).await;

    let blocks = json!([
        {"type": "text", "text": "Read "},
        {"type": "resource_link", "name": "a.py", "uri": "file:///a.py"},
    ]);
    let params = json!({"sessionId": "s1", "prompt": blocks});
    let (updates, answer) = editor.ask("session/prompt", params).await;

    let path = scratch.work().join("tax.py");
    let output =
        |text: String| json!([{"type": "content", "content": {"type": "text", "text": text}}]);
    let mut updates = without_live_output(updates);
    let unknown = updates.remove(8);
    assert_eq!(
        (&unknown["toolCallId"], &unknown["status"]),
        (&json!("1.1.call_3"), &json!("failed"))
    );
    assert_eq!(
        updates,
        [
            message("1.1.1", "I look first."),
            json!({
                "sessionUpdate": "tool_call", "toolCallId": "1.1.call_1", "title": "echo listed",
                "name": "shell", "kind": "execute", "rawInput": {"command": "echo listed"},
            }),
            json!({
                "sessionUpdate": "tool_call", "toolCallId": "1.1.call_2", "title": "Edit tax.py",
                "name": "edit", "kind": "edit", "rawInput": edit,
                "content": [{"type": "diff", "path": path, "newText": "tax = 2\n"}],
                "locations": [{"path": path}],
            }),
            json!({
                "sessionUpdate": "tool_call", "toolCallId": "1.1.call_3", "title": "fly",
                "name": "fly", "rawInput": {"to": "moon"},
            }),
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "1.1.call_1", "status": "in_progress"}),
            json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "1.1.call_1", "status": "completed",
                "content": output("```\nexit code 0\nlisted\n```".to_owned()),
            }),
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "1.1.call_2", "status": "in_progress"}),
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "1.1.call_2", "status": "completed"}),
            message("1.2.1", "Done."),
        ]
    );
    assert_eq!(answer["result"], json!({"stopReason": "end_turn"}));
    let first = format!("{:?}", model.requests()[0].messages);
    assert!(first.contains("Read [1]"), "{first}");
    assert!(
        first.contains(r#"[1] \"a.py\" at \"file:///a.py\""#),
        "{first}"
    );
    editor.leave().await;
    assert_eq!(scratch.last_end("s1"), Some(EndReason::Completed));
}

#[tokio::test]
async fn output_shows_while_a_command_runs_and_a_cancel_ends_the_prompt() {
    let scratch = Arc::new(Scratch::new());
    let ready = scratch.pipe("ready");
    let model = ScriptedModel::new(vec![
        Ok(shell(&sleeping_command("waiting", &ready))),
        Ok(done("Again.")),
    ]);
    let mut editor = editor(&scratch, model);
    editor.open(&scratch).await;

    let asked = editor.send("session/prompt", prompt("s1", "Wait.")).await;
    written(&ready).await;
    loop {
        let update = editor.next().await["params"]["update"].clone();
        if update["content"][0]["content"]["text"] == "```\nwaiting\n```" {
            assert_eq!(update["toolCallId"], "1.1.call_1");
            break;
        }
    }
    let cancel =
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"}});
    editor.write(cancel).await;
    let (updates, answer) = editor.answer(asked).await;
    assert_eq!(answer["result"]["stopReason"], "cancelled");
    let last = without_live_output(updates).pop().unwrap();
    assert_eq!(last["status"], "failed");
    assert_eq!(scratch.last_end("s1"), Some(EndReason::Cancelled));

    let (updates, answer) = editor.ask("session/prompt", prompt("s1", "Again.")).await;
    assert_eq!(updates, [message("2.1.1", "Again.")]);
    assert_eq!(answer["result"]["stopReason"], "end_turn");
    editor.leave().await;
}

#[tokio::test]
async fn an_editor_that_leaves_or_a_stop_cancels_every_prompt_and_closes_every_session() {
    for editor_leaves in [true, false] {
        let scratch = Arc::new(Scratch::new());
        let (first, second) = (scratch.pipe("first"), scratch.pipe("second"));
        let model = ScriptedModel::new(vec![
            Ok(shell(&sleeping_command("one", &first))),
            Ok(shell(&sleeping_command("two", &second))),
        ]);
        let (stop, stopped) = oneshot::channel::<()>();
        let mut editor = Editor::new(opener(&scratch, model), async {
            stopped.await.unwrap();
        });
        editor.open(&scratch).await;
        let first_asked = editor.send("session/prompt", prompt("s1", "Wait.")).await;
        written(&first).await;
        let params = json!({"cwd": scratch.work(), "mcpServers": []});
        let new = editor.send("session/new", params).await;
        editor.answer(new).await;
        let second_asked = editor.send("session/prompt", prompt("s2", "Wait.")).await;
        written(&second).await;

        if editor_leaves {
            editor.to_halter.shutdown().await.unwrap();
        } else {
            stop.send(()).unwrap();
        }
        let mut answered = Vec::new();
        while answered.len() < 2 {
            let message = editor.next().await;
            if message.get("id").is_some() {
                assert_eq!(message["result"]["stopReason"], "cancelled", "{message}");
                answered.push(message["id"].clone());
            }
        }
        answered.sort_by_key(Value::as_u64);
        assert_eq!(answered, [first_asked, second_asked]);
        within_patience(editor.served).await.unwrap().unwrap();

        for session in ["s1", "s2"] {
            assert_eq!(scratch.last_end(session), Some(EndReason::Cancelled));
        }
    }
}

#[tokio::test]
async fn a_session_that_opens_as_the_editor_leaves_is_closed_too() {
    let scratch = Arc::new(Scratch::new());
    let ready = scratch.pipe("ready");
    let go_on = scratch.pipe("go-on");
    // The first session keeps the connection open until the second one has opened.
    let command = format!(
        "trap 'echo > {0}; read line < {1}; exit' TERM; echo > {0}; while :; do sleep 0.01; done",
        ready.display(),
        go_on.display()
    );
    let model = ScriptedModel::new(vec![Ok(shell(&command))]);
    let open = opener(&scratch, model);
    let may_open = Arc::new(tokio::sync::Semaphore::new(1));
    let gate = Arc::clone(&may_open);
    let time = clock();
    let mut editor = Editor::with_clock(
        move |workspace| {
            let opened = open(workspace);
            let gate = Arc::clone(&gate);
            async move {
                gate.acquire().await.unwrap().forget();
                opened.await
            }
        },
        pending(),
        time.clone(),
    );
    editor.open(&scratch).await;
    let first = editor.send("session/prompt", prompt("s1", "Wait.")).await;
    written(&ready).await;
    let params = json!({"cwd": scratch.work(), "mcpServers": []});
    let second = editor.send("session/new", params).await;

    editor.to_halter.shutdown().await.unwrap();
    written(&ready).await;
    may_open.add_permits(1);
    let (_, answer) = editor.answer(second).await;
    assert_eq!(answer["result"]["sessionId"], "s2", "{answer}");
    // The editor has read all there is, so however long the command takes, it gets the answer.
    for _ in 0..3 {
        within_patience(time.advance_through_sleep(Duration::from_secs(5))).await;
    }
    fs::write(&go_on, "\n").unwrap();
    let (_, answer) = editor.answer(first).await;
    assert_eq!(answer["result"]["stopReason"], "cancelled", "{answer}");

    within_patience(editor.served).await.unwrap().unwrap();
    assert_eq!(scratch.last_end("s1"), Some(EndReason::Cancelled));
}

#[tokio::test]
async fn an_editor_that_reads_nothing_more_is_given_5_seconds() {
    let scratch = Arc::new(Scratch::new());
    // More than the pipe to the editor holds, so the last answers wait to be read.
    let words = "word ".repeat(40_000);
    let model = ScriptedModel::new(vec![Ok(done(&words))]);
    let time = clock();
    let mut editor = Editor::with_clock(opener(&scratch, model), pending(), time.clone());
    editor.open(&scratch).await;
    editor.send("session/prompt", prompt("s1", "Go on.")).await;
    // The update has begun to arrive, and the rest of it stays unread.
    let begun = editor.from_halter.get_mut().fill_buf();
    assert_ne!(within_patience(begun).await.unwrap(), b"");

    editor.to_halter.shutdown().await.unwrap();
    within_patience(time.advance_through_sleep(Duration::from_secs(5))).await;

    within_patience(editor.served).await.unwrap().unwrap();
    assert_eq!(scratch.last_end("s1"), Some(EndReason::Completed));
}

#[tokio::test]
async fn a_session_that_nobody_reads_is_closed_however_often_it_was_cancelled() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(unknown_calls()), Ok(done("Done."))]);
    let time = clock();
    let mut editor = Editor::with_clock(opener(&scratch, model), pending(), time.clone());
    editor.open(&scratch).await;
    editor.send("session/prompt", prompt("s1", "Go on.")).await;
    let begun = editor.from_halter.get_mut().fill_buf();
    assert_ne!(within_patience(begun).await.unwrap(), b"");
    let cancel =
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"}});
    // More than the session's queue of commands holds.
    for _ in 0..20 {
        editor.write(cancel.clone()).await;
    }

    editor.to_halter.shutdown().await.unwrap();
    within_patience(time.advance_through_sleep(Duration::from_secs(5))).await;

    within_patience(editor.served).await.unwrap().unwrap();
    assert_eq!(scratch.last_end("s1"), Some(EndReason::Cancelled));
}

/// A model with a bug.
#[derive(Clone)]
struct Broken;

impl ModelClient for Broken {
    async fn call(&self, _: &ModelRequest, _: &DeltaSink) -> Result<ModelReply, ModelFailure> {
        panic!("a made-up bug");
    }
}

#[tokio::test]
async fn a_prompt_in_a_session_that_panicked_is_answered_and_the_panic_carries_on() {
    let scratch = Arc::new(Scratch::new());
    let mut editor = editor(&scratch, Broken);
    editor.open(&scratch).await;

    let (_, answer) = editor.ask("session/prompt", prompt("s1", "Hello.")).await;
    assert_eq!(
        answer["error"]["message"],
        "a bug in Halter ended the session"
    );

    drop(editor.to_halter);
    let ended = within_patience(editor.served).await;
    assert!(ended.is_err_and(|error| error.is_panic()));
}

#[tokio::test]
async fn a_request_that_can_not_be_met_says_why() {
    let scratch = Arc::new(Scratch::new());
    let ready = scratch.pipe("ready");
    let model = ScriptedModel::new(vec![Ok(shell(&sleeping_command("waiting", &ready)))]);
    let mut editor = editor(&scratch, model);
    editor.open(&scratch).await;

    let sound = json!([{"type": "audio", "mimeType": "audio/wav", "data": "aGk="}]);
    let missing = scratch.0.join("missing");
    for (method, params, code, why) in [
        (
            "session/new",
            json!({"cwd": "work", "mcpServers": []}),
            -32602,
            "cwd must be an absolute path",
        ),
        (
            "session/new",
            json!({"cwd": missing, "mcpServers": []}),
            -32603,
            "cannot be used",
        ),
        (
            "session/prompt",
            prompt("s9", "Hello."),
            -32602,
            "this connection has no such session",
        ),
        (
            "session/prompt",
            json!({"sessionId": "s1", "prompt": sound}),
            -32602,
            "Halter takes text",
        ),
        (
            "session/prompt",
            prompt("s1", " "),
            -32602,
            "the prompt is empty",
        ),
    ] {
        let (updates, answer) = editor.ask(method, params).await;
        assert_eq!(updates, Vec::<Value>::new());
        assert_eq!(answer["error"]["code"], code, "{answer}");
        let said = answer["error"]["message"].as_str().unwrap();
        assert!(said.contains(why), "{said}");
    }

    editor.send("session/prompt", prompt("s1", "Wait.")).await;
    written(&ready).await;
    let (_, answer) = editor
        .ask("session/prompt", prompt("s1", "And this."))
        .await;
    assert_eq!(
        answer["error"]["message"],
        "a prompt already runs in this session; cancel it first"
    );
    editor.leave().await;
}

#[tokio::test]
async fn a_prompt_for_a_session_that_has_ended_is_answered() {
    let scratch = Arc::new(Scratch::new());
    let commands = Arc::new(Mutex::new(None));
    let kept = Arc::clone(&commands);
    let open = opener(&scratch, ScriptedModel::new(Vec::new()));
    let mut editor = Editor::new(
        move |workspace| {
            let opened = open(workspace);
            let kept = Arc::clone(&kept);
            async move {
                let session = opened.await?;
                *kept.lock().unwrap() = Some(session.handle.commands.clone());
                Ok(session)
            }
        },
        pending(),
    );
    editor.open(&scratch).await;
    let commands = commands.lock().unwrap().take().unwrap();
    commands.send(Command::Close).await.unwrap();
    within_patience(commands.closed()).await;

    let (_, answer) = editor.ask("session/prompt", prompt("s1", "Hello.")).await;
    assert_eq!(answer["error"]["message"], "the session has ended");
    editor.leave().await;
}

#[tokio::test]
async fn servers_the_editor_offers_are_named_and_not_used() {
    let servers = json!([
        {"name": "files", "command": "/bin/false", "args": [], "env": []},
        {"type": "http", "name": "web", "url": "http://127.0.0.1:9/mcp", "headers": []},
        {"type": "sse", "name": "news", "url": "http://localhost:9/sse", "headers": []},
    ]);
    for shows_notices in [false, true] {
        let scratch = Arc::new(Scratch::new());
        let open = opener(&scratch, ScriptedModel::new(vec![Ok(done("Hello."))]));
        let warned = move |workspace| {
            let opened = open(workspace);
            async move {
                let mut session = opened.await?;
                session.notices.push("Checkpoints are off.".to_owned());
                Ok(session)
            }
        };
        let mut editor = Editor::new(warned, pending());
        let session = if shows_notices {
            json!({"notices": {}})
        } else {
            json!({})
        };
        let params = json!({"protocolVersion": 1, "clientCapabilities": {"session": session}});
        editor.ask("initialize", params).await;
        let params = json!({"cwd": scratch.work(), "mcpServers": servers});
        let (before, _) = editor.ask("session/new", params).await;
        assert_eq!(before, Vec::<Value>::new());

        let (updates, _) = editor.ask("session/prompt", prompt("s1", "Hello.")).await;
        let not_used = |name: &str, table: &str| {
            format!(
                "Your editor offers the MCP server {name}. Halter does not use it, since you \
                 have not approved it. To have it in this project, add this to your policy file \
                 and run `halter mcp review {name}`:\n\n```\n[mcp.{name}]\n{table}\n\n\
                 [[project]]\npath = \"{}\"\nmcp = [\"{name}\"]\n```",
                scratch.work().display()
            )
        };
        let told = [
            "Checkpoints are off.".to_owned(),
            not_used("files", "command = [\"/bin/false\"]"),
            not_used("web", "url = \"http://127.0.0.1:9/mcp\""),
            "Your editor offers the MCP server news. Halter does not use it: it can only reach a \
             server that it starts itself or that answers over HTTP."
                .to_owned(),
        ];
        let expected: Vec<Value> = told
            .iter()
            .map(|words| {
                if shows_notices {
                    json!({"sessionUpdate": "notice", "severity": "info", "title": words})
                } else {
                    said(words)
                }
            })
            .chain([message("1.1.1", "Hello.")])
            .collect();
        assert_eq!(updates, expected);
        editor.leave().await;
        // Line 0 names no server.
        let Entry::SessionStarted(manifest) = scratch.entries("s1").remove(0) else {
            panic!("line 0 starts the session");
        };
        assert_eq!(manifest.extensions, None);
    }
}

/// A model that sends some text and then loses the connection, once, before `then` answers.
#[derive(Clone)]
struct CutOff {
    failed: Arc<AtomicU32>,
    then: ScriptedModel,
}

impl ModelClient for CutOff {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        if self.failed.fetch_add(1, Ordering::Relaxed) == 0 {
            deltas.push("I am al");
            return Err(ModelFailure::ConnectionLost);
        }
        self.then.call(request, deltas).await
    }
}

#[tokio::test]
async fn a_reply_that_was_cut_off_is_followed_by_why_and_a_new_message() {
    let scratch = Arc::new(Scratch::new());
    let model = CutOff {
        failed: Arc::default(),
        then: ScriptedModel::new(vec![
            Ok(done("I am all ears.")),
            Err(ModelFailure::AuthFailed),
        ]),
    };
    let clock = clock();
    let (its_clock, its_scratch) = (clock.clone(), Arc::clone(&scratch));
    let mut editor = Editor::new(
        move |opening: Opening| {
            let mut setup = setup(&its_scratch, "s1", opening.workspace);
            setup.clock = its_clock.clone();
            let handle = open(setup, model.clone(), None).unwrap();
            std::future::ready(Ok(new_session("s1", handle)))
        },
        pending(),
    );
    editor.open(&scratch).await;

    let asked = editor.send("session/prompt", prompt("s1", "Hello.")).await;
    assert_eq!(
        editor.next().await["params"]["update"],
        message("1.1.1", "I am al")
    );
    let why = editor.next().await["params"]["update"]["content"]["text"].clone();
    let why = why.as_str().unwrap().to_owned();
    assert!(
        why.starts_with(
            "\n\n**Halter:** The model call failed: the connection dropped. Trying again in "
        ) && why.ends_with("The reply above was cut off, and the next one takes its place.\n\n"),
        "{why}"
    );
    clock.advance(Duration::from_secs(60));
    let (updates, answer) = editor.answer(asked).await;
    assert_eq!(updates, [message("1.1.2", "I am all ears.")]);
    assert_eq!(answer["result"]["stopReason"], "end_turn");

    let (updates, answer) = editor.ask("session/prompt", prompt("s1", "Hello?")).await;
    assert_eq!(updates, Vec::<Value>::new());
    assert_eq!(
        answer["error"]["message"],
        "the model call failed: the provider refused the API key"
    );
    editor.leave().await;
}

#[tokio::test]
async fn a_prompt_that_stopped_early_says_why() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![
        Ok(shell("true")),
        Ok(shell("true")),
        Ok(shell("true")),
        Ok(reply(StopReason::Refused, vec![text("No.")])),
        Ok(reply(StopReason::OutputLimit, vec![text("Once upon")])),
        Ok(reply(StopReason::OutputLimit, vec![text("Once upon")])),
        Ok(reply(StopReason::OutputLimit, vec![text("Once upon")])),
        Ok(done("")),
        Ok(done("<function=shell></function>")),
        Ok(done("")),
    ]);
    let mut editor = editor(&scratch, model);
    editor.open(&scratch).await;
    for (reason, why) in [
        ("max_turn_requests", "Stopped at the cap on model calls."),
        ("end_turn", "The model declined to answer."),
        ("max_tokens", "The reply was cut off at its length limit."),
        (
            "end_turn",
            "Stopped: the model gave an empty reply or wrote a tool call as text, so the work may \
             not be done.",
        ),
    ] {
        let (mut updates, answer) = editor.ask("session/prompt", prompt("s1", "Go on.")).await;
        assert_eq!(updates.pop(), Some(said(why)));
        assert_eq!(answer["result"]["stopReason"], reason);
    }
    editor.leave().await;
}

#[tokio::test]
async fn an_editor_that_reads_late_misses_nothing() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(unknown_calls()), Ok(done("Done."))]);
    let mut editor = editor(&scratch, model);
    editor.open(&scratch).await;

    let asked = editor.send("session/prompt", prompt("s1", "Go on.")).await;
    // Halter answers this one only after it took the prompt, and the answer waits unread.
    let refused = editor.send("session/prompt", prompt("s9", "Go on.")).await;
    let mut updates = 0;
    let (mut answered, mut other) = (None, false);
    while answered.is_none() {
        let message = editor.next().await;
        if message["id"] == refused {
            other = true;
        } else if message["id"] == asked {
            answered = Some(message["result"]["stopReason"].clone());
        } else {
            updates += 1;
        }
    }
    assert!(other);
    // Each call is told of when it is asked for and when it has failed.
    assert_eq!((updates, answered), (2 * 400 + 1, Some(json!("end_turn"))));
    editor.leave().await;
}
