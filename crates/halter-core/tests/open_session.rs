//! Runs sessions that stay open: several prompts, messages added mid-run, cancels and the close.

#[path = "open_session/inspecting.rs"]
mod inspecting;
#[path = "open_session/notes_for_change.rs"]
mod notes_for_change;
#[path = "open_session/pictures.rs"]
mod pictures;
#[path = "open_session/rewinding.rs"]
mod rewinding;
#[path = "open_session/titling.rs"]
mod titling;
#[path = "fixtures/while_files_grow.rs"]
mod while_files_grow;

use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::approval::{DecidedBy, Decision};
use halter_core::checkpoints::CheckpointsOff;
use halter_core::clock::ManualClock;
use halter_core::context::build_request;
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{CompactionCause, EndReason, Entry, Line, SessionChange, ToolStatus};
use halter_core::guards::Guards;
use halter_core::limits::Limits;
use halter_core::manifest::{BuildInfo, Mode};
use halter_core::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelReply, ModelRequest, Provider,
    ProviderContent, StopReason, Usage,
};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::profile::Profile;
use halter_core::resume::{ResumeSetup, StoppedSession, reopen, resume};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{
    Command, Event, OpenSessionHandle, SessionError, SessionSetup, open, start,
};
use halter_core::session_checkpoints::CheckpointSetup;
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
        wait_for_model_minutes: 0,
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
        refuses_unreadable: false,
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

/// Fails the test instead of hanging it. A session is waited for event by event, so that a long one
/// doesn't run out of time on a busy machine.
async fn within_patience<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, work)
        .await
        .expect("the session gets there within 3 seconds")
}

/// Resolves once something has written to the named pipe and closed it.
fn written(pipe: &std::path::Path) -> impl Future<Output = ()> + use<> {
    let has_written = writer_of(pipe);
    async move {
        within_patience(has_written)
            .await
            .expect("the reading thread sends once the pipe is closed");
    }
}

/// Hears once something has written to the named pipe and closed it. A plain thread opens it, since
/// opening a named pipe blocks until a writer comes.
fn writer_of(pipe: &std::path::Path) -> tokio::sync::oneshot::Receiver<()> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let path = pipe.to_owned();
    std::thread::spawn(move || {
        fs::read(path).expect("the named pipe can be read");
        // The test may have ended already, and then nobody is waiting.
        let _ = sender.send(());
    });
    receiver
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
        loop {
            match within_patience(self.handle.events.recv())
                .await
                .expect("the line comes")
            {
                Event::Recorded(line) => {
                    self.lines.push(line.clone());
                    if wanted(&line.entry) {
                        return line.entry;
                    }
                }
                Event::MessageDelta { .. }
                | Event::ModelProgress(_)
                | Event::ToolOutput { .. }
                | Event::CheckpointProgress(_)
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
        while let Some(event) = within_patience(self.handle.events.recv()).await {
            if let Event::Recorded(line) = event {
                self.lines.push(line);
            }
        }
        within_patience(self.handle.finish())
            .await
            .expect("the session ends without an error");
        self.lines
    }
}

fn is_user_message(entry: &Entry) -> bool {
    matches!(entry, Entry::UserMessage { .. })
}

