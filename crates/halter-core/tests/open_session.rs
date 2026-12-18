//! Runs sessions that stay open: several prompts, messages added mid-run, cancels and the close.

use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::context::build_request;
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use halter_core::guards::Guards;
use halter_core::limits::Limits;
use halter_core::manifest::{BuildInfo, Mode};
use halter_core::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelReply, ModelRequest, Provider,
    ProviderContent, StopReason, Usage,
};
use halter_core::policy::Policy;
use halter_core::profile::Profile;
use halter_core::resume::{ResumeSetup, StoppedSession, resume};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle, SessionSetup, open, start};
use halter_core::when_asked::WhenAsked;
use serde_json::json;
use tokio::sync::Semaphore;

const SESSION: &str = "example-open-session";

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
"#;

const MESSAGE: &str = "also check leap years";

/// How long a test waits for the session to get somewhere before it fails. No result depends
/// on it.
const PATIENCE: Duration = Duration::from_secs(3);

/// A folder under the system's temporary folder, removed when the test ends, with a workspace
/// and a sessions folder in it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-open-session-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(path.join("workspace")).expect("the temporary folder is writable");
        Scratch(path.canonicalize().expect("the folder was just made"))
    }

    fn sessions(&self) -> PathBuf {
        self.0.join("sessions")
    }

    fn record_path(&self) -> PathBuf {
        self.sessions().join(SESSION).join("record.jsonl")
    }

    fn lines(&self) -> Vec<Line> {
        fs::read_to_string(self.record_path())
            .expect("the session has a record")
            .lines()
            .map(|text| serde_json::from_str(text).expect("every line on disk is whole"))
            .collect()
    }

    /// A named pipe in the scratch folder, by its absolute path.
    fn pipe(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo is installed");
        assert!(made.success());
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn limits() -> Limits {
    Limits {
        max_turns: 20,
        max_seconds: 7200,
        max_cost_usd: None,
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

fn build() -> BuildInfo {
    BuildInfo {
        version: "0.0.1".to_owned(),
        commit: "2222222222222222222222222222222222222222".to_owned(),
        dirty: false,
    }
}

fn setup(scratch: &Scratch) -> SessionSetup<ManualClock> {
    SessionSetup {
        profile: Profile::from_toml(PROFILE).expect("the test profile is valid"),
        workspace: scratch.0.join("workspace"),
        limits: limits(),
        sessions_dir: scratch.sessions(),
        halter: build(),
        session_id: SESSION.to_owned(),
        clock: clock(),
        profile_defaults: None,
        sandbox: SandboxSetting::Outside,
        when_asked: WhenAsked::Ask,
        policy: Policy::default(),
        environment_names: vec!["HOME".to_owned(), "PATH".to_owned()],
        gate_environment: halter_core::gate_environment::GateEnvironment::default(),
        os_sandbox: None,
        credential_files: CredentialFiles::default(),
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
            message: json!({"role": "assistant", "blocks": blocks.len()}),
        },
        blocks,
        stop,
        usage: Some(Usage::default()),
        model: "example-model-1".to_owned(),
        backend: None,
    })
}

fn done(text: &str) -> Result<ModelReply, ModelFailure> {
    reply(
        StopReason::EndTurn,
        vec![Block::Text {
            text: text.to_owned(),
        }],
    )
}

fn shell(id: &str, command: &str) -> Result<ModelReply, ModelFailure> {
    reply(
        StopReason::ToolUse,
        vec![Block::ToolCall {
            id: id.to_owned(),
            name: "shell".to_owned(),
            input: json!({"command": command}),
        }],
    )
}

/// A command that writes to `ready`, then waits until something writes to `go`. When `go` is
/// not a named pipe, as in a scratch copy, it does not wait.
fn held_command(ready: &std::path::Path, go: &std::path::Path) -> String {
    format!(
        "if [ -p '{go}' ]; then echo > '{ready}'; cat '{go}'; fi; echo listed",
        go = go.display(),
        ready = ready.display()
    )
}

/// A command that writes to `ready`, then sleeps far longer than any test runs. The sleep
/// takes over bash's own process, so nothing forks while a stop comes.
fn sleeping_command(ready: &std::path::Path) -> String {
    format!("echo > '{}'; exec sleep 30", ready.display())
}

/// Fails the test instead of hanging it.
async fn within_patience<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, work)
        .await
        .expect("the session gets there within 3 seconds")
}