fn user(text: &str) -> Message {
    Message::User {
        text: text.to_owned(),
        pictures: Vec::new(),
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
    let model = ScriptedModel::new(vec![done("first"), done("second"), done("third")]);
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
    /// Has one permit more with each call that came.
    called: Arc<Semaphore>,
}

impl ModelClient for HeldModel {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        self.called.add_permits(1);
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
        called: Arc::new(Semaphore::new(0)),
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
async fn a_message_during_a_reply_with_nothing_in_it_is_answered() {
    for empty_replies in [1, 3] {
        let scratch = Scratch::new();
        let script = [vec![done(""); empty_replies], vec![done("leap years too")]].concat();
        let model = HeldModel {
            script: ScriptedModel::new(script),
            permits: Arc::new(Semaphore::new(empty_replies - 1)),
            called: Arc::new(Semaphore::new(0)),
        };
        let mut session = Opened::new(&scratch, model.clone());

        session
            .send(Command::Message("check the dates".to_owned()))
            .await;
        for _ in 0..empty_replies {
            session
                .until(|entry| matches!(entry, Entry::TurnStarted { .. }))
                .await;
        }
        session.send(Command::Message(MESSAGE.to_owned())).await;
        session.until(is_user_message).await;
        model.permits.add_permits(2);
        assert_eq!(session.prompt_end().await, EndReason::Completed);
        let lines = session.close().await;

        let requests = model.script.requests();
        assert_eq!(requests.len(), empty_replies + 1);
        assert!(requests[empty_replies].messages.contains(&user(MESSAGE)));
        let prompts = lines
            .iter()
            .filter(|line| matches!(line.entry, Entry::PromptStarted { .. }));
        assert_eq!(prompts.count(), 1);
    }
}

#[tokio::test]
async fn a_one_prompt_session_also_reads_a_message_before_it_ends() {
    let scratch = Scratch::new();
    let model = HeldModel {
        script: ScriptedModel::new(vec![done("first"), done("leap years too")]),
        permits: Arc::new(Semaphore::new(0)),
        called: Arc::new(Semaphore::new(0)),
    };
    let mut handle = start(
        setup(&scratch),
        "check the dates".to_owned(),
        model.clone(),
        None,
    )
    .unwrap();

    while let Some(event) = within_patience(handle.events.recv()).await {
        if let Event::Recorded(line) = event
            && matches!(line.entry, Entry::TurnStarted { .. })
        {
            break;
        }
    }
    handle
        .commands
        .send(Command::Message(MESSAGE.to_owned()))
        .await
        .unwrap();
    while let Some(event) = within_patience(handle.events.recv()).await {
        if let Event::Recorded(line) = event
            && is_user_message(&line.entry)
        {
            break;
        }
    }
    model.permits.add_permits(2);
    while within_patience(handle.events.recv()).await.is_some() {}
    let end = within_patience(handle.finish()).await.unwrap();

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
        let mut handle = resume(
            stopped,
            resume_setup(WhenAsked::Ask),
            None,
            ByTurnModel(crash_script(&command)),
            None,
        )
        .unwrap();
        while within_patience(handle.events.recv()).await.is_some() {}
        let end = within_patience(handle.finish()).await.unwrap();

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
    let model = ScriptedModel::new(vec![done("checked, still fixed")]);
    let mut handle = resume(
        stopped,
        resume_setup(WhenAsked::Ask),
        None,
        model.clone(),
        None,
    )
    .unwrap();
    while within_patience(handle.events.recv()).await.is_some() {}
    let end = within_patience(handle.finish()).await.unwrap();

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

/// How a session is opened from its record in these tests.
fn resume_setup(when_asked: WhenAsked) -> ResumeSetup<ManualClock> {
    ResumeSetup {
        refuses_unreadable: false,
        limits: limits(),
        halter: build(),
        clock: clock(),
        policy: Policy::default(),
        when_asked,
        environment_names: vec!["HOME".to_owned(), "PATH".to_owned()],
        gate_environment: halter_core::gate_environment::GateEnvironment::default(),
        os_sandbox: None,
        checkpoints: CheckpointSetup::Off(CheckpointsOff::Flag),
        skills: None,
        person: PersonAt::Terminal,
        decision: None,
        check: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
    }
}

/// Opens the stopped session again so that it stays open.
fn reopened(scratch: &Scratch, model: impl ModelClient + Send + Sync + 'static) -> Opened {
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("the record opens");
    Opened {
        handle: reopen(stopped, resume_setup(WhenAsked::Ask), model, None)
            .expect("the session opens again"),
        lines: Vec::new(),
    }
}

/// The record's lines up to the first that matches, that one included, as the text on disk.
fn text_through(record: &str, wanted: impl Fn(&Entry) -> bool) -> String {
    let at = record
        .lines()
        .position(|text| {
            let line: Line = serde_json::from_str(text).expect("the line is whole");
            wanted(&line.entry)
        })
        .expect("a line matches");
    record.split_inclusive('\n').take(at + 1).collect()
}

/// Each call's results in the record, by the call's id and in the record's order.
fn results(lines: &[Line]) -> Vec<(String, ToolStatus)> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished {
                call_id, status, ..
            } => Some((call_id.clone(), *status)),
            _ => None,
        })
        .collect()
}

/// A command that leaves one more line in `ran.txt` each time it runs.
const COUNTED: &str = "echo ran >> ran.txt";

fn times_run(scratch: &Scratch) -> usize {
    fs::read_to_string(scratch.0.join("workspace/ran.txt")).map_or(0, |text| text.lines().count())
}

/// Runs one prompt to its end in an open session, closes it and returns its record's text.
async fn one_prompt(scratch: &Scratch, model: impl ModelClient + Send + Sync + 'static) -> String {
    let mut session = Opened::new(scratch, model);
    session
        .send(Command::Message("first prompt".to_owned()))
        .await;
    session.prompt_end().await;
    session.close().await;
    fs::read_to_string(scratch.record_path()).expect("the session has a record")
}