/// Resolves once something has written to the named pipe and closed it. A plain thread opens
/// it, since opening a named pipe blocks until a writer comes.
fn written(pipe: &std::path::Path) -> impl Future<Output = ()> + use<> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let path = pipe.to_owned();
    std::thread::spawn(move || {
        fs::read(path).expect("the named pipe can be read");
        // The test may have ended already, and then nobody is waiting.
        let _ = sender.send(());
    });
    async move {
        within_patience(receiver)
            .await
            .expect("the reading thread sends once the pipe is closed");
    }
}

/// Lets a command waiting on the named pipe `go` carry on.
fn release(go: &std::path::Path) {
    let path = go.to_owned();
    std::thread::spawn(move || fs::write(path, "go\n").expect("the named pipe can be written"));
}

/// A session that stays open, with every line it has sent so far.
struct Opened {
    handle: OpenSessionHandle,
    lines: Vec<Line>,
}

impl Opened {
    fn new(scratch: &Scratch, model: impl ModelClient + Send + Sync + 'static) -> Opened {
        Opened {
            handle: open(setup(scratch), model, None).expect("the session opens"),
            lines: Vec::new(),
        }
    }

    async fn send(&self, command: Command) {
        self.handle
            .commands
            .send(command)
            .await
            .expect("the session takes commands");
    }

    /// Reads events until a recorded line matches, and returns its entry.
    async fn until(&mut self, wanted: impl Fn(&Entry) -> bool) -> Entry {
        within_patience(async {
            loop {
                match self.handle.events.recv().await.expect("the line comes") {
                    Event::Recorded(line) => {
                        self.lines.push(line.clone());
                        if wanted(&line.entry) {
                            return line.entry;
                        }
                    }
                    Event::MessageDelta { .. } | Event::ToolOutput { .. } => {}
                }
            }
        })
        .await
    }

    /// Waits for the running prompt to end, and returns why.
    async fn prompt_end(&mut self) -> EndReason {
        let Entry::PromptEnded { end, .. } = self
            .until(|entry| matches!(entry, Entry::PromptEnded { .. }))
            .await
        else {
            unreachable!("the line was matched as prompt_ended");
        };
        end
    }

    /// Closes the session, reads its last events and waits for it to end.
    async fn close(mut self) -> Vec<Line> {
        self.send(Command::Close).await;
        within_patience(async {
            while let Some(event) = self.handle.events.recv().await {
                if let Event::Recorded(line) = event {
                    self.lines.push(line);
                }
            }
            self.handle
                .finish()
                .await
                .expect("the session ends without an error");
        })
        .await;
        self.lines
    }
}

fn is_user_message(entry: &Entry) -> bool {
    matches!(entry, Entry::UserMessage { .. })
}

fn user(text: &str) -> Message {
    Message::User {
        text: text.to_owned(),
    }
}

/// The kinds of the lines, by their names in the record.
fn kinds(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            serde_json::to_value(line).expect("a line converts to JSON")["type"]
                .as_str()
                .expect("every line has a type")
                .to_owned()
        })
        .collect()
}