#[tokio::test]
async fn a_session_opened_from_its_record_goes_on_where_it_ended() {
    let scratch = Scratch::new();
    one_prompt(&scratch, ScriptedModel::new(vec![done("first answer")])).await;

    let model = ScriptedModel::new(vec![done("second answer"), done("third answer")]);
    let mut session = reopened(&scratch, model.clone());
    // Neither means anything while no prompt runs.
    session.send(Command::CarryOn).await;
    session.send(Command::Cancel).await;
    for text in ["second prompt", "third prompt"] {
        session.send(Command::Message(text.to_owned())).await;
        assert_eq!(session.prompt_end().await, EndReason::Completed);
    }
    let sent = session.close().await;

    let prompt_kinds = [
        "prompt_started",
        "turn_started",
        "assistant_message",
        "prompt_ended",
    ];
    let mut expected = vec!["session_resumed"];
    expected.extend(prompt_kinds);
    expected.extend(prompt_kinds);
    assert_eq!(kinds(&sent), expected, "only the new lines are sent");
    let lines = scratch.lines();
    assert_eq!(lines[lines.len() - sent.len()..], sent);
    let numbers: Vec<u32> = lines
        .iter()
        .filter_map(|line| match line.entry {
            Entry::PromptStarted { prompt, .. } | Entry::PromptEnded { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    assert_eq!(numbers, [1, 1, 2, 2, 3, 3]);
    let asked: Vec<Message> = model.requests()[1]
        .messages
        .iter()
        .filter(|message| matches!(message, Message::User { .. }))
        .cloned()
        .collect();
    assert_eq!(
        asked,
        ["first prompt", "second prompt", "third prompt"].map(user)
    );
    let Some(Entry::PromptEnded { session_totals, .. }) = lines.last().map(|line| &line.entry)
    else {
        panic!("the last prompt ended");
    };
    assert_eq!(session_totals.turns, 3);
}

#[tokio::test]
async fn a_cut_off_prompt_waits_and_a_close_leaves_it_as_it_is() {
    let scratch = Scratch::new();
    let script = vec![shell("call_1", COUNTED), done("done")];
    let record = one_prompt(&scratch, ByTurnModel(script.clone())).await;
    let cut = text_through(&record, |entry| {
        matches!(entry, Entry::ToolCallStarted { .. })
    });
    fs::write(scratch.record_path(), &cut).unwrap();

    let model = ScriptedModel::new(Vec::new());
    let mut session = reopened(&scratch, model.clone());
    session
        .until(|entry| matches!(entry, Entry::SessionResumed { .. }))
        .await;
    session
        .send(Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Allowed,
        })
        .await;
    let sent = session.close().await;

    assert_eq!(kinds(&sent), ["session_resumed"]);
    let Entry::SessionResumed { calls_in_doubt, .. } = &sent[0].entry else {
        panic!("the line is {:?}", sent[0]);
    };
    assert_eq!(calls_in_doubt, &["call_1"]);
    assert_eq!(model.requests().len(), 0);

    // Every sender of commands going away leaves it cut off too, and it can still be carried on.
    let session = reopened(&scratch, ScriptedModel::new(Vec::new()));
    within_patience(session.handle.finish()).await.unwrap();
    let mut session = reopened(&scratch, ByTurnModel(script));
    session.send(Command::CarryOn).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;
    assert_eq!(times_run(&scratch), 1);
}

#[tokio::test]
async fn a_prompt_cut_off_after_any_line_is_carried_on_to_the_same_end_and_takes_the_next() {
    let scratch = Scratch::new();
    let script = vec![shell("call_1", COUNTED), done("done"), done("next")];
    let record = one_prompt(&scratch, ByTurnModel(script.clone())).await;
    let clean: Vec<&str> = record.lines().collect();

    for cut in 1..clean.len() - 1 {
        fs::write(scratch.record_path(), clean[..=cut].join("\n") + "\n").unwrap();
        let mut session = reopened(&scratch, ByTurnModel(script.clone()));
        session.send(Command::CarryOn).await;
        assert_eq!(session.prompt_end().await, EndReason::Completed);
        session
            .send(Command::Message("second prompt".to_owned()))
            .await;
        assert_eq!(session.prompt_end().await, EndReason::Completed);
        session.close().await;

        let lines = scratch.lines();
        assert_eq!(results(&lines).len(), 1, "cut after line {cut}");
        let last = &lines[lines.len() - 1].entry;
        assert!(
            matches!(last, Entry::PromptEnded { prompt: 2, .. }),
            "cut after line {cut}: {last:?}"
        );
    }
}

#[tokio::test]
async fn a_cut_off_prompt_that_is_stopped_closes_its_calls_and_runs_nothing_more() {
    let scratch = Scratch::new();
    let two_calls = reply(
        StopReason::ToolUse,
        ["call_1", "call_2"]
            .map(|id| Block::ToolCall {
                id: id.to_owned(),
                name: "shell".to_owned(),
                input: json!({"command": COUNTED}),
            })
            .to_vec(),
    );
    let record = one_prompt(&scratch, ScriptedModel::new(vec![two_calls, done("done")])).await;
    assert_eq!(times_run(&scratch), 2);
    let clean: Vec<&str> = record.lines().collect();
    let cut_kinds = kinds(&scratch.lines());

    for cut in 1..clean.len() - 1 {
        fs::write(scratch.record_path(), clean[..=cut].join("\n") + "\n").unwrap();
        let model = ScriptedModel::new(vec![done("next")]);
        let mut session = reopened(&scratch, model.clone());
        session.send(Command::Cancel).await;
        let end = session.prompt_end().await;
        assert_eq!(model.requests().len(), 0, "cut after line {cut}");
        session
            .send(Command::Message("second prompt".to_owned()))
            .await;
        assert_eq!(session.prompt_end().await, EndReason::Completed);
        session.close().await;

        // The last cut is after the final reply, so the prompt had ended in all but its line.
        let expected = if cut == clean.len() - 2 {
            EndReason::Completed
        } else {
            EndReason::Cancelled
        };
        assert_eq!(end, expected, "cut after line {cut}");
        let started = cut_kinds[..=cut]
            .iter()
            .filter(|kind| *kind == "tool_call_started")
            .count();
        let finished = cut_kinds[..=cut]
            .iter()
            .filter(|kind| *kind == "tool_call_finished")
            .count();
        let replied = cut_kinds[..=cut]
            .iter()
            .any(|kind| kind == "assistant_message");
        let mut statuses = vec![ToolStatus::Completed; finished];
        statuses.resize(started, ToolStatus::Unknown);
        statuses.resize(if replied { 2 } else { 0 }, ToolStatus::NotRun);
        let found: Vec<ToolStatus> = results(&scratch.lines())
            .into_iter()
            .map(|(_, status)| status)
            .collect();
        assert_eq!(found, statuses, "cut after line {cut}");
    }
    assert_eq!(times_run(&scratch), 2, "no command ran again");
}

#[tokio::test]
async fn an_edit_that_was_never_made_is_made_by_carrying_on_and_not_by_stopping() {
    let edit = reply(
        StopReason::ToolUse,
        vec![Block::ToolCall {
            id: "call_1".to_owned(),
            name: "edit".to_owned(),
            input: json!({"path": "days.txt", "old_text": "365", "new_text": "366"}),
        }],
    );
    for (on_disk, choice, status, left) in [
        ("365", Command::CarryOn, ToolStatus::Completed, "366"),
        ("365", Command::Cancel, ToolStatus::Cancelled, "365"),
        // The edit had reached the file, so stopping says so and takes nothing back.
        ("366", Command::Cancel, ToolStatus::Completed, "366"),
    ] {
        let scratch = Scratch::new();
        let file = scratch.0.join("workspace/days.txt");
        fs::write(&file, "365").unwrap();
        let script = vec![edit.clone(), done("done")];
        let record = one_prompt(&scratch, ByTurnModel(script.clone())).await;
        let cut = text_through(&record, |entry| {
            matches!(entry, Entry::ToolCallStarted { .. })
        });
        fs::write(scratch.record_path(), cut).unwrap();
        fs::write(&file, on_disk).unwrap();

        let mut session = reopened(&scratch, ByTurnModel(script));
        session.send(choice.clone()).await;
        session.prompt_end().await;
        session.close().await;

        assert_eq!(fs::read_to_string(&file).unwrap(), left, "{choice:?}");
        assert_eq!(
            results(&scratch.lines()),
            [("call_1".to_owned(), status)],
            "{choice:?} with {on_disk} on disk"
        );
    }
}

#[tokio::test]
async fn a_message_to_a_cut_off_prompt_is_answered_in_it_or_in_the_next_one() {
    let scratch = Scratch::new();
    let script = vec![shell("call_1", COUNTED), done("done"), done("and that")];
    let record = one_prompt(&scratch, ByTurnModel(script.clone())).await;
    let clean: Vec<&str> = record.lines().collect();

    let carried_on_first = [false, true];
    for (cut, carry_on) in
        (1..clean.len() - 1).flat_map(|cut| carried_on_first.map(|carry_on| (cut, carry_on)))
    {
        fs::write(scratch.record_path(), clean[..=cut].join("\n") + "\n").unwrap();
        let mut session = reopened(&scratch, ByTurnModel(script.clone()));
        if carry_on {
            session.send(Command::CarryOn).await;
        }
        session.send(Command::Message(MESSAGE.to_owned())).await;
        // The last cut is after the final reply, so the prompt had ended in all but its line.
        let prompts = if cut == clean.len() - 2 { 2 } else { 1 };
        for _ in 0..prompts {
            assert_eq!(session.prompt_end().await, EndReason::Completed);
        }
        session.close().await;

        let lines = scratch.lines();
        let started = kinds(&lines)
            .iter()
            .filter(|kind| *kind == "prompt_started")
            .count();
        assert_eq!(started, prompts, "cut after line {cut}, {carry_on}");
        let messages = build_request(&lines).unwrap().messages;
        let at = messages
            .iter()
            .position(|message| *message == user(MESSAGE))
            .expect("the message reaches the model");
        assert!(
            messages[at..]
                .iter()
                .any(|message| matches!(message, Message::Assistant { .. })),
            "cut after line {cut}, {carry_on}: the model answered after the message"
        );
    }
}

#[tokio::test]
async fn a_message_after_a_prompt_that_failed_ends_it_and_starts_the_next() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![Err(ModelFailure::AuthFailed)]);
    let record = one_prompt(&scratch, model).await;
    let cut = text_through(&record, |entry| {
        matches!(entry, Entry::ModelCallFailed { .. })
    });
    fs::write(scratch.record_path(), cut).unwrap();

    let model = ScriptedModel::new(vec![done("done now")]);
    let mut session = reopened(&scratch, model.clone());
    session.send(Command::Message(MESSAGE.to_owned())).await;
    let failure = ModelFailure::AuthFailed;
    assert_eq!(
        session.prompt_end().await,
        EndReason::ModelError { failure }
    );
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;

    assert_eq!(model.requests()[0].messages.last(), Some(&user(MESSAGE)));
    let numbers: Vec<u32> = scratch
        .lines()
        .iter()
        .filter_map(|line| match line.entry {
            Entry::PromptStarted { prompt, .. } | Entry::PromptEnded { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    assert_eq!(numbers, [1, 1, 2, 2]);
}

#[tokio::test]
async fn a_stop_right_after_that_message_ends_the_prompt_it_started() {
    for stop in [Command::Cancel, Command::Close] {
        let scratch = Scratch::new();
        let record = one_prompt(&scratch, ScriptedModel::new(vec![done("done")])).await;
        let lines = record.lines().count();
        let cut: String = record.split_inclusive('\n').take(lines - 1).collect();
        fs::write(scratch.record_path(), cut).unwrap();

        let model = ScriptedModel::new(Vec::new());
        let mut session = reopened(&scratch, model.clone());
        session.send(Command::Message(MESSAGE.to_owned())).await;
        session.send(stop).await;
        assert_eq!(session.prompt_end().await, EndReason::Completed);
        assert_eq!(session.prompt_end().await, EndReason::Cancelled);
        within_patience(session.handle.finish()).await.unwrap();
        assert_eq!(model.requests().len(), 0);
    }
}

/// A headless session that ran a command and was asked to check its work, stopped before its
/// prompt ended: right after the check, or after the reply to it that `last` gives.
async fn stopped_at_the_finish_check(last: Option<Result<ModelReply, ModelFailure>>) -> Scratch {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch);
    setup.profile.guards = Some(Guards { finish_check: true });
    let answered = last.is_some();
    let mut script = vec![shell("call_1", "true"), done("fixed")];
    script.push(last.unwrap_or_else(|| done("checked")));
    let handle = start(setup, "fix it".to_owned(), ScriptedModel::new(script), None)
        .expect("the session starts");
    within_patience(handle.finish())
        .await
        .expect("the session ends cleanly");
    let record = fs::read_to_string(scratch.record_path()).expect("the session has a record");
    let lines = record.lines().count();
    let cut = if answered {
        record.split_inclusive('\n').take(lines - 1).collect()
    } else {
        text_through(&record, |entry| matches!(entry, Entry::GuardMessage { .. }))
    };
    fs::write(scratch.record_path(), cut).expect("the record can be cut");
    scratch
}

#[tokio::test]
async fn work_that_stood_finished_before_the_check_ends_as_completed_when_it_is_stopped() {
    let cut_short = reply(
        StopReason::OutputLimit,
        vec![Block::Text {
            text: "I check".to_owned(),
        }],
    );
    let scratch = stopped_at_the_finish_check(Some(cut_short)).await;
    let mut session = reopened(&scratch, ScriptedModel::new(Vec::new()));
    session.send(Command::Cancel).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;
}

#[tokio::test]
async fn a_message_that_joins_a_checked_prompt_and_fails_is_not_reported_as_completed() {
    let scratch = stopped_at_the_finish_check(None).await;
    let failure = ModelFailure::AuthFailed;
    let model = ScriptedModel::new(vec![Err(failure.clone())]);
    let mut session = reopened(&scratch, model);
    session.send(Command::Message(MESSAGE.to_owned())).await;
    assert_eq!(
        session.prompt_end().await,
        EndReason::ModelError { failure }
    );
    session.close().await;
}

/// A command the gate can't read, so it is asked about.
const QUESTIONED: &str = "$(echo echo) ran >> ran.txt";

/// A session whose command ran once and whose record then lost everything after the question
/// about it.
async fn stopped_at_a_question() -> Scratch {
    let scratch = Scratch::new();
    let is_question = |entry: &Entry| matches!(entry, Entry::ApprovalRequested { .. });
    let script = vec![shell("call_1", QUESTIONED), done("done")];
    let mut session = Opened::new(&scratch, ByTurnModel(script));
    session.send(Command::Message("run it".to_owned())).await;
    session.until(is_question).await;
    session.send(decide("call_1", Decision::Allowed)).await;
    session.prompt_end().await;
    session.close().await;
    let record = fs::read_to_string(scratch.record_path()).expect("the session has a record");
    fs::write(scratch.record_path(), text_through(&record, is_question))
        .expect("the record is cut");
    scratch
}

fn decide(call_id: &str, decision: Decision) -> Command {
    Command::Decide {
        call_id: call_id.to_owned(),
        decision,
    }
}

#[tokio::test]
async fn a_refused_command_is_not_asked_about_again_until_the_user_writes() {
    let scratch = Scratch::new();
    let is_question = |entry: &Entry| matches!(entry, Entry::ApprovalRequested { .. });
    let script = vec![
        shell("call_1", QUESTIONED),
        shell("call_2", QUESTIONED),
        done("done"),
        shell("call_3", QUESTIONED),
        done("done"),
    ];
    let mut session = Opened::new(&scratch, ByTurnModel(script));
    session.send(Command::Message("run it".to_owned())).await;
    session.until(is_question).await;
    session.send(decide("call_1", Decision::Refused)).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session
        .send(Command::Message("run it after all".to_owned()))
        .await;
    session.until(is_question).await;
    session.send(decide("call_3", Decision::Allowed)).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let sent = session.close().await;

    let asked: Vec<&str> = sent
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ApprovalRequested { call_id, .. } => Some(call_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(asked, ["call_1", "call_3"]);
    let refused = ToolStatus::RefusedByBoundary;
    assert_eq!(
        results(&sent),
        [
            ("call_1".to_owned(), refused),
            ("call_2".to_owned(), refused),
            ("call_3".to_owned(), ToolStatus::Completed)
        ]
    );
    assert_eq!(times_run(&scratch), 1);
}

#[tokio::test]
async fn an_answer_sent_as_the_prompt_is_carried_on_is_taken() {
    for (decision, other, status, runs) in [
        (
            Decision::Allowed,
            Decision::Refused,
            ToolStatus::Completed,
            2,
        ),
        (
            Decision::Refused,
            Decision::Allowed,
            ToolStatus::RefusedByBoundary,
            1,
        ),
    ] {
        let scratch = stopped_at_a_question().await;
        let mut session = reopened(&scratch, ByTurnModel(vec![done("unused"), done("done")]));
        session.send(Command::CarryOn).await;
        session.send(decide("call_9", other)).await;
        session.send(decide("call_1", decision)).await;
        assert_eq!(session.prompt_end().await, EndReason::Completed);
        let sent = session.close().await;

        assert!(
            sent.iter().any(|line| matches!(
                &line.entry,
                Entry::ApprovalDecided { decision: written, decided_by: DecidedBy::Person, .. }
                    if *written == decision
            )),
            "{sent:?}"
        );
        assert_eq!(results(&sent), [("call_1".to_owned(), status)]);
        assert_eq!(times_run(&scratch), runs);
    }
}

#[tokio::test]
async fn a_question_left_open_is_answered_in_the_session_opened_again() {
    for (decision, status, runs) in [
        (Decision::Allowed, ToolStatus::Completed, 2),
        (Decision::Refused, ToolStatus::RefusedByBoundary, 1),
    ] {
        let scratch = stopped_at_a_question().await;
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let setup = resume_setup(WhenAsked::Ask);
        let clock = setup.clock.clone();
        let mut session = Opened {
            handle: reopen(
                stopped,
                setup,
                ByTurnModel(vec![done("unused"), done("done")]),
                None,
            )
            .unwrap(),
            lines: Vec::new(),
        };
        session.send(Command::CarryOn).await;
        session.send(Command::Message(MESSAGE.to_owned())).await;
        // Once the message is written the question is what the session waits on. Time spent on
        // it is not the prompt's, however long it is.
        session.until(is_user_message).await;
        clock.advance(Duration::from_secs(3 * limits().max_seconds));
        session.send(decide("call_1", decision)).await;
        assert_eq!(session.prompt_end().await, EndReason::Completed);
        let sent = session.close().await;

        let decided: Vec<&Entry> = sent
            .iter()
            .map(|line| &line.entry)
            .filter(|entry| matches!(entry, Entry::ApprovalDecided { .. }))
            .collect();
        assert!(
            matches!(
                decided[..],
                [Entry::ApprovalDecided { decision: written, decided_by: DecidedBy::Person, .. }]
                    if *written == decision
            ),
            "{decided:?}"
        );
        assert_eq!(results(&sent), [("call_1".to_owned(), status)]);
        assert_eq!(times_run(&scratch), runs);
    }
}

#[tokio::test]
async fn a_question_left_open_cannot_be_opened_where_it_would_wait_for_a_later_answer() {
    let scratch = Scratch::new();
    let script = vec![shell("call_1", "$(echo echo) ran >> ran.txt")];
    let mut setup = setup(&scratch);
    setup.when_asked = WhenAsked::Wait;
    let handle = start(
        setup,
        "run it".to_owned(),
        ByTurnModel(script.clone()),
        None,
    )
    .unwrap();
    let waits = within_patience(handle.finish()).await;
    assert!(matches!(
        waits,
        Err(SessionError::WaitingForDecision { .. })
    ));

    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let refused = reopen(
        stopped,
        resume_setup(WhenAsked::Wait),
        ByTurnModel(script),
        None,
    );
    assert!(matches!(
        refused,
        Err(SessionError::WaitingForDecision { call_id, .. }) if call_id == "call_1"
    ));
}

#[tokio::test]
async fn the_finish_check_is_not_asked_when_a_session_is_opened_again_at_the_terminal() {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch);
    setup.profile.guards = Some(Guards { finish_check: true });
    let mut session = Opened {
        handle: open(
            setup,
            ScriptedModel::new(vec![shell("call_1", "true"), done("fixed")]),
            None,
        )
        .expect("the session opens"),
        lines: Vec::new(),
    };
    session
        .send(Command::Message("fix the dates".to_owned()))
        .await;
    session.prompt_end().await;
    session.close().await;
    let record = fs::read_to_string(scratch.record_path()).unwrap();
    let clean: Vec<&str> = record.lines().collect();
    fs::write(
        scratch.record_path(),
        clean[..clean.len() - 1].join("\n") + "\n",
    )
    .unwrap();

    let model = ScriptedModel::new(Vec::new());
    let mut session = reopened(&scratch, model.clone());
    session.send(Command::CarryOn).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;
    assert_eq!(model.requests().len(), 0);
}

/// A message that alone is more than what a compaction leaves in view.
fn long_message() -> Command {
    Command::Message("Days are whole. ".repeat(5_200))
}

fn is_compacted(entry: &Entry) -> bool {
    matches!(entry, Entry::Compacted { .. })
}

/// The text of the last message in each request.
fn last_messages(model: &ScriptedModel) -> Vec<String> {
    let requests = model.requests();
    let last = requests
        .iter()
        .map(|request| match request.messages.last() {
            Some(Message::User { text, .. }) => text.clone(),
            _ => String::new(),
        });
    last.collect()
}

#[tokio::test]
async fn a_compaction_asked_for_between_prompts_comes_before_the_next_ones_first_turn() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![
        done("first answer"),
        done("second answer"),
        done("The parser reads bytes."),
        done("third answer"),
        done("fourth answer"),
    ]);
    let mut session = Opened::new(&scratch, model.clone());
    for prompt in [Command::Message("first prompt".to_owned()), long_message()] {
        session.send(prompt).await;
        session.prompt_end().await;
    }
    let keep = Some("the parser decisions".to_owned());
    session.send(Command::Compact { keep }).await;
    for prompt in ["third prompt", "fourth prompt"] {
        session.send(Command::Message(prompt.to_owned())).await;
        session.prompt_end().await;
    }
    let lines = session.close().await;

    let compactions: Vec<&Line> = lines.iter().filter(|l| is_compacted(&l.entry)).collect();
    let [compacted] = compactions[..] else {
        panic!("it is compacted {} times", compactions.len());
    };
    let Entry::Compacted {
        because, digest, ..
    } = &compacted.entry
    else {
        unreachable!("the line was matched as compacted");
    };
    assert_eq!(*because, CompactionCause::Asked);
    assert!(digest.contains("    first answer\n"), "{digest}");
    assert!(
        digest.ends_with("    The parser reads bytes.\n"),
        "{digest}"
    );
    let last = last_messages(&model);
    assert!(
        last[2].ends_with("\nThe user asks you to keep this above all:\nthe parser decisions\n"),
        "{}",
        last[2]
    );
    assert_eq!(last[3], "third prompt");
    let asked = lines.iter().find_map(|line| match &line.entry {
        Entry::NotesWritten { asked_to_keep, .. } => Some(asked_to_keep.as_deref()),
        _ => None,
    });
    assert_eq!(asked, Some(Some("the parser decisions")));
}

#[tokio::test]
async fn a_compaction_asked_for_while_a_call_runs_comes_before_the_next_turn() {
    let scratch = Scratch::new();
    let (ready, go) = (scratch.pipe("ready"), scratch.pipe("go"));
    let model = ScriptedModel::new(vec![
        done("first answer"),
        shell("call_1", &held_command(&ready, &go)),
        done("Whole days."),
        done("ok"),
    ]);
    let mut session = Opened::new(&scratch, model.clone());
    session.send(Command::Message("first".to_owned())).await;
    session.prompt_end().await;
    session.send(long_message()).await;
    written(&ready).await;
    session.send(Command::Compact { keep: None }).await;
    release(&go);
    session.until(is_compacted).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let lines = session.close().await;

    let kinds = kinds(&lines);
    let at = |kind: &str| kinds.iter().position(|k| k == kind).unwrap();
    assert!(at("tool_call_finished") < at("compacted"));
    assert_eq!(model.requests().len(), 4);
}

#[tokio::test]
async fn a_compaction_asked_for_with_no_older_turn_does_nothing() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![done("first"), done("second"), done("third")]);
    let mut session = Opened::new(&scratch, model.clone());
    session.send(Command::Compact { keep: None }).await;
    for _ in 0..3 {
        session.send(long_message()).await;
        session.prompt_end().await;
    }
    let lines = session.close().await;
    assert!(!lines.iter().any(|line| is_compacted(&line.entry)));
}