#[tokio::test]
async fn two_prompts_write_the_lines_a_run_writes_with_no_resume_between() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![done("first answer"), done("second answer")]);
    let mut session = Opened::new(&scratch, model.clone());

    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session
        .send(Command::Message("second prompt".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;

    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    assert_eq!(manifest.mode, Mode::Interactive);
    let prompt_kinds = [
        "prompt_started",
        "turn_started",
        "assistant_message",
        "prompt_ended",
    ];
    let mut expected = vec!["session_started"];
    expected.extend(prompt_kinds);
    expected.extend(prompt_kinds);
    assert_eq!(kinds(&lines), expected);
    let numbers: Vec<u32> = lines
        .iter()
        .filter_map(|line| match line.entry {
            Entry::PromptStarted { prompt, .. } | Entry::PromptEnded { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    assert_eq!(numbers, [1, 1, 2, 2]);
    let second = &model.requests()[1].messages;
    assert_eq!(second.first(), Some(&user("first prompt")));
    assert_eq!(second.last(), Some(&user("second prompt")));
}

#[tokio::test]
async fn a_message_mid_run_is_recorded_at_once_and_read_after_the_running_call() {
    let scratch = Scratch::new();
    let (ready, go) = (scratch.pipe("ready"), scratch.pipe("go"));
    let model = ScriptedModel::new(vec![
        shell("call_1", &held_command(&ready, &go)),
        done("ok"),
    ]);
    let mut session = Opened::new(&scratch, model.clone());

    session
        .send(Command::Message("list the files".to_owned()))
        .await;
    written(&ready).await;
    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.until(is_user_message).await;
    release(&go);
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let lines = session.close().await;

    let kinds = kinds(&lines);
    let at = |kind: &str| kinds.iter().position(|k| k == kind).unwrap();
    assert!(at("tool_call_started") < at("user_message"));
    assert!(at("user_message") < at("tool_call_finished"));
    let second = &model.requests()[1].messages;
    assert!(matches!(
        second[second.len() - 2],
        Message::ToolResults { .. }
    ));
    assert_eq!(second.last(), Some(&user(MESSAGE)));
}

/// A model that waits for a permit before each call, so a test can act while a call runs.
#[derive(Clone)]
struct HeldModel {
    script: ScriptedModel,
    permits: Arc<Semaphore>,
}

impl ModelClient for HeldModel {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        self.permits
            .acquire()
            .await
            .expect("the semaphore is never closed")
            .forget();
        self.script.call(request, deltas).await
    }
}

#[tokio::test]
async fn a_message_during_the_last_model_call_keeps_the_prompt_from_ending_unread() {
    let scratch = Scratch::new();
    let model = HeldModel {
        script: ScriptedModel::new(vec![done("first"), done("leap years too")]),
        permits: Arc::new(Semaphore::new(0)),
    };
    let mut session = Opened::new(&scratch, model.clone());

    session
        .send(Command::Message("check the dates".to_owned()))
        .await;
    session
        .until(|entry| matches!(entry, Entry::TurnStarted { .. }))
        .await;
    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.until(is_user_message).await;
    model.permits.add_permits(2);
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;

    let requests = model.script.requests();
    assert_eq!(requests.len(), 2);
    let second = &requests[1].messages;
    assert!(matches!(
        second[second.len() - 2],
        Message::Assistant { .. }
    ));
    assert_eq!(second.last(), Some(&user(MESSAGE)));
}

#[tokio::test]
async fn a_one_prompt_session_also_reads_a_message_before_it_ends() {
    let scratch = Scratch::new();
    let model = HeldModel {
        script: ScriptedModel::new(vec![done("first"), done("leap years too")]),
        permits: Arc::new(Semaphore::new(0)),
    };
    let mut handle = start(
        setup(&scratch),
        "check the dates".to_owned(),
        model.clone(),
        None,
    )
    .unwrap();

    within_patience(async {
        while let Some(event) = handle.events.recv().await {
            if let Event::Recorded(line) = event
                && matches!(line.entry, Entry::TurnStarted { .. })
            {
                break;
            }
        }
    })
    .await;
    handle
        .commands
        .send(Command::Message(MESSAGE.to_owned()))
        .await
        .unwrap();
    within_patience(async {
        while let Some(event) = handle.events.recv().await {
            if let Event::Recorded(line) = event
                && is_user_message(&line.entry)
            {
                break;
            }
        }
    })
    .await;
    model.permits.add_permits(2);
    let end = within_patience(async {
        while handle.events.recv().await.is_some() {}
        handle.finish().await
    })
    .await
    .unwrap();

    assert_eq!(end, EndReason::Completed);
    assert_eq!(model.script.requests().len(), 2);
}

#[tokio::test]
async fn a_cancel_leaves_the_message_for_the_next_prompt() {
    let scratch = Scratch::new();
    let ready = scratch.pipe("ready");
    let model = ScriptedModel::new(vec![shell("call_1", &sleeping_command(&ready)), done("ok")]);
    let mut session = Opened::new(&scratch, model.clone());

    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    written(&ready).await;
    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.until(is_user_message).await;
    session.send(Command::Cancel).await;
    assert_eq!(session.prompt_end().await, EndReason::Cancelled);
    session
        .send(Command::Message("second prompt".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;

    let second = &model.requests()[1].messages;
    assert_eq!(
        second[second.len() - 2..],
        [user(MESSAGE), user("second prompt")]
    );
}

#[tokio::test]
async fn a_cancel_while_no_prompt_runs_is_dropped() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![done("first"), done("second")]);
    let mut session = Opened::new(&scratch, model);

    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.send(Command::Cancel).await;
    session
        .send(Command::Message("second prompt".to_owned()))
        .await;

    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;
}

#[tokio::test]
async fn close_during_a_prompt_cancels_it_stops_its_command_and_ends_the_session() {
    let scratch = Scratch::new();
    let ready = scratch.pipe("ready");
    let model = ScriptedModel::new(vec![shell("call_1", &sleeping_command(&ready))]);
    let session = Opened::new(&scratch, model);

    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    written(&ready).await;
    let lines = session.close().await;

    let ends: Vec<&Entry> = lines
        .iter()
        .map(|line| &line.entry)
        .filter(|entry| {
            matches!(
                entry,
                Entry::ToolCallFinished { .. } | Entry::PromptEnded { .. }
            )
        })
        .collect();
    assert!(matches!(
        ends[..],
        [
            Entry::ToolCallFinished {
                status: ToolStatus::Cancelled,
                ..
            },
            Entry::PromptEnded {
                end: EndReason::Cancelled,
                ..
            }
        ]
    ));
}

/// Answers by how many replies the request already holds, so a resumed session that calls the
/// model again for a turn gets that turn's reply again.
struct ByTurnModel(Vec<Result<ModelReply, ModelFailure>>);

impl ModelClient for ByTurnModel {
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the reply is ready at once, as with the scripted model"
    )]
    async fn call(
        &self,
        request: &ModelRequest,
        _deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        let turn = request
            .messages
            .iter()
            .filter(|message| matches!(message, Message::Assistant { .. }))
            .count();
        self.0[turn].clone()
    }
}

/// The open session's replies by turn: one command, then an answer.
fn crash_script(command: &str) -> Vec<Result<ModelReply, ModelFailure>> {
    vec![shell("call_1", command), done("listed")]
}

#[tokio::test]
async fn a_session_cut_after_any_line_with_a_message_mid_run_resumes_to_the_same_end() {
    let scratch = Scratch::new();
    let (ready, go) = (scratch.pipe("ready"), scratch.pipe("go"));
    let command = held_command(&ready, &go);
    let mut session = Opened::new(&scratch, ByTurnModel(crash_script(&command)));
    session
        .send(Command::Message("list the files".to_owned()))
        .await;
    written(&ready).await;
    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.until(is_user_message).await;
    release(&go);
    session.prompt_end().await;
    session.close().await;
    // The command does not wait once the pipes are gone, so a resume that runs it goes on.
    fs::remove_file(&go).unwrap();
    fs::remove_file(&ready).unwrap();
    let clean = fs::read_to_string(scratch.record_path()).unwrap();
    let clean: Vec<&str> = clean.lines().collect();

    // Line 1 is the prompt, and the last line ends it, so a cut after any line between them
    // leaves something to carry on.
    for cut in 1..clean.len() - 1 {
        let kept = clean[..=cut].join("\n") + "\n";
        fs::write(scratch.record_path(), kept).unwrap();
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let resume_setup = ResumeSetup {
            limits: limits(),
            halter: build(),
            clock: clock(),
            policy: Policy::default(),
            when_asked: WhenAsked::Ask,
            environment_names: vec!["HOME".to_owned(), "PATH".to_owned()],
            gate_environment: halter_core::gate_environment::GateEnvironment::default(),
            os_sandbox: None,
            decision: None,
        };
        let mut handle = resume(
            stopped,
            resume_setup,
            None,
            ByTurnModel(crash_script(&command)),
            None,
        )
        .unwrap();
        let end = within_patience(async {
            while handle.events.recv().await.is_some() {}
            handle.finish().await
        })
        .await
        .unwrap();

        assert_eq!(end, EndReason::Completed, "cut after line {cut}");
        let lines = scratch.lines();
        let entries: Vec<&Entry> = lines.iter().map(|line| &line.entry).collect();
        let results = entries
            .iter()
            .filter(|entry| matches!(entry, Entry::ToolCallFinished { .. }))
            .count();
        assert_eq!(results, 1, "cut after line {cut}: one result for the call");
        let messages = entries
            .iter()
            .filter(|entry| is_user_message(entry))
            .count();
        let seen = build_request(&lines)
            .unwrap()
            .messages
            .iter()
            .filter(|message| **message == user(MESSAGE))
            .count();
        let expected = usize::from(cut >= kinds_until_message(&clean));
        assert_eq!(messages, expected, "cut after line {cut}: message lines");
        assert_eq!(
            seen, expected,
            "cut after line {cut}: messages the model saw"
        );
    }
}

/// The position of the `user_message` line in the clean record.
fn kinds_until_message(clean: &[&str]) -> usize {
    clean
        .iter()
        .position(|text| text.contains("\"type\":\"user_message\""))
        .expect("the clean record has the message")
}

/// A model whose every call panics, which stands for a bug in Halter.
struct PanickingModel;

impl ModelClient for PanickingModel {
    async fn call(
        &self,
        _request: &ModelRequest,
        _deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        panic!("a made-up bug in the model call");
    }
}

#[tokio::test]
#[should_panic(expected = "a made-up bug in the model call")]
async fn a_panic_in_the_session_carries_on_in_finish() {
    let scratch = Scratch::new();
    let session = Opened::new(&scratch, PanickingModel);
    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    // The task panics on the first model call, after which no command is read.
    let _ = within_patience(session.handle.finish()).await;
}

#[tokio::test]
async fn dropping_the_handle_stops_the_session_and_frees_its_record() {
    let scratch = Scratch::new();
    let ready = scratch.pipe("ready");
    let model = ScriptedModel::new(vec![shell("call_1", &sleeping_command(&ready))]);
    let session = Opened::new(&scratch, model);
    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    written(&ready).await;

    drop(session);

    // The task is stopped the next time the runtime looks at it, and its record lock goes with
    // it. A session left running would hold the lock while its command sleeps.
    let mut freed = false;
    for _ in 0..1000 {
        tokio::task::yield_now().await;
        if StoppedSession::open(&scratch.sessions(), SESSION).is_ok() {
            freed = true;
            break;
        }
    }
    assert!(
        freed,
        "the record is still locked after the handle was dropped"
    );
}

/// The session's event buffer holds 64 events. A reply with this many pieces of text, plus its
/// own line and its call's first line, fills the buffer once the client stops reading after
/// `turn_started`.
const TEXT_TO_FILL_THE_BUFFER: usize = 62;

/// A reply that streams `TEXT_TO_FILL_THE_BUFFER` pieces of text, then asks for one command.
fn filling_reply(command: &str) -> Result<ModelReply, ModelFailure> {
    let mut blocks: Vec<Block> = (0..TEXT_TO_FILL_THE_BUFFER)
        .map(|n| Block::Text {
            text: format!("piece {n} "),
        })
        .collect();
    blocks.push(Block::ToolCall {
        id: "call_1".to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": command}),
    });
    reply(StopReason::ToolUse, blocks)
}

/// A command that holds the named pipe `held` open for writing while it runs, so a reader sees
/// the pipe close once the command is stopped. It writes to `ready` once it holds the pipe.
fn holding_command(held: &std::path::Path, ready: &std::path::Path) -> String {
    format!(
        "exec 3> '{}'; echo > '{}'; exec sleep 30",
        held.display(),
        ready.display()
    )
}

#[tokio::test]
async fn a_client_that_stopped_reading_holds_up_no_message_or_cancel_mid_command() {
    let scratch = Scratch::new();
    let (held, ready) = (scratch.pipe("held"), scratch.pipe("ready"));
    let model = ScriptedModel::new(vec![filling_reply(&holding_command(&held, &ready))]);
    let mut session = Opened::new(&scratch, model);
    let stopped = written(&held);

    session
        .send(Command::Message("list the files".to_owned()))
        .await;
    session
        .until(|entry| matches!(entry, Entry::TurnStarted { .. }))
        .await;
    written(&ready).await;
    assert_eq!(session.handle.events.len(), 64, "the buffer is full");
    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.send(Command::Cancel).await;
    // The command's pipe closes while the client still reads nothing.
    stopped.await;

    assert_eq!(session.prompt_end().await, EndReason::Cancelled);
    let lines = session.close().await;
    let kinds = kinds(&lines);
    let at = |kind: &str| kinds.iter().position(|k| k == kind).unwrap();
    assert!(at("tool_call_started") < at("user_message"));
    assert!(at("user_message") < at("tool_call_finished"));
}

/// Resolves once the record on disk holds a line of this kind. The session runs on the same
/// thread, so each look lets it go on.
async fn on_disk(scratch: &Scratch, kind: &str) {
    let wanted = format!("\"type\":\"{kind}\"");
    within_patience(async {
        while !fs::read_to_string(scratch.record_path())
            .unwrap_or_default()
            .contains(&wanted)
        {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_message_that_comes_as_a_cap_ends_the_prompt_is_kept_for_the_next_prompt() {
    let scratch = Scratch::new();
    let mut session_setup = setup(&scratch);
    session_setup.limits.max_turns = 1;
    let model = ScriptedModel::new(vec![filling_reply("true"), done("leap years too")]);
    let mut session = Opened {
        handle: open(session_setup, model.clone(), None).unwrap(),
        lines: Vec::new(),
    };

    session
        .send(Command::Message("list the files".to_owned()))
        .await;
    session
        .until(|entry| matches!(entry, Entry::TurnStarted { .. }))
        .await;
    // The full buffer holds the session at the command's result, after its last step.
    on_disk(&scratch, "tool_call_finished").await;
    session.send(Command::Message(MESSAGE.to_owned())).await;
    assert_eq!(session.prompt_end().await, EndReason::TurnCap);
    session
        .send(Command::Message("second prompt".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let lines = session.close().await;

    let prompts: Vec<&str> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::PromptStarted { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(prompts, ["list the files", "second prompt"]);
    let second = &model.requests()[1].messages;
    assert_eq!(
        second[second.len() - 2..],
        [user(MESSAGE), user("second prompt")]
    );
}

#[tokio::test]
async fn a_cancel_that_comes_after_the_last_step_is_not_kept_for_the_next_prompt() {
    let scratch = Scratch::new();
    let mut answer: Vec<Block> = (0..70).map(|n| say(&format!("piece {n} "))).collect();
    answer.push(say("done"));
    let model = ScriptedModel::new(vec![reply(StopReason::EndTurn, answer), done("second")]);
    let mut session = Opened::new(&scratch, model);

    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    // The client reads nothing, so the session waits to pass on the answer after writing it.
    on_disk(&scratch, "assistant_message").await;
    session.send(Command::Cancel).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session
        .send(Command::Message("second prompt".to_owned()))
        .await;

    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;
}

fn say(text: &str) -> Block {
    Block::Text {
        text: text.to_owned(),
    }
}

#[tokio::test]
async fn a_message_during_a_retry_wait_is_recorded_and_read_by_a_later_turn() {
    let scratch = Scratch::new();
    let session_setup = setup(&scratch);
    let clock = session_setup.clock.clone();
    let wait = Duration::from_secs(5);
    let model = ScriptedModel::new(vec![
        Err(ModelFailure::RateLimited {
            retry_after_ms: Some(5_000),
        }),
        done("first"),
        done("leap years too"),
    ]);
    let mut session = Opened {
        handle: open(session_setup, model.clone(), None).unwrap(),
        lines: Vec::new(),
    };

    session
        .send(Command::Message("check the dates".to_owned()))
        .await;
    session
        .until(|entry| matches!(entry, Entry::ModelCallFailed { .. }))
        .await;
    session.send(Command::Message(MESSAGE.to_owned())).await;
    session.until(is_user_message).await;
    within_patience(clock.advance_through_sleep(wait)).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;

    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0], requests[1], "the retry sends the same request");
    assert_eq!(requests[2].messages.last(), Some(&user(MESSAGE)));
}

#[tokio::test]
async fn finish_with_no_close_ends_the_session_once_no_other_sender_is_left() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![done("first")]);
    let mut session = Opened::new(&scratch, model);
    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);

    within_patience(session.handle.finish()).await.unwrap();
}

fn guard_messages(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::GuardMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

// At the terminal a person reads the answer, so the guard stays quiet there. `halter resume`
// runs with nobody watching, so it asks, whatever mode line 0 names.
#[tokio::test]
async fn the_finish_check_is_asked_by_a_resume_but_never_at_the_terminal() {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch);
    setup.profile.guards = Some(Guards { finish_check: true });
    let model = ScriptedModel::new(vec![shell("call_1", "true"), done("fixed")]);
    let mut session = Opened {
        handle: open(setup, model, None).expect("the session opens"),
        lines: Vec::new(),
    };
    session
        .send(Command::Message("fix the dates".to_owned()))
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let lines = session.close().await;
    assert_eq!(guard_messages(&lines), Vec::<String>::new());

    // Cut the record just before the prompt ended, as a stop between the final reply and the
    // check would leave it.
    let clean = fs::read_to_string(scratch.record_path()).unwrap();
    let clean: Vec<&str> = clean.lines().collect();
    fs::write(
        scratch.record_path(),
        clean[..clean.len() - 1].join("\n") + "\n",
    )
    .unwrap();
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let resume_setup = ResumeSetup {
        limits: limits(),
        halter: build(),
        clock: clock(),
        policy: Policy::default(),
        when_asked: WhenAsked::Ask,
        environment_names: vec!["HOME".to_owned(), "PATH".to_owned()],
        gate_environment: halter_core::gate_environment::GateEnvironment::default(),
        os_sandbox: None,
        decision: None,
    };
    let model = ScriptedModel::new(vec![done("checked, still fixed")]);
    let mut handle = resume(stopped, resume_setup, None, model.clone(), None).unwrap();
    let end = within_patience(async {
        while handle.events.recv().await.is_some() {}
        handle.finish().await
    })
    .await
    .unwrap();

    assert_eq!(end, EndReason::Completed);
    let lines = scratch.lines();
    let texts = guard_messages(&lines);
    assert_eq!(texts.len(), 1);
    let requests = model.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].messages.last(), Some(&user(&texts[0])));
    let turns: Vec<u32> = lines
        .iter()
        .filter_map(|line| match line.entry {
            Entry::TurnStarted { turn, .. } => Some(turn),
            _ => None,
        })
        .collect();
    assert_eq!(turns, [1, 2, 3]);
    let Some(Entry::PromptEnded { prompt_totals, .. }) = lines.last().map(|line| &line.entry)
    else {
        panic!("the prompt ended");
    };
    assert_eq!(prompt_totals.turns, 3);
}