#[tokio::test]
async fn a_compaction_asked_for_and_then_cancelled_comes_in_the_next_prompt() {
    let scratch = Scratch::new();
    let model = HeldModel {
        script: ScriptedModel::new(vec![
            done("first answer"),
            done("second answer"),
            done("Whole days."),
            done("fourth answer"),
        ]),
        permits: Arc::new(Semaphore::new(2)),
        called: Arc::new(Semaphore::new(0)),
    };
    let mut session = Opened::new(&scratch, model.clone());
    for prompt in [Command::Message("first prompt".to_owned()), long_message()] {
        session.send(prompt).await;
        session.prompt_end().await;
    }
    let keep = Some("the parser".to_owned());
    session.send(Command::Compact { keep }).await;
    session.send(Command::Message("third".to_owned())).await;
    // The third call is the one for the notes.
    let called = within_patience(model.called.acquire_many(3)).await;
    called.expect("the semaphore is never closed").forget();
    session.send(Command::Cancel).await;
    assert_eq!(session.prompt_end().await, EndReason::Cancelled);
    assert!(!session.lines.iter().any(|line| is_compacted(&line.entry)));

    model.permits.add_permits(2);
    session.send(Command::Message("fourth".to_owned())).await;
    session.until(is_compacted).await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let lines = session.close().await;
    let asked = lines.iter().filter_map(|line| match &line.entry {
        Entry::NotesWritten {
            text,
            asked_to_keep,
            ..
        } => Some((text.as_str(), asked_to_keep.as_deref())),
        _ => None,
    });
    let expected = [
        ("", Some("the parser")),
        ("Whole days.", Some("the parser")),
    ];
    assert_eq!(asked.collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn a_switch_while_nothing_runs_makes_a_command_that_can_t_be_read_ask() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![shell("call_1", "eval \"$WORDS\""), done("stopped")]);
    let began = SessionSetup {
        when_asked: WhenAsked::Refuse,
        sandbox: SandboxSetting::Outside,
        ..setup(&scratch)
    };
    let mut session = Opened {
        handle: open(began, model, None).expect("the session opens"),
        lines: Vec::new(),
    };
    let change = SessionChange {
        when_asked: Some(WhenAsked::Ask),
        ..SessionChange::default()
    };
    session.send(Command::Change(change)).await;
    session
        .until(|entry| matches!(entry, Entry::SessionChanged(_)))
        .await;
    session.send(Command::Message("run it".to_owned())).await;
    session
        .until(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    session
        .send(Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Refused,
        })
        .await;
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    let lines = session.close().await;
    let started = |line: &Line| matches!(line.entry, Entry::ToolCallStarted { .. });
    assert!(!lines.iter().any(started));
}

#[tokio::test]
async fn a_question_left_open_is_answered_by_whom_the_person_switched_to_before_going_on() {
    // The first program is not there, so only the second does something.
    let command = format!("terraform destroy; {COUNTED}");
    for (switched, runs) in [(None, 1), (Some(WhenAsked::Ask), 0)] {
        let scratch = Scratch::new();
        let refusing = SessionSetup {
            when_asked: WhenAsked::Refuse,
            ..setup(&scratch)
        };
        let model = ScriptedModel::new(vec![shell("call_1", &command), done("done")]);
        let mut first = Opened {
            handle: open(refusing, model, None).expect("the session opens"),
            lines: Vec::new(),
        };
        first.send(Command::Message("tidy up".to_owned())).await;
        first.prompt_end().await;
        first.close().await;
        let record = fs::read_to_string(scratch.record_path()).expect("the session has a record");
        let cut = text_through(&record, |entry| {
            matches!(entry, Entry::ApprovalRequested { .. })
        });
        fs::write(scratch.record_path(), &cut).unwrap();
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("it opens");
        let mut session = Opened {
            handle: reopen(
                stopped,
                resume_setup(WhenAsked::Allow),
                ScriptedModel::new(vec![done("done")]),
                None,
            )
            .expect("the session opens again"),
            lines: Vec::new(),
        };
        if switched.is_some() {
            let change = SessionChange {
                when_asked: switched,
                ..SessionChange::default()
            };
            session.send(Command::Change(change)).await;
        }
        session.send(Command::CarryOn).await;
        if switched.is_some() {
            session
                .send(Command::Decide {
                    call_id: "call_1".to_owned(),
                    decision: Decision::Refused,
                })
                .await;
        }
        assert_eq!(session.prompt_end().await, EndReason::Completed);
        session.close().await;
        assert_eq!(times_run(&scratch), runs, "{switched:?}");
    }
}
