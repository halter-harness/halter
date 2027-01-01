//! Runs whole sessions with a scripted model, a test clock and the real tools.

#[path = "session/advice.rs"]
mod advice;
#[path = "session/checking.rs"]
mod checking;
#[path = "session/compacting.rs"]
mod compacting;
#[path = "session/cut_off_replies.rs"]
mod cut_off_replies;
#[path = "session/helpers.rs"]
mod helpers;
#[path = "session/inspecting.rs"]
mod inspecting;
#[path = "session/unusable_replies.rs"]
mod unusable_replies;

use std::collections::HashSet;
use std::fs;
use std::future::{Future, pending};
use std::os::unix::process::CommandExt;
use std::panic::Location;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::changed_profile::{ChangedProfile, profile_now};
use halter_core::checkpoints::CheckpointsOff;
use halter_core::clock::{Clock, ManualClock};
use halter_core::context::{build_request, request_sha256};
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{EndReason, Entry, Guard, Line, ToolStatus};
use halter_core::guards::Guards;
use halter_core::limits::Limits;
use halter_core::manifest::{BuildInfo, ProfileDefaults};
use halter_core::model::{
    Block, DeltaSink, Effort, Message, ModelClient, ModelFailure, ModelProgress, ModelReply,
    ModelRequest, Provider, ProviderContent, StopReason, Usage,
};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::profile::{CompactionSettings, ContextSettings, Profile};
use halter_core::resume::{ResumeSetup, StoppedSession, resume};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, SessionError, SessionHandle, SessionSetup, start};
use halter_core::session_checkpoints::CheckpointSetup;
use halter_core::when_asked::WhenAsked;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde_json::json;

const SESSION: &str = "example-session";

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
api_key_env = "CARGO_PKG_NAME"
[price_usd_per_million_tokens]
input = 0.5
output = 2.0
cache_read = 0.05
cache_write = 0.6
"#;

const DATES: &str = "def days_between(start, end):\n    return end - start\n";

/// The made-up dates session, as the loop writes it, with the workspace's path as `WORKSPACE`.
const DATES_RECORD: &str = include_str!("fixtures/session_dates.jsonl");

/// A folder under the system's temporary folder, removed when the test ends. It holds the
/// workspace, with the made-up dates code in it, and the sessions folder.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-session-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(path.join("workspace/src")).expect("the temporary folder is writable");
        fs::write(path.join("workspace/src/dates.py"), DATES).expect("the workspace is writable");
        let path = path.canonicalize().expect("the folder was just made");
        Scratch(path)
    }

    fn workspace(&self) -> PathBuf {
        self.0.join("workspace")
    }

    fn sessions(&self) -> PathBuf {
        self.0.join("sessions")
    }

    fn record(&self) -> String {
        fs::read_to_string(self.sessions().join(SESSION).join("record.jsonl"))
            .expect("the session has a record")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn limits() -> Limits {
    Limits {
        max_turns: 150,
        max_seconds: 7200,
        max_cost_usd: None,
        wait_for_model_minutes: 0,
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

fn setup(scratch: &Scratch, limits: Limits, clock: &ManualClock) -> SessionSetup<ManualClock> {
    SessionSetup {
        refuses_unreadable: false,
        profile: Profile::from_toml(PROFILE).expect("the test profile is valid"),
        workspace: scratch.workspace(),
        limits,
        sessions_dir: scratch.sessions(),
        halter: BuildInfo {
            version: "0.0.1".to_owned(),
            commit: "2222222222222222222222222222222222222222".to_owned(),
            dirty: false,
        },
        session_id: SESSION.to_owned(),
        clock: clock.clone(),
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
        usage: Some(Usage {
            input_tokens: 1000,
            cache_read_tokens: 2000,
            cache_write_tokens: 300,
            output_tokens: 100,
        }),
        model: "example-model-1".to_owned(),
        backend: None,
    })
}

fn done(text: &str) -> Result<ModelReply, ModelFailure> {
    reply(StopReason::EndTurn, vec![say(text)])
}

fn say(text: &str) -> Block {
    Block::Text {
        text: text.to_owned(),
    }
}

fn call(id: &str, name: &str, input: serde_json::Value) -> Block {
    Block::ToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        input,
    }
}

fn shell(id: &str, command: &str) -> Block {
    call(id, "shell", json!({"command": command}))
}

/// A session under test, with what it has sent so far.
struct Running {
    handle: SessionHandle,
    events: Vec<Event>,
}

impl Running {
    fn start<M>(scratch: &Scratch, limits: Limits, clock: &ManualClock, model: M) -> Self
    where
        M: ModelClient + Send + Sync + 'static,
    {
        let handle = start(
            setup(scratch, limits, clock),
            "make the failing test in tests/test_dates.py pass".to_owned(),
            model,
            None,
        )
        .expect("the session starts");
        Running {
            handle,
            events: Vec::new(),
        }
    }

    /// Starts the session with clearing switched on, a window of 20,000 tokens and `settings`.
    fn start_clearing<M>(
        scratch: &Scratch,
        clock: &ManualClock,
        settings: ContextSettings,
        model: M,
    ) -> Self
    where
        M: ModelClient + Send + Sync + 'static,
    {
        let mut setup = setup(scratch, limits(), clock);
        setup.profile.model.window_tokens = Some(20_000);
        setup.profile.context = Some(settings);
        let handle = start(
            setup,
            "make the failing test in tests/test_dates.py pass".to_owned(),
            model,
            None,
        )
        .expect("the session starts");
        Running {
            handle,
            events: Vec::new(),
        }
    }

    /// Reads events until a recorded line matches, and returns it.
    #[track_caller]
    fn line_where<'a>(
        &'a mut self,
        wanted: impl Fn(&Entry) -> bool + 'a,
    ) -> impl Future<Output = Line> + 'a {
        let waited_at = Location::caller();
        within(PATIENCE, waited_at, async move {
            loop {
                let event = self.handle.events.recv().await.expect("the line comes");
                self.events.push(event.clone());
                if let Event::Recorded(line) = event
                    && wanted(&line.entry)
                {
                    return line;
                }
            }
        })
    }

    /// Reads every event until the stream closes, and returns why the prompt ended.
    #[track_caller]
    fn end(mut self) -> impl Future<Output = Ended> {
        let waited_at = Location::caller();
        async move {
            // Each event has the time to itself, since a slow machine takes long for a session that
            // starts many programs.
            while let Some(event) = within(PATIENCE, waited_at, self.handle.events.recv()).await {
                self.events.push(event);
            }
            let end = within(PATIENCE, waited_at, self.handle.finish())
                .await
                .expect("the session ends without an error");
            let lines = self
                .events
                .iter()
                .filter_map(|event| match event {
                    Event::Recorded(line) => Some(line.clone()),
                    Event::MessageDelta { .. }
                    | Event::ModelProgress(_)
                    | Event::ToolOutput { .. }
                    | Event::CheckpointProgress(_)
                    | Event::CheckpointStore(_)
                    | Event::WorkspaceCopy(_)
                    | Event::RewindPreview { .. }
                    | Event::RewindDifferences { .. }
                    | Event::Changes(_)
                    | Event::NotesDone
                    | Event::HelperProgress { .. }
                    | Event::InspectionDone(_)
                    | Event::RewindRefused { .. } => None,
                })
                .collect();
            Ended {
                end,
                events: self.events,
                lines,
            }
        }
    }
}

struct Ended {
    end: EndReason,
    events: Vec<Event>,
    lines: Vec<Line>,
}

impl Ended {
    fn entries(&self) -> Vec<&Entry> {
        self.lines.iter().map(|line| &line.entry).collect()
    }

    /// Each tool call's status and output, in the order they were written.
    fn results(&self) -> Vec<(String, ToolStatus, String)> {
        self.lines
            .iter()
            .filter_map(|line| match &line.entry {
                Entry::ToolCallFinished {
                    call_id,
                    status,
                    output,
                    ..
                } => Some((call_id.clone(), *status, output.clone())),
                _ => None,
            })
            .collect()
    }

    fn intents(&self) -> Vec<String> {
        self.lines
            .iter()
            .filter_map(|line| match &line.entry {
                Entry::ToolCallStarted { call_id, .. } => Some(call_id.clone()),
                _ => None,
            })
            .collect()
    }

    fn failures(&self) -> Vec<(u32, ModelFailure, Option<u64>)> {
        self.lines
            .iter()
            .filter_map(|line| match &line.entry {
                Entry::ModelCallFailed {
                    attempt,
                    failure,
                    retry_in_ms,
                    ..
                } => Some((*attempt, failure.clone(), *retry_in_ms)),
                _ => None,
            })
            .collect()
    }

    fn last_entry(&self) -> &Entry {
        &self.lines.last().expect("the session wrote lines").entry
    }
}

/// How long a test waits for the session to get somewhere before it fails. Real time is only
/// this bound; no result depends on it.
const PATIENCE: Duration = Duration::from_secs(3);

/// Fails the test instead of hanging it, naming the line that waited.
#[track_caller]
fn within_3_seconds<T>(work: impl Future<Output = T>) -> impl Future<Output = T> {
    within(PATIENCE, Location::caller(), work)
}

/// Waits for `work` for at most `bound`. On a hang it panics with the line that waited and the
/// processes the tests left alive, so a hang on a machine nobody can log in to shows where it
/// stopped.
async fn within<T>(
    bound: Duration,
    waited_at: &'static Location<'static>,
    work: impl Future<Output = T>,
) -> T {
    tokio::time::timeout(bound, work)
        .await
        .unwrap_or_else(|elapsed| {
            panic!(
                "the session should get past {waited_at} within {bound:?} ({elapsed})\n{}",
                processes_left()
            )
        })
}

/// The `ps` columns of a hang report, ahead of the command. macOS `ps` cannot show the signals
/// a process ignores, so there it shows only the ones it blocks.
#[cfg(target_os = "linux")]
const REPORT_COLUMNS: &str = "pid=,ppid=,pgid=,stat=,sigignore=,sigmask=,command=";
#[cfg(not(target_os = "linux"))]
const REPORT_COLUMNS: &str = "pid=,ppid=,pgid=,stat=,sigmask=,command=";

/// What a hang leaves behind: the processes `ps` lists, how a child of this binary finds
/// SIGTERM, and the open files of each `sleep 30` listed, since a sleep that outlives its stop
/// holds the pipes its command had.
fn processes_left() -> String {
    let rows = match report_rows() {
        Ok(rows) => rows,
        Err(problem) => return problem,
    };
    let left = rows_left(&rows);
    let me = std::process::id();
    let mut report = format!(
        "this test binary: {}",
        rows.iter()
            .find(|row| row.pid == me)
            .map_or("not listed by ps", |row| row.line.as_str())
    );
    for row in &left {
        report.push('\n');
        report.push_str(&row.line);
    }
    report.push_str("\nSIGTERM in a child of this binary: ");
    report.push_str(&sigterm_in_a_child());
    for row in left.iter().filter(|row| row.command == "sleep 30") {
        report.push_str("\nopen files of ");
        report.push_str(&row.pid.to_string());
        report.push_str(":\n");
        report.push_str(&open_files(row.pid));
    }
    report
}

/// One process in a hang report.
struct ReportRow {
    pid: u32,
    parent: u32,
    group: u32,
    command: String,
    line: String,
}

/// Every process on the machine, as `ps` shows it with `REPORT_COLUMNS`.
fn report_rows() -> Result<Vec<ReportRow>, String> {
    // Never cut a line to the width of a terminal, which hides a watchdog's group.
    let listed = run_for_report("ps", &["-A", "-ww", "-o", REPORT_COLUMNS])?;
    let before_command = REPORT_COLUMNS.split(',').count() - 1;
    Ok(listed
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            Some(ReportRow {
                pid: fields.first()?.parse().ok()?,
                parent: fields.get(1)?.parse().ok()?,
                group: fields.get(2)?.parse().ok()?,
                command: fields.get(before_command..)?.join(" "),
                line: line.trim().chars().take(300).collect(),
            })
        })
        .collect())
}

/// The rows a hang leaves: the processes this binary started and their children, any other
/// process in their groups or in a group a watchdog guards, and any `sleep 30` whose parent is
/// none of those, as when its own parent died and another process took it over.
fn rows_left(rows: &[ReportRow]) -> Vec<&ReportRow> {
    let me = std::process::id();
    let mut ours = HashSet::from([me]);
    loop {
        let known = ours.len();
        for row in rows {
            if ours.contains(&row.parent) {
                ours.insert(row.pid);
            }
        }
        if ours.len() == known {
            break;
        }
    }
    // A process whose parent has died keeps its group, and a watchdog names the group of a
    // command that may already be gone.
    let my_group = rows.iter().find(|row| row.pid == me).map(|row| row.group);
    let mut groups: HashSet<u32> = rows
        .iter()
        .filter(|row| ours.contains(&row.pid) && Some(row.group) != my_group)
        .map(|row| row.group)
        .collect();
    for row in rows.iter().filter(|row| ours.contains(&row.pid)) {
        if let Some(guarded) = row.command.split(" halter-watchdog ").nth(1)
            && let Some(Ok(group)) = guarded.split_whitespace().next().map(str::parse)
            && group != 0
            && Some(group) != my_group
        {
            groups.insert(group);
        }
    }
    let this_listing = format!("ps -A -ww -o {REPORT_COLUMNS}");
    rows.iter()
        .filter(|row| row.pid != me && row.command != this_listing)
        .filter(|row| {
            ours.contains(&row.pid)
                || groups.contains(&row.group)
                || (row.command == "sleep 30" && !ours.contains(&row.parent))
        })
        .collect()
}

/// Whether a child of this binary starts with SIGTERM at its default or ignored. A child
/// inherits an ignored signal, so a command that should stop on SIGTERM would not.
fn sigterm_in_a_child() -> String {
    run_for_report(
        "python3",
        &[
            "-c",
            "import signal as s; h = s.getsignal(s.SIGTERM); \
             print({s.SIG_IGN: 'ignored', s.SIG_DFL: 'default'}.get(h, h))",
        ],
    )
    .map_or_else(|problem| problem, |said| said.trim().to_owned())
}

/// The first 31 open files of a process, as `lsof` shows them.
fn open_files(pid: u32) -> String {
    // Without blocking on the kernel or warning, so a stale mount cannot stall the report.
    run_for_report(
        "lsof",
        &[
            "-b",
            "-w",
            "-n",
            "-P",
            "-a",
            "-p",
            &pid.to_string(),
            "-d",
            "0-30",
        ],
    )
    .map_or_else(|problem| problem, |files| files.trim_end().to_owned())
}

/// Runs a program for a hang report and returns what it printed, or what went wrong.
fn run_for_report(program: &str, args: &[&str]) -> Result<String, String> {
    match std::process::Command::new(program).args(args).output() {
        Ok(ran) if ran.status.success() => Ok(String::from_utf8_lossy(&ran.stdout).into_owned()),
        Ok(ran) => Err(format!(
            "{program} failed with {}: {}",
            ran.status,
            String::from_utf8_lossy(&ran.stderr).trim()
        )),
        Err(error) => Err(format!("{program} could not run: {error}")),
    }
}

async fn run(script: Vec<Result<ModelReply, ModelFailure>>, limits: Limits) -> (Ended, Scratch) {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(script);
    let ended = Running::start(&scratch, limits, &clock(), model)
        .end()
        .await;
    (ended, scratch)
}

fn dates_script() -> Vec<Result<ModelReply, ModelFailure>> {
    vec![
        reply(
            StopReason::ToolUse,
            vec![shell("call_1", "cat src/dates.py")],
        ),
        reply(
            StopReason::ToolUse,
            vec![
                say("days_between returns a timedelta, and the test wants whole days."),
                call(
                    "call_2",
                    "edit",
                    json!({
                        "path": "src/dates.py",
                        "old_text": "return end - start",
                        "new_text": "return (end - start).days"
                    }),
                ),
            ],
        ),
        reply(
            StopReason::ToolUse,
            vec![shell("call_3", "grep -c days src/dates.py; exit 3")],
        ),
        done("days_between now returns whole days."),
    ]
}

#[tokio::test]
async fn the_dates_session_writes_its_checked_in_record() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(dates_script());
    let ended = Running::start(&scratch, limits(), &clock(), model.clone())
        .end()
        .await;

    assert_eq!(ended.end, EndReason::Completed);
    let written = fs::read_to_string(scratch.workspace().join("src/dates.py")).unwrap();
    assert_eq!(
        written,
        "def days_between(start, end):\n    return (end - start).days\n"
    );
    let workspace = scratch.workspace().display().to_string();
    let record = scratch.record().replace(&workspace, "WORKSPACE");
    // A change to what the loop writes is meant to show up as a change to this file in review.
    if std::env::var_os("HALTER_BLESS").is_some() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/session_dates.jsonl");
        fs::write(path, &record).unwrap();
        return;
    }
    assert!(
        record == DATES_RECORD,
        "the record differs from tests/fixtures/session_dates.jsonl. If the change is meant, run \
         HALTER_BLESS=1 cargo test -p halter-core --test session and commit the new file.\n{record}"
    );
}

#[tokio::test]
async fn the_values_filled_into_the_profile_are_named_in_line_0() {
    let scratch = Scratch::new();
    let defaults = ProfileDefaults {
        catalog: "a made-up catalog".to_owned(),
        catalog_date: "2027-01-09".to_owned(),
        filled: vec!["model.window_tokens".to_owned()],
        download_failed: None,
    };
    let mut setup = setup(&scratch, limits(), &clock());
    setup.profile_defaults = Some(defaults.clone());
    let handle = start(
        setup,
        "say hello".to_owned(),
        ScriptedModel::new(vec![done("hello")]),
        None,
    )
    .expect("the session starts");
    let ended = Running {
        handle,
        events: Vec::new(),
    }
    .end()
    .await;

    let Entry::SessionStarted(manifest) = &ended.lines[0].entry else {
        panic!("line 0 is not the manifest: {:?}", ended.lines[0]);
    };
    assert_eq!(manifest.profile_defaults, Some(defaults));
    assert!(
        scratch
            .record()
            .lines()
            .next()
            .unwrap()
            .contains("a made-up catalog")
    );
}

#[tokio::test]
async fn every_recorded_event_is_the_line_on_disk() {
    let scratch = Scratch::new();
    let ended = Running::start(
        &scratch,
        limits(),
        &clock(),
        ScriptedModel::new(dates_script()),
    )
    .end()
    .await;

    let from_events: Vec<String> = ended
        .lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap())
        .collect();
    let on_disk: Vec<String> = scratch.record().lines().map(str::to_owned).collect();
    assert_eq!(from_events, on_disk);
}

#[tokio::test]
async fn each_turn_records_the_hash_of_the_request_the_model_got() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(dates_script());
    let ended = Running::start(&scratch, limits(), &clock(), model.clone())
        .end()
        .await;

    let recorded: Vec<String> = ended
        .lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::TurnStarted { request_sha256, .. } => Some(request_sha256.clone()),
            _ => None,
        })
        .collect();
    let sent: Vec<String> = model.requests().iter().map(request_sha256).collect();
    assert_eq!(recorded, sent);
    assert_eq!(sent.len(), 4);
    // The request is rebuilt from the record alone, so a resume sends the same bytes.
    for (index, line) in ended.lines.iter().enumerate() {
        if let Entry::TurnStarted {
            request_sha256: recorded,
            ..
        } = &line.entry
        {
            let rebuilt = build_request(&ended.lines[..index]).unwrap();
            assert_eq!(&request_sha256(&rebuilt), recorded);
        }
    }
}

/// Says how far it is, twice before the session can look, and then replies.
struct ReportingModel;

impl ModelClient for ReportingModel {
    async fn call(
        &self,
        _request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        deltas.report_progress(ModelProgress::Loading);
        tokio::task::yield_now().await;
        for read in [1, 2] {
            deltas.report_progress(ModelProgress::Reading { read, tokens: 2 });
        }
        deltas.push("all done");
        tokio::task::yield_now().await;
        done("all done")
    }
}

#[tokio::test]
async fn the_newest_word_on_how_far_a_model_is_comes_before_its_text() {
    let scratch = Scratch::new();
    let running = Running::start(&scratch, limits(), &clock(), ReportingModel);
    let ended = running.end().await;
    let live: Vec<&Event> = ended
        .events
        .iter()
        .filter(|event| matches!(event, Event::ModelProgress(_) | Event::MessageDelta { .. }))
        .collect();
    assert_eq!(
        live,
        [
            &Event::ModelProgress(ModelProgress::Loading),
            &Event::ModelProgress(ModelProgress::Reading { read: 2, tokens: 2 }),
            &Event::MessageDelta {
                turn: 1,
                attempt: 1,
                text: "all done".to_owned(),
            },
        ]
    );
}

#[tokio::test]
async fn text_arrives_before_the_reply_it_belongs_to() {
    let (ended, _scratch) = run(vec![done("all done")], limits()).await;

    let delta = ended
        .events
        .iter()
        .position(|event| {
            *event
                == Event::MessageDelta {
                    turn: 1,
                    attempt: 1,
                    text: "all done".to_owned(),
                }
        })
        .expect("the text was passed on");
    let reply = ended
        .events
        .iter()
        .position(|event| {
            matches!(event, Event::Recorded(line)
                if matches!(line.entry, Entry::AssistantMessage { .. }))
        })
        .expect("the reply was recorded");
    assert!(delta < reply);
}

#[tokio::test]
async fn the_api_key_variable_is_hidden_from_commands() {
    let (ended, _scratch) = run(
        vec![
            reply(
                StopReason::ToolUse,
                vec![shell("call_1", "echo \"key=${CARGO_PKG_NAME-hidden}\"")],
            ),
            done("checked"),
        ],
        limits(),
    )
    .await;

    // Cargo sets CARGO_PKG_NAME for every test, so the variable is there to hide.
    assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
    assert!(ended.results()[0].2.contains("key=hidden"));
}

#[tokio::test]
async fn the_turn_cap_ends_the_prompt_after_its_last_turn() {
    let capped = Limits {
        max_turns: 2,
        ..limits()
    };
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
        reply(StopReason::ToolUse, vec![shell("call_2", "true")]),
        done("never sent"),
    ];
    let (ended, _scratch) = run(script, capped).await;

    assert_eq!(ended.end, EndReason::TurnCap);
    assert_eq!(ended.intents(), ["call_1", "call_2"]);
}

#[tokio::test]
async fn the_cost_cap_ends_the_prompt_once_the_session_has_spent_it() {
    // Each reply costs 1,000 input tokens at $0.50, 100 output tokens at $2, 2,000 cached
    // tokens read at $0.05 and 300 written at $0.60 per million, which is $0.00098.
    let capped = Limits {
        max_cost_usd: Some(0.0019),
        wait_for_model_minutes: 0,
        ..limits()
    };
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
        reply(StopReason::ToolUse, vec![shell("call_2", "true")]),
        done("never sent"),
    ];
    let (ended, _scratch) = run(script, capped).await;

    assert_eq!(ended.end, EndReason::CostCap);
    let Entry::PromptEnded {
        prompt_totals,
        session_totals,
        ..
    } = ended.last_entry()
    else {
        panic!("the last line is prompt_ended");
    };
    assert_eq!(prompt_totals.turns, 2);
    assert_eq!(
        prompt_totals.usage,
        Usage {
            input_tokens: 2000,
            cache_read_tokens: 4000,
            cache_write_tokens: 600,
            output_tokens: 200,
        }
    );
    let cost = prompt_totals.cost_usd.expect("the profile has prices");
    assert!((cost - 0.001_96).abs() < 1e-12, "cost {cost}");
    assert_eq!(session_totals, prompt_totals);
}

#[tokio::test]
async fn a_reply_refused_or_out_of_room_ends_the_prompt_and_runs_none_of_its_calls() {
    for (stop, end) in [
        (StopReason::Refused, EndReason::Refused),
        (
            StopReason::ContextFull,
            EndReason::ContextFull { largest: None },
        ),
    ] {
        let script = vec![reply(stop, vec![shell("call_1", "touch ran")])];
        let (ended, scratch) = run(script, limits()).await;

        assert_eq!(ended.end, end);
        assert_eq!(ended.results().len(), 0);
        assert!(!scratch.workspace().join("ran").exists());
    }
}

#[tokio::test]
async fn calls_that_fit_no_tool_are_rejected_and_the_prompt_goes_on() {
    let script = vec![
        reply(
            StopReason::ToolUse,
            vec![
                call("call_1", "browse", json!({"url": "http://example.com"})),
                call(
                    "call_2",
                    "shell",
                    json!({"command": "touch ran", "cwd": "/"}),
                ),
                call(
                    "call_3",
                    "shell",
                    json!({"command": "touch ran", "timeout_seconds": 0}),
                ),
                call(
                    "call_4",
                    "shell",
                    json!({"command": "touch ran", "timeout_seconds": 3601}),
                ),
                Block::MalformedToolCall {
                    id: "call_5".to_owned(),
                    name: "shell".to_owned(),
                    arguments: "{\"command\": \"touch ran\"".to_owned(),
                    error: "EOF while parsing an object".to_owned(),
                },
                call("call_6", "edit", json!({"path": "src/dates.py"})),
            ],
        ),
        done("understood"),
    ];
    let scratch = Scratch::new();
    let model = ScriptedModel::new(script);
    let ended = Running::start(&scratch, limits(), &clock(), model.clone())
        .end()
        .await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(ended.intents().len(), 0);
    assert!(!scratch.workspace().join("ran").exists());
    let results = ended.results();
    assert!(
        results
            .iter()
            .all(|(_, status, _)| *status == ToolStatus::Rejected)
    );
    let outputs: Vec<&str> = results
        .iter()
        .map(|(_, _, output)| output.as_str())
        .collect();
    assert_eq!(
        outputs[0],
        "there is no tool named \"browse\"; the tools are shell and edit"
    );
    assert!(outputs[1].starts_with("the input does not fit the shell tool: unknown field `cwd`"));
    assert_eq!(outputs[2], "timeout_seconds must be from 1 to 3600");
    assert_eq!(outputs[3], "timeout_seconds must be from 1 to 3600");
    assert_eq!(
        outputs[4],
        "the input for shell is not valid JSON: EOF while parsing an object. \
         The input was: {\"command\": \"touch ran\""
    );
    assert!(outputs[5].starts_with("the input does not fit the edit tool: missing field"));
    // The model hears about every one of them, as errors.
    let Some(Message::ToolResults { results }) = model.requests()[1].messages.last().cloned()
    else {
        panic!("the second request ends with the results");
    };
    assert_eq!(results.len(), 6);
    assert!(results.iter().all(|result| result.is_error));
}

#[tokio::test]
async fn no_tool_runs_a_call_whose_input_is_a_list() {
    let script = vec![
        reply(
            StopReason::ToolUse,
            vec![
                call("call_1", "shell", json!(["touch ran", 60, []])),
                call("call_2", "edit", json!(["ran", "", "text"])),
            ],
        ),
        done("understood"),
    ];
    let scratch = Scratch::new();
    let ended = Running::start(&scratch, limits(), &clock(), ScriptedModel::new(script))
        .end()
        .await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(ended.intents().len(), 0);
    assert!(!scratch.workspace().join("ran").exists());
    let results = ended.results();
    for ((_, status, output), name) in results.iter().zip(["shell", "edit"]) {
        assert_eq!(*status, ToolStatus::Rejected);
        assert_eq!(
            *output,
            format!("the input does not fit the {name} tool: it is not a JSON object")
        );
    }
    assert_eq!(results.len(), 2);
}

#[tokio::test]
async fn a_shell_call_may_set_its_own_time_limit() {
    let script = vec![
        reply(
            StopReason::ToolUse,
            vec![call(
                "call_1",
                "shell",
                json!({"command": "echo fits", "timeout_seconds": 3600}),
            )],
        ),
        done("ok"),
    ];
    let (ended, _scratch) = run(script, limits()).await;

    assert_eq!(ended.results()[0].1, ToolStatus::Completed);
}

#[tokio::test]
async fn an_edit_that_cannot_be_made_fails_without_an_intent_line() {
    let script = vec![
        reply(
            StopReason::ToolUse,
            vec![call(
                "call_1",
                "edit",
                json!({"path": "src/dates.py", "old_text": "return start", "new_text": "x"}),
            )],
        ),
        done("I see"),
    ];
    let (ended, scratch) = run(script, limits()).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(ended.intents().len(), 0);
    assert_eq!(
        ended.results(),
        [(
            "call_1".to_owned(),
            ToolStatus::Failed,
            "old_text was not found in src/dates.py".to_owned()
        )]
    );
    assert_eq!(
        fs::read_to_string(scratch.workspace().join("src/dates.py")).unwrap(),
        DATES
    );
}

#[tokio::test]
async fn an_edit_without_old_text_creates_the_file_under_any_common_field_names() {
    let write = json!({"file_path": "notes/new.md", "content": "one line\n"});
    let script = vec![
        reply(StopReason::ToolUse, vec![call("call_1", "edit", write)]),
        done("made it"),
    ];
    let (ended, scratch) = run(script, limits()).await;

    assert_eq!(ended.results()[0].1, ToolStatus::Completed);
    assert_eq!(
        fs::read_to_string(scratch.workspace().join("notes/new.md")).unwrap(),
        "one line\n"
    );
    let own = json!({"path": "notes/new.md", "old_text": "", "new_text": "one line\n"});
    assert!(
        ended.lines.iter().any(
            |line| matches!(&line.entry, Entry::ToolCallStarted { input, .. } if **input == own)
        )
    );
}

#[tokio::test]
async fn a_failed_call_is_tried_again_after_its_wait() {
    let scratch = Scratch::new();
    let clock = clock();
    let model = ScriptedModel::new(vec![Err(ModelFailure::Overloaded), done("done")]);
    let mut running = Running::start(&scratch, limits(), &clock, model.clone());

    let failed = running
        .line_where(|entry| matches!(entry, Entry::ModelCallFailed { .. }))
        .await;
    let Entry::ModelCallFailed {
        retry_in_ms: Some(wait),
        attempt: 1,
        ..
    } = failed.entry
    else {
        panic!("the first attempt failed and waits");
    };
    assert!((800..=1200).contains(&wait), "waited {wait} ms");
    within_3_seconds(clock.advance_through_sleep(Duration::from_millis(wait))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Completed);
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
    assert!(ended.events.contains(&Event::MessageDelta {
        turn: 1,
        attempt: 2,
        text: "done".to_owned()
    }));
}

#[tokio::test]
async fn a_failed_call_on_the_last_allowed_turn_is_still_tried_again() {
    let scratch = Scratch::new();
    let clock = clock();
    let one_turn = Limits {
        max_turns: 1,
        ..limits()
    };
    let model = ScriptedModel::new(vec![Err(ModelFailure::Overloaded), done("done")]);
    let mut running = Running::start(&scratch, one_turn, &clock, model.clone());

    let failed = running
        .line_where(|entry| matches!(entry, Entry::ModelCallFailed { .. }))
        .await;
    let Entry::ModelCallFailed {
        retry_in_ms: Some(wait),
        ..
    } = failed.entry
    else {
        panic!("the failed attempt waits to be tried again");
    };
    within_3_seconds(clock.advance_through_sleep(Duration::from_millis(wait))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(model.requests().len(), 2);
}

/// Runs a session whose model fails with these, and lets each wait it asks for pass.
async fn run_failing(failures: Vec<ModelFailure>, limits: Limits) -> (Ended, ScriptedModel) {
    let scratch = Scratch::new();
    let clock = clock();
    let model = ScriptedModel::new(failures.into_iter().map(Err).collect());
    let mut running = Running::start(&scratch, limits, &clock, model.clone());
    loop {
        let line = running
            .line_where(|entry| {
                matches!(
                    entry,
                    Entry::ModelCallFailed { .. } | Entry::PromptEnded { .. }
                )
            })
            .await;
        match line.entry {
            Entry::ModelCallFailed {
                retry_in_ms: Some(wait),
                ..
            } => within_3_seconds(clock.advance_through_sleep(Duration::from_millis(wait))).await,
            _ => break,
        }
    }
    (running.end().await, model)
}

#[tokio::test]
async fn the_attempts_run_out_after_five_with_doubling_waits() {
    let (ended, model) = run_failing(vec![ModelFailure::ServerError; 5], limits()).await;

    assert_eq!(
        ended.end,
        EndReason::ModelError {
            failure: ModelFailure::ServerError
        }
    );
    assert_eq!(model.requests().len(), 5);
    let waits: Vec<Option<u64>> = ended.failures().iter().map(|failure| failure.2).collect();
    assert_eq!(waits.len(), 5);
    for (wait, base) in waits.iter().zip([1000, 2000, 4000, 8000]) {
        let wait = wait.expect("attempts 1 to 4 wait");
        assert!(
            (base * 8 / 10..=base * 12 / 10).contains(&wait),
            "waited {wait} ms after a {base} ms base"
        );
    }
    assert_eq!(waits[4], None);
}

#[tokio::test]
async fn a_failure_no_retry_can_fix_ends_the_prompt_at_once() {
    for failure in [
        ModelFailure::QuotaExhausted,
        ModelFailure::AuthFailed,
        ModelFailure::ModelNotFound {
            message: "no such model".to_owned(),
        },
        ModelFailure::BadRequest {
            message: "unknown field".to_owned(),
        },
        ModelFailure::CertificateRejected {
            message: "unknown issuer".to_owned(),
        },
    ] {
        let (ended, model) = run_failing(vec![failure.clone()], limits()).await;

        assert_eq!(ended.end, EndReason::ModelError { failure });
        assert_eq!(model.requests().len(), 1);
        assert_eq!(ended.failures()[0].2, None);
    }
}

#[tokio::test]
async fn a_garbled_reply_is_tried_once_more() {
    let garbled = ModelFailure::BadReply {
        message: "no finish_reason".to_owned(),
    };
    let (ended, model) = run_failing(vec![garbled.clone(), garbled.clone()], limits()).await;

    assert_eq!(ended.end, EndReason::ModelError { failure: garbled });
    assert_eq!(model.requests().len(), 2);
}

#[tokio::test]
async fn a_request_too_long_for_the_model_ends_the_prompt_as_context_full() {
    let (ended, model) = run_failing(vec![ModelFailure::ContextTooLong], limits()).await;

    assert_eq!(ended.end, EndReason::ContextFull { largest: None });
    assert_eq!(model.requests().len(), 1);
}

#[tokio::test]
async fn a_rate_limit_waits_as_long_as_the_provider_asked() {
    let limited = ModelFailure::RateLimited {
        retry_after_ms: Some(30_000),
    };
    let (ended, _model) = run_failing(vec![limited, ModelFailure::QuotaExhausted], limits()).await;

    assert_eq!(ended.failures()[0].2, Some(30_000));
}

#[tokio::test]
async fn a_wait_that_would_outlast_the_prompts_time_is_not_started() {
    let short = Limits {
        max_seconds: 10,
        ..limits()
    };
    let limited = ModelFailure::RateLimited {
        retry_after_ms: Some(10_000),
    };
    let (ended, model) = run_failing(vec![limited], short).await;

    assert_eq!(ended.end, EndReason::TimeCap);
    assert_eq!(ended.failures()[0].2, None);
    assert_eq!(model.requests().len(), 1);
}

#[tokio::test]
async fn time_the_machine_slept_counts_against_no_limit() {
    let scratch = Scratch::new();
    let clock = clock();
    let ready = NamedPipe::new(&scratch, "ready");
    let model = ScriptedModel::new(vec![
        Err(ModelFailure::RateLimited {
            retry_after_ms: Some(1_000),
        }),
        reply(
            StopReason::ToolUse,
            vec![shell("call_1", &ready.then_sleep())],
        ),
        done("never sent"),
    ]);
    let short = Limits {
        max_seconds: 100,
        ..limits()
    };
    let mut running = Running::start(&scratch, short, &clock, model);

    running
        .line_where(|entry| matches!(entry, Entry::ModelCallFailed { .. }))
        .await;
    clock.advance_asleep(Duration::from_hours(8));
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(1))).await;
    ready.closed().await;
    // All of the prompt's time but the one second is left to the command.
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(99))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::TimeCap);
    assert_eq!(ended.results()[0].1, ToolStatus::TimedOut);
}

/// Lets each wait for the model pass, and gives the waits in milliseconds. The machine sleeps for
/// 8 hours in the middle of the seventh.
async fn wait_for_the_model(running: &mut Running, clock: &ManualClock) -> Vec<u64> {
    let mut waits = Vec::new();
    loop {
        let line = running
            .line_where(|entry| {
                matches!(
                    entry,
                    Entry::ModelCallFailed { .. }
                        | Entry::AssistantMessage { .. }
                        | Entry::PromptEnded { .. }
                )
            })
            .await;
        let Entry::ModelCallFailed {
            retry_in_ms: Some(wait),
            ..
        } = line.entry
        else {
            return waits;
        };
        waits.push(wait);
        if waits.len() == 7 {
            clock.advance_asleep(Duration::from_hours(8));
        }
        within_3_seconds(clock.advance_through_sleep(Duration::from_millis(wait))).await;
    }
}

fn waits_an_hour() -> Limits {
    Limits {
        wait_for_model_minutes: 60,
        ..limits()
    }
}

#[tokio::test]
async fn a_prompt_goes_on_after_an_outage_of_40_minutes_and_a_sleep_of_8_hours() {
    let scratch = Scratch::new();
    let clock = clock();
    let kinds = [
        ModelFailure::ConnectionLost,
        ModelFailure::ServerError,
        ModelFailure::Overloaded,
        ModelFailure::Stalled,
    ];
    let outage = kinds.into_iter().cycle().take(17).map(Err);
    let model = ScriptedModel::new(outage.chain([done("done")]).collect());
    let mut running = Running::start(&scratch, waits_an_hour(), &clock, model.clone());

    let waits = wait_for_the_model(&mut running, &clock).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(model.requests().len(), 18);
    let waited: u64 = waits.iter().sum();
    assert!(waited >= 40 * 60_000, "waited only {waited} ms");
    assert!(waits.iter().all(|wait| *wait <= 5 * 60_000), "{waits:?}");
}

#[tokio::test]
async fn an_outage_past_the_wait_ends_the_prompt_with_the_models_failure() {
    let scratch = Scratch::new();
    let clock = clock();
    let model = ScriptedModel::new(vec![Err(ModelFailure::ServerError); 100]);
    let mut running = Running::start(&scratch, waits_an_hour(), &clock, model);

    let waits = wait_for_the_model(&mut running, &clock).await;
    let ended = running.end().await;

    let failure = ModelFailure::ServerError;
    assert_eq!(ended.end, EndReason::ModelError { failure });
    // The hour starts once the fifth attempt has failed, and the last try comes at its end.
    let after_the_fifth: u64 = waits[4..].iter().sum();
    assert_eq!(after_the_fifth, 60 * 60_000);
}

#[tokio::test]
async fn a_wait_for_the_model_ends_with_the_prompts_time() {
    let scratch = Scratch::new();
    let clock = clock();
    let model = ScriptedModel::new(vec![Err(ModelFailure::ServerError); 100]);
    let ten_minutes = Limits {
        max_seconds: 600,
        ..waits_an_hour()
    };
    let mut running = Running::start(&scratch, ten_minutes, &clock, model);

    let waits = wait_for_the_model(&mut running, &clock).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::TimeCap);
    assert!(waits.iter().sum::<u64>() < 600_000, "{waits:?}");
}

/// A named pipe a command writes to, so a test can tell when the command got somewhere.
struct NamedPipe(PathBuf);

impl NamedPipe {
    fn new(scratch: &Scratch, name: &str) -> NamedPipe {
        let path = scratch.0.join(name);
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo is installed");
        assert!(made.success());
        NamedPipe(path)
    }

    /// A command that writes to the pipe, then sleeps far longer than any test runs.
    ///
    /// The sleep takes over bash's own process, so nothing forks while a stop comes. On macOS a
    /// signal sent to a group can miss a child forked at that moment, and the child then holds
    /// the output open until the forced stop, which these tests' clock never reaches.
    fn then_sleep(&self) -> String {
        format!("echo > '{}'; exec sleep 30", self.0.display())
    }

    /// Resolves once something has written to the pipe and closed it.
    ///
    /// Opening a named pipe blocks until a writer comes, so a plain thread waits for it. If no
    /// writer ever comes, the thread is left waiting and the test fails on its time bound.
    /// The thread starts at once, so the pipe has its reader before the future is awaited.
    #[track_caller]
    fn closed(&self) -> impl Future<Output = ()> + use<> {
        let waited_at = Location::caller();
        let (closed, wait) = tokio::sync::oneshot::channel();
        let path = self.0.clone();
        std::thread::spawn(move || {
            fs::read(path).expect("the named pipe can be read");
            // The test may have ended already, and then nobody is waiting.
            let _ = closed.send(());
        });
        async move {
            within(PATIENCE, waited_at, wait)
                .await
                .expect("the thread reading the pipe sends once it is closed");
        }
    }
}

/// A reply whose first call sleeps once it has written to `ready`, followed by two more calls.
fn sleeper_and_two_more(ready: &NamedPipe) -> Result<ModelReply, ModelFailure> {
    reply(
        StopReason::ToolUse,
        vec![
            shell("call_1", &ready.then_sleep()),
            shell("call_2", "touch ran"),
            call(
                "call_3",
                "edit",
                json!({"path": "new.txt", "old_text": "", "new_text": "x"}),
            ),
        ],
    )
}

#[tokio::test]
async fn a_cancel_stops_the_command_and_closes_the_calls_after_it() {
    let scratch = Scratch::new();
    let ready = NamedPipe::new(&scratch, "ready");
    let model = ScriptedModel::new(vec![sleeper_and_two_more(&ready), done("never sent")]);
    let running = Running::start(&scratch, limits(), &clock(), model.clone());

    ready.closed().await;
    running.handle.commands.send(Command::Cancel).await.unwrap();
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Cancelled);
    assert_eq!(ended.intents(), ["call_1"]);
    let statuses: Vec<ToolStatus> = ended.results().iter().map(|result| result.1).collect();
    assert_eq!(
        statuses,
        [
            ToolStatus::Cancelled,
            ToolStatus::NotRun,
            ToolStatus::NotRun
        ]
    );
    assert!(!scratch.workspace().join("ran").exists());
    assert!(!scratch.workspace().join("new.txt").exists());
    assert_eq!(model.requests().len(), 1);
}

#[tokio::test]
async fn the_prompts_time_running_out_stops_the_command_and_closes_the_calls_after_it() {
    let scratch = Scratch::new();
    let clock = clock();
    let ready = NamedPipe::new(&scratch, "ready");
    let model = ScriptedModel::new(vec![sleeper_and_two_more(&ready), done("never sent")]);
    let short = Limits {
        max_seconds: 5,
        ..limits()
    };
    let running = Running::start(&scratch, short, &clock, model);

    ready.closed().await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(5))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::TimeCap);
    let statuses: Vec<ToolStatus> = ended.results().iter().map(|result| result.1).collect();
    assert_eq!(
        statuses,
        [ToolStatus::TimedOut, ToolStatus::NotRun, ToolStatus::NotRun]
    );
    assert!(!scratch.workspace().join("ran").exists());
}

#[tokio::test]
async fn a_commands_own_time_limit_does_not_end_the_prompt() {
    let scratch = Scratch::new();
    let clock = clock();
    let ready = NamedPipe::new(&scratch, "ready");
    let model = ScriptedModel::new(vec![
        reply(
            StopReason::ToolUse,
            vec![
                call(
                    "call_1",
                    "shell",
                    json!({"command": ready.then_sleep(), "timeout_seconds": 1}),
                ),
                shell("call_2", "touch ran"),
            ],
        ),
        done("the command was too slow"),
    ]);
    let running = Running::start(&scratch, limits(), &clock, model);

    ready.closed().await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(1))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Completed);
    let statuses: Vec<ToolStatus> = ended.results().iter().map(|result| result.1).collect();
    assert_eq!(statuses, [ToolStatus::TimedOut, ToolStatus::Completed]);
    assert!(scratch.workspace().join("ran").exists());
}

/// A model that never answers.
struct SilentModel;

impl ModelClient for SilentModel {
    fn call(
        &self,
        _request: &ModelRequest,
        _deltas: &DeltaSink,
    ) -> impl Future<Output = Result<ModelReply, ModelFailure>> + Send {
        pending()
    }
}

#[tokio::test]
async fn a_cancel_drops_the_model_call() {
    let scratch = Scratch::new();
    let mut running = Running::start(&scratch, limits(), &clock(), SilentModel);

    running
        .line_where(|entry| matches!(entry, Entry::TurnStarted { .. }))
        .await;
    running.handle.commands.send(Command::Cancel).await.unwrap();
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Cancelled);
    assert!(
        !ended
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::AssistantMessage { .. }))
    );
}

/// Made-up counts a call reports before it fails or is stopped. At the test prices they cost
/// $0.0007: 1,000 input tokens at $0.50 and 100 output tokens at $2 per million.
const BILLED: Usage = Usage {
    input_tokens: 1000,
    cache_read_tokens: 0,
    cache_write_tokens: 0,
    output_tokens: 100,
};

/// A model that reports some tokens on every call and then fails with `failure`, or never
/// answers when there is none.
struct BilledModel {
    failure: Option<ModelFailure>,
}

impl ModelClient for BilledModel {
    async fn call(
        &self,
        _request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        deltas.report_usage(BILLED);
        match &self.failure {
            Some(failure) => Err(failure.clone()),
            None => pending().await,
        }
    }
}

fn assert_billed_once(ended: &Ended) {
    let Entry::PromptEnded {
        prompt_totals,
        session_totals,
        ..
    } = ended.last_entry()
    else {
        panic!("the last line is prompt_ended");
    };
    assert_eq!(session_totals, prompt_totals);
    assert_eq!(prompt_totals.turns, 0);
    assert_eq!(prompt_totals.usage, BILLED);
    let cost = prompt_totals.cost_usd.expect("the profile has prices");
    assert!((cost - 0.0007).abs() < 1e-12, "cost {cost}");
}

#[tokio::test]
async fn the_tokens_of_a_failed_attempt_are_recorded_and_counted() {
    let scratch = Scratch::new();
    let model = BilledModel {
        failure: Some(ModelFailure::AuthFailed),
    };
    let ended = Running::start(&scratch, limits(), &clock(), model)
        .end()
        .await;

    let failed = ended
        .entries()
        .into_iter()
        .find_map(|entry| match entry {
            Entry::ModelCallFailed {
                usage, cost_usd, ..
            } => Some((*usage, *cost_usd)),
            _ => None,
        })
        .expect("the attempt failed");
    assert_eq!(failed.0, Some(BILLED));
    assert!(failed.1.is_some_and(|cost| (cost - 0.0007).abs() < 1e-12));
    assert_billed_once(&ended);
}

/// A model whose every call takes two minutes, the first from 09:00 to 09:02 on a Sunday.
struct TwoMinutes {
    script: ScriptedModel,
    clock: ManualClock,
}

impl ModelClient for TwoMinutes {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        deltas.report_usage(BILLED);
        self.clock.advance(Duration::from_mins(2));
        self.script.call(request, deltas).await
    }
}

/// The example profile with ten times the prices on a Sunday from `from` to `to`.
fn with_a_peak(from: &str, to: &str) -> Profile {
    let peak = format!(
        "peak_hours = [{{ days = [\"sun\"], from = \"{from}\", to = \"{to}\", factor = 10 }}]\n"
    );
    Profile::from_toml(&format!("{PROFILE}{peak}")).expect("the test profile is valid")
}

#[tokio::test]
async fn a_call_that_starts_or_ends_in_peak_hours_costs_their_price() {
    // What the reply and the failed attempt cost outside of peak hours.
    let (of_a_reply, of_a_failure) = (0.000_98, 0.0007);
    for (from, to, factor) in [
        ("08:00", "09:01", 10.0),
        ("09:01", "10:00", 10.0),
        ("08:00", "09:00", 1.0),
        ("09:03", "10:00", 1.0),
    ] {
        for (answer, usual) in [
            (done("It passes now."), of_a_reply),
            (Err(ModelFailure::AuthFailed), of_a_failure),
        ] {
            let scratch = Scratch::new();
            let clock = clock();
            let mut setup = setup(&scratch, limits(), &clock);
            setup.profile = with_a_peak(from, to);
            let script = ScriptedModel::new(vec![answer]);
            let model = TwoMinutes { script, clock };
            let handle = start(setup, "fix the dates".to_owned(), model, None).unwrap();
            let ended = Running {
                handle,
                events: Vec::new(),
            }
            .end()
            .await;
            let cost = session_cost(&ended).unwrap();
            assert!(
                (cost - usual * factor).abs() < 1e-12,
                "{cost} for {from} to {to}"
            );
        }
    }
}

#[tokio::test]
async fn a_failed_attempt_that_uses_up_the_cost_cap_is_not_tried_again() {
    let scratch = Scratch::new();
    let capped = Limits {
        max_cost_usd: Some(0.0005),
        wait_for_model_minutes: 0,
        ..limits()
    };
    let model = BilledModel {
        failure: Some(ModelFailure::ConnectionLost),
    };
    let ended = Running::start(&scratch, capped, &clock(), model)
        .end()
        .await;

    assert_eq!(ended.end, EndReason::CostCap);
    assert_eq!(ended.failures(), [(1, ModelFailure::ConnectionLost, None)]);
    assert_billed_once(&ended);
}

#[tokio::test]
async fn the_tokens_of_a_call_stopped_by_a_cancel_are_recorded_and_counted() {
    let scratch = Scratch::new();
    let mut running = Running::start(&scratch, limits(), &clock(), BilledModel { failure: None });

    running
        .line_where(|entry| matches!(entry, Entry::TurnStarted { .. }))
        .await;
    running.handle.commands.send(Command::Cancel).await.unwrap();
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Cancelled);
    assert!(ended.entries().iter().any(|entry| matches!(
        entry,
        Entry::ModelCallStopped {
            turn: 1,
            attempt: 1,
            usage: Some(BILLED),
            ..
        }
    )));
    assert_billed_once(&ended);
}

#[tokio::test]
async fn the_tokens_of_a_call_stopped_by_the_time_cap_are_recorded_and_counted() {
    let scratch = Scratch::new();
    let clock = clock();
    let short = Limits {
        max_seconds: 5,
        ..limits()
    };
    let mut running = Running::start(&scratch, short, &clock, BilledModel { failure: None });

    running
        .line_where(|entry| matches!(entry, Entry::TurnStarted { .. }))
        .await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(5))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::TimeCap);
    assert!(ended.entries().iter().any(|entry| matches!(
        entry,
        Entry::ModelCallStopped {
            usage: Some(BILLED),
            ..
        }
    )));
    assert_billed_once(&ended);
}

#[tokio::test]
async fn a_call_stopped_before_any_tokens_is_recorded_with_none() {
    let scratch = Scratch::new();
    let mut running = Running::start(&scratch, limits(), &clock(), SilentModel);

    running
        .line_where(|entry| matches!(entry, Entry::TurnStarted { .. }))
        .await;
    running.handle.commands.send(Command::Cancel).await.unwrap();
    let ended = running.end().await;

    assert!(ended.entries().iter().any(|entry| matches!(
        entry,
        Entry::ModelCallStopped {
            usage: None,
            cost_usd: None,
            ..
        }
    )));
}

fn unreported(result: Result<ModelReply, ModelFailure>) -> Result<ModelReply, ModelFailure> {
    result.map(|reply| ModelReply {
        usage: None,
        ..reply
    })
}

#[tokio::test]
async fn a_reply_with_no_token_counts_has_no_cost_and_the_prompt_goes_on_without_a_cost_cap() {
    let script = vec![
        unreported(reply(StopReason::ToolUse, vec![shell("call_1", "true")])),
        done("done"),
    ];
    let (ended, _scratch) = run(script, limits()).await;

    assert_eq!(ended.end, EndReason::Completed);
    let replies: Vec<(Option<Usage>, Option<f64>)> = ended
        .entries()
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::AssistantMessage {
                usage, cost_usd, ..
            } => Some((*usage, *cost_usd)),
            _ => None,
        })
        .collect();
    assert_eq!(replies[0], (None, None));
    assert!(replies[1].1.is_some());
    let Entry::PromptEnded { prompt_totals, .. } = ended.last_entry() else {
        panic!("the last line is prompt_ended");
    };
    assert_eq!(prompt_totals.turns, 2);
    assert_eq!(prompt_totals.cost_usd, None);
}

#[tokio::test]
async fn with_a_cost_cap_a_reply_with_no_token_counts_ends_the_prompt_after_its_calls() {
    let capped = Limits {
        max_cost_usd: Some(10.0),
        wait_for_model_minutes: 0,
        ..limits()
    };
    let script = vec![
        unreported(reply(StopReason::ToolUse, vec![shell("call_1", "true")])),
        done("never sent"),
    ];
    let (ended, _scratch) = run(script, capped).await;

    assert_eq!(ended.end, EndReason::CostUnknown);
    let statuses: Vec<ToolStatus> = ended.results().iter().map(|result| result.1).collect();
    assert_eq!(statuses, [ToolStatus::Completed]);
}

#[tokio::test]
async fn a_cancel_during_a_wait_ends_the_prompt() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![Err(ModelFailure::Overloaded), done("never sent")]);
    let mut running = Running::start(&scratch, limits(), &clock(), model.clone());

    running
        .line_where(|entry| matches!(entry, Entry::ModelCallFailed { .. }))
        .await;
    running.handle.commands.send(Command::Cancel).await.unwrap();
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Cancelled);
    assert_eq!(model.requests().len(), 1);
}

#[tokio::test]
async fn the_prompt_goes_on_when_nobody_can_cancel_it() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
        done("done"),
    ]);
    let mut running = Running::start(&scratch, limits(), &clock(), model);
    let (closed, _) = tokio::sync::mpsc::channel(1);
    // Every sender of commands is gone once the handle's own is replaced and dropped.
    running.handle.commands = closed;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Completed);
}

#[tokio::test]
async fn a_workspace_that_is_not_a_folder_is_refused_before_anything_is_made() {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch, limits(), &clock());
    setup.workspace = scratch.workspace().join("src/dates.py");

    let refused = start(setup, "hello".to_owned(), ScriptedModel::new(vec![]), None);

    assert!(matches!(refused, Err(SessionError::Workspace { .. })));
    assert!(!scratch.sessions().exists());
}

#[tokio::test]
async fn a_command_whose_limit_ends_with_the_prompts_time_ends_the_prompt() {
    let scratch = Scratch::new();
    let clock = clock();
    let ready = NamedPipe::new(&scratch, "ready");
    let model = ScriptedModel::new(vec![
        reply(
            StopReason::ToolUse,
            vec![
                call(
                    "call_1",
                    "shell",
                    json!({"command": ready.then_sleep(), "timeout_seconds": 5}),
                ),
                shell("call_2", "touch ran"),
            ],
        ),
        done("never sent"),
    ]);
    let short = Limits {
        max_seconds: 5,
        ..limits()
    };
    let running = Running::start(&scratch, short, &clock, model);

    ready.closed().await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(5))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::TimeCap);
    assert_eq!(ended.results()[1].1, ToolStatus::NotRun);
    assert!(!scratch.workspace().join("ran").exists());
}

#[tokio::test]
async fn time_spent_waiting_to_retry_counts_against_the_prompts_time() {
    let scratch = Scratch::new();
    let clock = clock();
    let ready = NamedPipe::new(&scratch, "ready");
    let model = ScriptedModel::new(vec![
        Err(ModelFailure::RateLimited {
            retry_after_ms: Some(4_000),
        }),
        reply(
            StopReason::ToolUse,
            vec![shell("call_1", &ready.then_sleep())],
        ),
        done("never sent"),
    ]);
    let short = Limits {
        max_seconds: 10,
        ..limits()
    };
    let mut running = Running::start(&scratch, short, &clock, model);

    running
        .line_where(|entry| matches!(entry, Entry::ModelCallFailed { .. }))
        .await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(4))).await;
    ready.closed().await;
    // The command may run only for the 6 seconds the prompt has left.
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(6))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::TimeCap);
    assert_eq!(ended.results()[0].1, ToolStatus::TimedOut);
}

#[tokio::test]
async fn a_cancel_sent_while_the_client_lags_closes_the_calls_not_yet_run() {
    // Enough rejected calls to fill the event buffer, so the loop waits on the client part way
    // through the reply.
    let mut blocks: Vec<Block> = (0..80)
        .map(|index| call(&format!("call_{index}"), "browse", json!({})))
        .collect();
    blocks.push(shell("call_last", "touch ran"));
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, blocks), done("never")]);
    let running = Running::start(&scratch, limits(), &clock(), model);

    within_3_seconds(async {
        while running.handle.events.len() < running.handle.events.max_capacity() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    running.handle.commands.send(Command::Cancel).await.unwrap();
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Cancelled);
    let results = ended.results();
    assert_eq!(results.len(), 81);
    assert_eq!(results[80].1, ToolStatus::NotRun);
    assert!(!scratch.workspace().join("ran").exists());
}

#[tokio::test]
async fn dropping_the_session_stops_its_command() {
    let scratch = Scratch::new();
    let ready = NamedPipe::new(&scratch, "ready");
    let held = NamedPipe::new(&scratch, "held");
    // The command holds `held` open from before it writes to `ready` until it dies. Its sleep
    // takes over bash's process, as in `NamedPipe::then_sleep`.
    let command = format!(
        "{{ echo > '{}'; exec sleep 30; }} > '{}'",
        ready.0.display(),
        held.0.display()
    );
    let model = ScriptedModel::new(vec![reply(
        StopReason::ToolUse,
        vec![shell("call_1", &command)],
    )]);
    let running = Running::start(&scratch, limits(), &clock(), model);
    let sleep_ends = held.closed();

    ready.closed().await;
    drop(running);
    // The pipe closes only once the sleep that holds it is gone.
    sleep_ends.await;
}

/// A model whose call is a bug that panics.
struct PanickingModel;

impl ModelClient for PanickingModel {
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the panic has to happen inside the session's task, when the call is polled"
    )]
    async fn call(
        &self,
        _request: &ModelRequest,
        _deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        panic!("a bug in the model adapter")
    }
}

#[tokio::test]
#[should_panic(expected = "a bug in the model adapter")]
async fn a_panic_in_the_session_reaches_the_caller_of_finish() {
    let scratch = Scratch::new();
    let running = Running::start(&scratch, limits(), &clock(), PanickingModel);
    // The result does not matter: the panic comes back out of finish.
    let _ = running.handle.finish().await;
}

#[tokio::test]
async fn a_model_call_that_outlasts_the_prompts_time_ends_the_prompt() {
    let scratch = Scratch::new();
    let clock = clock();
    let short = Limits {
        max_seconds: 10,
        ..limits()
    };
    let mut running = Running::start(&scratch, short, &clock, SilentModel);

    running
        .line_where(|entry| matches!(entry, Entry::TurnStarted { .. }))
        .await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_secs(10))).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::TimeCap);
    assert!(
        !ended
            .entries()
            .iter()
            .any(|entry| matches!(entry, Entry::AssistantMessage { .. }))
    );
}

/// A scripted model whose every call takes this long on the test clock.
struct SlowModel {
    clock: ManualClock,
    takes: Duration,
    script: ScriptedModel,
}

impl ModelClient for SlowModel {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        self.clock.advance(self.takes);
        self.script.call(request, deltas).await
    }
}

#[tokio::test]
async fn calls_that_come_after_the_prompts_time_is_gone_do_not_run() {
    let scratch = Scratch::new();
    let clock = clock();
    let model = SlowModel {
        clock: clock.clone(),
        takes: Duration::from_secs(10),
        script: ScriptedModel::new(vec![reply(
            StopReason::ToolUse,
            vec![
                call(
                    "call_1",
                    "edit",
                    json!({"path": "new.txt", "old_text": "", "new_text": "x"}),
                ),
                shell("call_2", "touch ran"),
            ],
        )]),
    };
    let short = Limits {
        max_seconds: 10,
        ..limits()
    };
    let ended = Running::start(&scratch, short, &clock, model).end().await;

    assert_eq!(ended.end, EndReason::TimeCap);
    assert_eq!(ended.intents().len(), 0);
    let statuses: Vec<ToolStatus> = ended.results().iter().map(|result| result.1).collect();
    assert_eq!(statuses, [ToolStatus::NotRun, ToolStatus::NotRun]);
    assert!(!scratch.workspace().join("new.txt").exists());
    assert!(!scratch.workspace().join("ran").exists());
}

#[tokio::test]
async fn a_cap_of_zero_allows_no_turn() {
    for (limits, end) in [
        (
            Limits {
                max_turns: 0,
                ..limits()
            },
            EndReason::TurnCap,
        ),
        (
            Limits {
                max_cost_usd: Some(0.0),
                wait_for_model_minutes: 0,
                ..limits()
            },
            EndReason::CostCap,
        ),
        (
            Limits {
                max_seconds: 0,
                ..limits()
            },
            EndReason::TimeCap,
        ),
    ] {
        let scratch = Scratch::new();
        let model = ScriptedModel::new(vec![done("never sent")]);
        let ended = Running::start(&scratch, limits, &clock(), model.clone())
            .end()
            .await;

        assert_eq!(ended.end, end);
        assert_eq!(model.requests().len(), 0);
    }
}

#[tokio::test]
async fn a_wait_that_runs_out_names_its_line_and_the_processes_left() {
    let mut left_behind = KilledOnDrop(Vec::new());
    // A group whose first process has exited, leaving a sleep behind that only the group finds.
    let (guarded_group, guarded_sleep) = leave_behind("sleep 31");
    left_behind.0.push(guarded_group);
    // A stand-in for the watchdog that guards that group.
    let mut guard = std::process::Command::new("bash")
        .args(["-c", "sleep 30; true", "halter-watchdog"])
        .arg(guarded_group.to_string())
        .process_group(0)
        .spawn()
        .unwrap();
    left_behind.0.push(guard.id());
    // A sleep whose parent has gone and that no watchdog guards.
    let (stray_group, stray_sleep) = leave_behind("sleep 30");
    left_behind.0.push(stray_group);
    let waited_at = Location::caller();
    let hang = tokio::spawn(within(Duration::ZERO, waited_at, pending::<()>()));
    let message = hang.await.unwrap_err().into_panic();
    drop(left_behind);
    guard.wait().unwrap();

    let message = message.downcast::<String>().unwrap();
    assert!(message.contains(&format!("past {waited_at} ")), "{message}");
    let me = format!("{} ", std::process::id());
    let lines: Vec<&str> = message.lines().collect();
    assert!(
        lines
            .get(1)
            .is_some_and(|line| line.starts_with(&format!("this test binary: {me}"))),
        "{message}"
    );
    let rows: Vec<&str> = lines
        .iter()
        .skip(2)
        .take_while(|line| !line.starts_with("SIGTERM in a child"))
        .copied()
        .collect();
    let row_of = |pid: &str| {
        rows.iter()
            .find(|row| row.split_whitespace().next() == Some(pid))
            .unwrap_or_else(|| panic!("process {pid} is listed:\n{message}"))
    };
    assert!(
        row_of(&guard.id().to_string()).ends_with(&format!("halter-watchdog {guarded_group}")),
        "{message}"
    );
    assert!(row_of(&guarded_sleep).ends_with(" sleep 31"), "{message}");
    assert!(row_of(&stray_sleep).ends_with(" sleep 30"), "{message}");
    assert!(!rows.iter().any(|row| row.starts_with(&me)), "{message}");
    let signal_columns = REPORT_COLUMNS.split(',').count() - 5;
    // Ignored and blocked on Linux; macOS `ps` shows only blocked.
    assert_eq!(
        signal_columns,
        if cfg!(target_os = "linux") { 2 } else { 1 }
    );
    for row in &rows {
        let fields: Vec<&str> = row.split_whitespace().collect();
        assert!(
            fields[4..4 + signal_columns]
                .iter()
                .all(|set| set.chars().all(|c| c.is_ascii_hexdigit())),
            "{row}"
        );
    }
    let sigterm = lines
        .iter()
        .find_map(|line| line.strip_prefix("SIGTERM in a child of this binary: "))
        .unwrap_or_else(|| panic!("the report says how a child finds SIGTERM:\n{message}"));
    assert!(
        ["default", "ignored"].contains(&sigterm) || sigterm.starts_with("python3 "),
        "{message}"
    );
    let files = lines
        .iter()
        .position(|line| *line == format!("open files of {stray_sleep}:"))
        .unwrap_or_else(|| panic!("the stray sleep's open files are listed:\n{message}"));
    let first = lines.get(files + 1).copied().unwrap_or_default();
    assert!(
        first.starts_with("COMMAND") || first.starts_with("lsof "),
        "{message}"
    );
}

/// Process groups killed when it is dropped, so a failing test leaves nothing running.
struct KilledOnDrop(Vec<u32>);

impl Drop for KilledOnDrop {
    fn drop(&mut self) {
        for &group in &self.0 {
            let group = Pid::from_raw(i32::try_from(group).expect("process ids fit in an i32"));
            // A group that is already gone needs no kill.
            let _ = killpg(group, Signal::SIGKILL);
        }
    }
}

/// Starts `command` in a new group behind a bash that exits at once, and returns the group and
/// the left-behind process's id.
fn leave_behind(command: &str) -> (u32, String) {
    let leaver = std::process::Command::new("bash")
        .args(["-c", &format!("{command} >/dev/null 2>&1 & echo $!")])
        .stdout(std::process::Stdio::piped())
        .process_group(0)
        .spawn()
        .expect("bash is installed");
    let group = leaver.id();
    let printed = leaver.wait_with_output().expect("bash can be waited for");
    let left = String::from_utf8(printed.stdout).expect("a process id is plain text");
    (group, left.trim().to_owned())
}

#[tokio::test]
async fn the_backend_a_reply_names_is_kept_on_its_line_and_left_out_when_none() {
    let named = done("Done.").map(|reply| ModelReply {
        backend: Some("fp_example_1".to_owned()),
        ..reply
    });
    let (ended, _scratch) = run(vec![named], limits()).await;
    assert!(ended.entries().iter().any(|entry| matches!(
        entry,
        Entry::AssistantMessage { backend: Some(backend), .. } if backend == "fp_example_1"
    )));

    let (ended, _scratch) = run(vec![done("Done.")], limits()).await;
    let reply = ended
        .lines
        .iter()
        .find(|line| matches!(line.entry, Entry::AssistantMessage { .. }))
        .unwrap();
    assert!(!serde_json::to_string(reply).unwrap().contains("backend"));
}

#[tokio::test]
async fn a_long_output_is_saved_under_its_record_number_whatever_the_call_id() {
    let script = vec![
        reply(
            StopReason::ToolUse,
            vec![shell("../../escape", "seq 1 20000")],
        ),
        done("Done."),
    ];

    let (ended, scratch) = run(script, limits()).await;

    let started = ended
        .lines
        .iter()
        .find(|line| matches!(line.entry, Entry::ToolCallStarted { .. }))
        .unwrap();
    let saved_as = format!("outputs/{}.txt", started.seq);
    assert!(ended.entries().iter().any(|entry| matches!(
        entry,
        Entry::ToolCallFinished { output_file: Some(file), .. } if *file == saved_as
    )));
    let session = scratch.sessions().join(SESSION);
    let saved = fs::read_to_string(session.join(&saved_as)).unwrap();
    assert_eq!(saved.lines().count(), 20_000);
    assert!(!scratch.0.join("escape").exists());
}

/// Runs a session that clears with `settings`, and returns how it ended and the requests sent.
async fn run_clearing(
    settings: ContextSettings,
    script: Vec<Result<ModelReply, ModelFailure>>,
) -> (Ended, ScriptedModel) {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(script);
    let ended = Running::start_clearing(&scratch, &clock(), settings, model.clone())
        .end()
        .await;
    (ended, model)
}

/// Each `context_cleared` line's `through_seq`, and the call id of the result it names.
fn clears(ended: &Ended) -> Vec<(u64, String)> {
    ended
        .lines
        .iter()
        .filter_map(|line| match line.entry {
            Entry::ContextCleared { through_seq, .. } => Some(through_seq),
            _ => None,
        })
        .map(|through| {
            let named = ended
                .lines
                .iter()
                .find(|line| line.seq == through)
                .expect("the clear names a line of the record");
            let Entry::ToolCallFinished { call_id, .. } = &named.entry else {
                panic!("the clear names a result");
            };
            (through, call_id.clone())
        })
        .collect()
}

/// Whether each result in a request was cleared, by call id.
fn cleared_in(request: &ModelRequest) -> Vec<(String, bool)> {
    request
        .messages
        .iter()
        .filter_map(|message| match message {
            Message::ToolResults { results } => Some(results),
            _ => None,
        })
        .flatten()
        .map(|result| (result.call_id.clone(), result.cleared))
        .collect()
}

// Each scripted reply reports a request of 3,300 tokens and 100 of output, past 3,000.
#[tokio::test]
async fn past_the_threshold_old_results_are_cleared_before_the_turn_and_the_newest_kept() {
    let settings = ContextSettings {
        clear_at_tokens: 3_000,
        keep_results: 1,
        clear_at_least_tokens: 0,
    };
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "echo one")]),
        reply(StopReason::ToolUse, vec![shell("call_2", "echo two")]),
        reply(StopReason::ToolUse, vec![shell("call_3", "echo three")]),
        done("done"),
    ];
    let (ended, model) = run_clearing(settings, script).await;

    assert_eq!(ended.end, EndReason::Completed);
    let calls: Vec<String> = clears(&ended).into_iter().map(|(_, call)| call).collect();
    assert_eq!(calls, ["call_1", "call_2"]);
    let requests = model.requests();
    assert_eq!(cleared_in(&requests[1]), [("call_1".to_owned(), false)]);
    assert_eq!(
        cleared_in(&requests[2]),
        [("call_1".to_owned(), true), ("call_2".to_owned(), false)]
    );
    assert_eq!(
        cleared_in(&requests[3]),
        [
            ("call_1".to_owned(), true),
            ("call_2".to_owned(), true),
            ("call_3".to_owned(), false)
        ]
    );
    // Each clear comes right before the turn whose request it changes.
    for (through, _) in clears(&ended) {
        let at = ended
            .lines
            .iter()
            .position(|line| matches!(line.entry, Entry::ContextCleared { through_seq, .. } if through_seq == through))
            .unwrap();
        assert!(matches!(
            ended.lines[at + 1].entry,
            Entry::TurnStarted { .. }
        ));
    }
}

#[tokio::test]
async fn a_profile_without_a_context_table_clears_nothing() {
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "echo one")]),
        reply(StopReason::ToolUse, vec![shell("call_2", "echo two")]),
        done("done"),
    ];
    let (ended, _scratch) = run(script, limits()).await;

    assert_eq!(clears(&ended), Vec::<(u64, String)>::new());
}

/// Runs a session of one prompt whose profile clears nothing, changes it to one that clears with
/// `settings`, and gives it a second prompt.
async fn run_changed_to_clear(
    settings: ContextSettings,
    script: Vec<Result<ModelReply, ModelFailure>>,
) -> Ended {
    let change = |profile: &mut Profile| {
        assert_eq!(profile.context, None);
        profile.model.window_tokens = Some(20_000);
        profile.context = Some(settings);
    };
    run_changed(limits(), change, ScriptedModel::new(script)).await
}

/// Runs a session of one prompt, changes its profile with `change`, and gives it a second prompt
/// that `model` answers. Returns that one.
async fn run_changed<M>(limits: Limits, change: impl FnOnce(&mut Profile), model: M) -> Ended
where
    M: ModelClient + Send + Sync + 'static,
{
    let (_, scratch) = run(vec![done("done")], limits).await;
    let mut stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("it has stopped");
    let mut changed = stopped.manifest().profile.clone();
    change(&mut changed);
    let changed = ChangedProfile::new(changed, None);
    stopped
        .change_profile(&changed, clock().now())
        .expect("the change is written");
    assert_eq!(stopped.manifest().profile, changed.settings);
    assert_eq!(stopped.manifest().profile_sha256, changed.sha256);
    let handle = resume(
        stopped,
        resume_setup(limits),
        Some("go on".to_owned()),
        model,
        None,
    )
    .expect("the session goes on");
    let running = Running {
        handle,
        events: Vec::new(),
    };
    running.end().await
}

/// What `command` gives in a session whose model has this window and that is compacted from
/// `limit_tokens`: the text the model is shown, and the file with the whole output.
async fn shown_with(
    window: Option<u64>,
    limit_tokens: Option<u64>,
    command: &str,
) -> (String, Option<String>) {
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", command)]),
        done("ok"),
    ];
    let change = |profile: &mut Profile| {
        profile.model.window_tokens = window;
        profile.compaction = limit_tokens.map(|limit_tokens| CompactionSettings {
            on: true,
            limit_tokens: Some(limit_tokens),
        });
    };
    let ended = run_changed(limits(), change, ScriptedModel::new(script)).await;
    let finished = ended.entries().into_iter().find_map(|entry| match entry {
        Entry::ToolCallFinished {
            output,
            output_file,
            ..
        } => Some((output.clone(), output_file.clone())),
        _ => None,
    });
    finished.expect("the command ran")
}

/// `shown` as it must be for `seq 1 20000` with the first and the last `kept` bytes in it.
#[track_caller]
fn assert_kept(shown: &str, kept: usize) {
    let numbers: Vec<String> = (1..=20_000).map(|number| format!("{number}\n")).collect();
    let whole = numbers.concat();
    let left_out = whole.len() - 2 * kept;
    let start = format!(
        "exit code 0\n{}\n[{left_out} bytes left out.",
        &whole[..kept]
    );
    assert!(shown.starts_with(&start), "{}", &shown[..100]);
    let end = format!(".txt]\n{}", &whole[whole.len() - kept..]);
    assert!(shown.ends_with(&end), "{kept}");
}

#[tokio::test]
async fn a_long_output_shows_twice_as_much_where_the_conversation_can_grow() {
    // A reply can take 64,000 tokens of the window.
    for (window, limit_tokens, kept) in [
        (None, None, 8192),
        (Some(191_999), None, 8192),
        (Some(192_000), None, 16_384),
        (Some(1_000_000), Some(127_999), 8192),
        (Some(1_000_000), Some(128_000), 16_384),
    ] {
        let (shown, _) = shown_with(window, limit_tokens, "seq 1 20000").await;
        assert_kept(&shown, kept);
    }
}

#[tokio::test]
async fn a_key_in_the_middle_of_32_kb_is_seen_where_the_conversation_can_grow() {
    let command = "head -c 16000 /dev/zero | tr '\\0' a; printf made-up-key; \
                   head -c 16757 /dev/zero | tr '\\0' b";
    let (shown, file) = shown_with(Some(200_000), None, command).await;
    let whole = format!("{}made-up-key{}", "a".repeat(16_000), "b".repeat(16_757));
    assert_eq!(whole.len(), 32_768);
    assert_eq!(shown, format!("exit code 0\n{whole}"));
    assert_eq!(file, None);
}

fn resume_setup(limits: Limits) -> ResumeSetup<ManualClock> {
    ResumeSetup {
        refuses_unreadable: false,
        limits,
        halter: BuildInfo {
            version: "0.0.1".to_owned(),
            commit: "2222222222222222222222222222222222222222".to_owned(),
            dirty: false,
        },
        clock: clock(),
        policy: Policy::default(),
        when_asked: WhenAsked::Wait,
        environment_names: Vec::new(),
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

#[tokio::test]
async fn the_model_is_not_changed_under_a_prompt_that_was_cut_off() {
    let (_, scratch) = run(vec![done("done")], limits()).await;
    let record = scratch.record();
    let without_its_end: Vec<&str> = record.lines().collect();
    let kept = without_its_end[..without_its_end.len() - 1].join("\n") + "\n";
    let path = scratch.sessions().join(SESSION).join("record.jsonl");
    fs::write(path, &kept).unwrap();
    let mut stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let before = stopped.manifest().clone();

    let change = ChangedProfile::new(before.profile.clone(), None);
    let refused = stopped.change_profile(&change, clock().now());

    assert!(matches!(
        refused,
        Err(SessionError::PromptUnfinished { prompt: 1 })
    ));
    assert_eq!(stopped.manifest(), &before);
    assert_eq!(scratch.record(), kept);
}

#[tokio::test]
async fn another_model_gets_limits_that_fit_its_window() {
    let (_, scratch) = run(vec![done("done")], limits()).await;
    let mut stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let mut models = 1;
    let mut changed = |window: Option<u64>, output: u32, clear_at: u64, batch: u64| {
        models += 1;
        let mut settings = stopped.manifest().profile.clone();
        settings.model.id = format!("example-model-{models}");
        settings.model.window_tokens = window;
        settings.model.max_output_tokens = output;
        settings.context = Some(ContextSettings {
            clear_at_tokens: clear_at,
            keep_results: 3,
            clear_at_least_tokens: batch,
        });
        let change = ChangedProfile::new(settings, None);
        stopped.change_profile(&change, clock().now()).unwrap();
        let profile = profile_now(stopped.lines()).unwrap();
        assert_eq!(&stopped.manifest().profile, profile);
        assert_eq!(stopped.manifest().profile_sha256, profile.sha256());
        let context = profile.context.unwrap();
        (
            profile.model.max_output_tokens,
            context.clear_at_tokens,
            context.clear_at_least_tokens,
        )
    };
    let window = Some(100_000);
    // A reply gets a quarter at most, and what fits stays.
    assert_eq!(
        changed(window, 64_000, 50_000, 60_000),
        (25_000, 50_000, 60_000)
    );
    assert_eq!(changed(window, 25_000, 75_000, 0), (25_000, 75_000, 0));
    // The longest reply still fits after the point to clear at.
    assert_eq!(changed(window, 25_000, 75_001, 9), (25_000, 75_000, 9));
    assert_eq!(
        changed(window, 10_000, 100_000, 40_000),
        (10_000, 90_000, 40_000)
    );
    // Limits for a larger window fall back to the default shares.
    assert_eq!(
        changed(window, 10_000, 100_001, 40_000),
        (10_000, 80_000, 10_000)
    );
    assert_eq!(
        changed(window, 10_000, 100_001, 4_000),
        (10_000, 80_000, 4_000)
    );
    assert_eq!(
        changed(None, 64_000, 900_000, 90_000),
        (64_000, 900_000, 90_000)
    );
    assert_eq!(changed(Some(1), 5, 5, 5), (1, 1, 0));
}

#[tokio::test]
async fn a_change_that_keeps_the_model_keeps_its_limits() {
    let (_, scratch) = run(vec![done("done")], limits()).await;
    let mut stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let mut settings = stopped.manifest().profile.clone();
    settings.model.window_tokens = Some(20_000);
    settings.model.max_output_tokens = 9_000;
    settings.model.effort = Some(Effort::Low);

    let change = ChangedProfile::new(settings.clone(), None);
    stopped.change_profile(&change, clock().now()).unwrap();

    assert_eq!(stopped.manifest().profile, settings);
}

#[tokio::test]
async fn a_session_from_before_checkpoints_keeps_its_model() {
    let (_, scratch) = run(vec![done("done")], limits()).await;
    let record = scratch.record();
    let old = record.replacen("\"schema_version\":3", "\"schema_version\":2", 1);
    assert_ne!(old, record);
    let path = scratch.sessions().join(SESSION).join("record.jsonl");
    fs::write(path, &old).unwrap();
    let mut stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let before = stopped.manifest().clone();
    let mut settings = before.profile.clone();
    "example-model-2".clone_into(&mut settings.model.id);

    let refused = stopped.change_profile(&ChangedProfile::new(settings, None), clock().now());

    assert!(matches!(refused, Err(SessionError::Record(_))));
    assert_eq!(stopped.manifest(), &before);
    assert_eq!(scratch.record(), old);
}

#[tokio::test]
async fn old_results_are_cleared_as_the_profile_in_force_says() {
    let settings = ContextSettings {
        clear_at_tokens: 3_000,
        keep_results: 1,
        clear_at_least_tokens: 0,
    };
    let two_calls = || {
        vec![
            reply(StopReason::ToolUse, vec![shell("call_1", "echo one")]),
            reply(StopReason::ToolUse, vec![shell("call_2", "echo two")]),
        ]
    };
    let mut script = two_calls();
    script.push(done("done"));
    let ended = run_changed_to_clear(settings, script).await;
    let calls: Vec<String> = clears(&ended).into_iter().map(|(_, call)| call).collect();
    assert_eq!(calls, ["call_1"]);

    // The same after a request that the provider refused as too long.
    let mut script = two_calls();
    script.extend([Err(ModelFailure::ContextTooLong), done("done")]);
    let ended = run_changed_to_clear(ONLY_WHEN_REFUSED, script).await;
    assert_eq!(ended.end, EndReason::Completed);
    let calls: Vec<String> = clears(&ended).into_iter().map(|(_, call)| call).collect();
    assert_eq!(calls, ["call_1"]);
}

/// The session's cost at the end of its last prompt.
fn session_cost(ended: &Ended) -> Option<f64> {
    let Entry::PromptEnded { session_totals, .. } = ended.last_entry() else {
        panic!("the last line is prompt_ended");
    };
    session_totals.cost_usd
}

#[tokio::test]
async fn a_reply_costs_what_the_model_that_gave_it_charges() {
    let (one, _scratch) = run(vec![done("done")], limits()).await;
    let one = session_cost(&one).expect("the profile has prices");
    let ten_times = |profile: &mut Profile| {
        let prices = profile.price_usd_per_million_tokens.as_mut().unwrap();
        for price in [
            &mut prices.input,
            &mut prices.output,
            &mut prices.cache_read,
            &mut prices.cache_write,
        ] {
            *price *= 10.0;
        }
    };

    let ended = run_changed(limits(), ten_times, ScriptedModel::new(vec![done("done")])).await;

    let both = session_cost(&ended).expect("both profiles have prices");
    assert!((both / one - 11.0).abs() < 1e-9, "{both} after {one}");
}

#[tokio::test]
async fn a_session_whose_new_model_has_no_prices_has_no_known_cost() {
    let unpriced = |profile: &mut Profile| profile.price_usd_per_million_tokens = None;
    let ended = run_changed(limits(), unpriced, ScriptedModel::new(vec![done("done")])).await;

    assert_eq!(session_cost(&ended), None);
}

#[tokio::test]
async fn a_session_with_a_cost_cap_does_not_go_on_with_a_model_without_prices() {
    let (_, scratch) = run(vec![done("done")], limits()).await;
    let mut stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let mut unpriced = stopped.manifest().profile.clone();
    unpriced.price_usd_per_million_tokens = None;
    stopped
        .change_profile(&ChangedProfile::new(unpriced, None), clock().now())
        .unwrap();
    let capped = Limits {
        max_cost_usd: Some(100.0),
        wait_for_model_minutes: 0,
        ..limits()
    };

    let model = ScriptedModel::new(vec![done("never sent")]);
    let prompt = Some("go on".to_owned());
    let refused = resume(stopped, resume_setup(capped), prompt, model, None);

    let why = refused.expect_err("the session does not go on");
    assert!(why.to_string().contains("prices"), "{why}");
}

/// Clears only when the provider refuses a request, and keeps the newest result.
const ONLY_WHEN_REFUSED: ContextSettings = ContextSettings {
    clear_at_tokens: 1_000_000,
    keep_results: 1,
    clear_at_least_tokens: 1_000_000,
};

#[tokio::test]
async fn a_request_refused_as_too_long_clears_a_batch_and_is_tried_once_more() {
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "echo one")]),
        reply(StopReason::ToolUse, vec![shell("call_2", "echo two")]),
        Err(ModelFailure::ContextTooLong),
        done("done"),
    ];
    let (ended, model) = run_clearing(ONLY_WHEN_REFUSED, script).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(
        ended.failures(),
        [(1, ModelFailure::ContextTooLong, Some(0))]
    );
    let calls: Vec<String> = clears(&ended).into_iter().map(|(_, call)| call).collect();
    assert_eq!(calls, ["call_1"]);
    let requests = model.requests();
    assert_eq!(requests.len(), 4);
    assert_eq!(
        cleared_in(&requests[3]),
        [("call_1".to_owned(), true), ("call_2".to_owned(), false)]
    );
}

#[tokio::test]
async fn a_second_refusal_after_the_clear_ends_the_prompt_as_context_full() {
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "echo one")]),
        reply(StopReason::ToolUse, vec![shell("call_2", "echo two")]),
        Err(ModelFailure::ContextTooLong),
        Err(ModelFailure::ContextTooLong),
    ];
    let (ended, model) = run_clearing(ONLY_WHEN_REFUSED, script).await;

    assert_eq!(ended.end, EndReason::ContextFull { largest: None });
    assert_eq!(
        ended.failures(),
        [
            (1, ModelFailure::ContextTooLong, Some(0)),
            (1, ModelFailure::ContextTooLong, None)
        ]
    );
    assert_eq!(clears(&ended).len(), 1);
    assert_eq!(model.requests().len(), 4);
}

#[tokio::test]
async fn a_refusal_with_nothing_left_to_clear_ends_the_prompt_as_context_full() {
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "echo one")]),
        Err(ModelFailure::ContextTooLong),
    ];
    let (ended, model) = run_clearing(ONLY_WHEN_REFUSED, script).await;

    assert_eq!(ended.end, EndReason::ContextFull { largest: None });
    assert_eq!(ended.failures(), [(1, ModelFailure::ContextTooLong, None)]);
    assert_eq!(clears(&ended), Vec::<(u64, String)>::new());
    assert_eq!(model.requests().len(), 2);
}

#[tokio::test]
async fn a_commands_output_reaches_the_client_as_it_runs_named_by_its_call() {
    let script = vec![
        reply(
            StopReason::ToolUse,
            vec![shell("call_1", "echo one; echo two >&2")],
        ),
        done("done"),
    ];
    let (ended, _scratch) = run(script, limits()).await;

    let started = ended
        .lines
        .iter()
        .find(|line| matches!(line.entry, Entry::ToolCallStarted { .. }))
        .expect("the call started")
        .seq;
    let mut watched = String::new();
    let mut finished_seen = false;
    for event in &ended.events {
        match event {
            Event::ToolOutput {
                call_seq,
                text,
                bytes_skipped,
            } => {
                assert!(!finished_seen, "output came after the call's result");
                assert_eq!(*call_seq, started);
                assert_eq!(*bytes_skipped, 0);
                watched.push_str(text);
            }
            Event::Recorded(line) => {
                finished_seen |= matches!(line.entry, Entry::ToolCallFinished { .. });
            }
            Event::MessageDelta { .. }
            | Event::ModelProgress(_)
            | Event::CheckpointProgress(_)
            | Event::CheckpointStore(_)
            | Event::WorkspaceCopy(_)
            | Event::RewindPreview { .. }
            | Event::RewindDifferences { .. }
            | Event::Changes(_)
            | Event::NotesDone
            | Event::HelperProgress { .. }
            | Event::InspectionDone(_)
            | Event::RewindRefused { .. } => {}
        }
    }
    assert_eq!(watched, "one\ntwo\n");
}

#[tokio::test]
async fn output_reaches_the_client_while_the_command_still_runs_and_a_cancel_still_stops_it() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![
        reply(
            StopReason::ToolUse,
            vec![shell("call_1", "echo first; exec sleep 30")],
        ),
        done("never sent"),
    ]);
    let mut running = Running::start(&scratch, limits(), &clock(), model);

    let watched = within_3_seconds(async {
        loop {
            let event = running.handle.events.recv().await.expect("events come");
            match event {
                Event::ToolOutput { text, .. } => break text,
                Event::Recorded(line) => assert!(
                    !matches!(line.entry, Entry::ToolCallFinished { .. }),
                    "the command ended before its output was passed on"
                ),
                Event::MessageDelta { .. }
                | Event::ModelProgress(_)
                | Event::CheckpointProgress(_)
                | Event::CheckpointStore(_)
                | Event::WorkspaceCopy(_)
                | Event::RewindPreview { .. }
                | Event::RewindDifferences { .. }
                | Event::Changes(_)
                | Event::NotesDone
                | Event::HelperProgress { .. }
                | Event::InspectionDone(_)
                | Event::RewindRefused { .. } => {}
            }
        }
    })
    .await;
    assert_eq!(watched, "first\n");

    running.handle.commands.send(Command::Cancel).await.unwrap();
    let ended = running.end().await;
    assert_eq!(ended.end, EndReason::Cancelled);
    let statuses: Vec<ToolStatus> = ended.results().iter().map(|result| result.1).collect();
    assert_eq!(statuses, [ToolStatus::Cancelled]);
}

// The finish check

/// Runs a headless session whose profile turns the finish check on.
async fn run_checked(
    script: Vec<Result<ModelReply, ModelFailure>>,
    limits: Limits,
) -> (Ended, ScriptedModel) {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(script);
    let mut setup = setup(&scratch, limits, &clock());
    setup.profile.guards = Some(Guards { finish_check: true });
    let handle = start(
        setup,
        "make the failing test in tests/test_dates.py pass".to_owned(),
        model.clone(),
        None,
    )
    .expect("the session starts");
    let ended = Running {
        handle,
        events: Vec::new(),
    }
    .end()
    .await;
    (ended, model)
}

/// The texts of the session's guard messages.
fn guard_texts(ended: &Ended) -> Vec<String> {
    ended
        .lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::GuardMessage {
                guard: Guard::FinishCheck,
                text,
                ..
            } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn turns_of(ended: &Ended) -> u32 {
    let Entry::PromptEnded { prompt_totals, .. } = ended.last_entry() else {
        panic!("the last line is prompt_ended");
    };
    prompt_totals.turns
}

#[tokio::test]
async fn the_finish_check_is_asked_once_and_the_next_request_holds_it() {
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
        done("days_between returns whole days."),
        done("I ran the test again and it passes."),
    ];
    let (ended, model) = run_checked(script, limits()).await;

    assert_eq!(ended.end, EndReason::Completed);
    let texts = guard_texts(&ended);
    assert_eq!(texts.len(), 1);
    let kinds: Vec<&Entry> = ended.entries();
    let guard_at = kinds
        .iter()
        .position(|entry| matches!(entry, Entry::GuardMessage { .. }))
        .unwrap();
    assert!(matches!(
        kinds[guard_at - 1],
        Entry::AssistantMessage { turn: 2, .. }
    ));
    assert!(matches!(
        kinds[guard_at + 1],
        Entry::TurnStarted { turn: 3, .. }
    ));
    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(
        requests[2].messages.last(),
        Some(&Message::User {
            text: texts[0].clone(),
            pictures: Vec::new(),
        })
    );
    assert_eq!(turns_of(&ended), 3);
}

#[tokio::test]
async fn the_finish_check_is_not_asked_without_the_guard_or_a_call_that_ran() {
    let ran_a_call = || {
        vec![
            reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
            done("done"),
        ]
    };
    let (unguarded, _scratch) = run(ran_a_call(), limits()).await;
    assert_eq!(unguarded.end, EndReason::Completed);
    assert_eq!(guard_texts(&unguarded), Vec::<String>::new());

    let (no_call, _) = run_checked(vec![done("nothing to change")], limits()).await;
    assert_eq!(no_call.end, EndReason::Completed);
    assert_eq!(guard_texts(&no_call), Vec::<String>::new());

    // A call that fits no tool is rejected and never runs.
    let rejected = vec![
        reply(
            StopReason::ToolUse,
            vec![call("call_1", "browse", json!({"url": "x"}))],
        ),
        done("done"),
    ];
    let (rejected, _) = run_checked(rejected, limits()).await;
    assert_eq!(rejected.end, EndReason::Completed);
    assert_eq!(guard_texts(&rejected), Vec::<String>::new());
}

#[tokio::test]
async fn the_finish_check_is_not_asked_after_a_reply_cut_short() {
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
        reply(StopReason::OutputLimit, vec![say("days_between ret")]),
        reply(StopReason::OutputLimit, vec![say("days_between ret")]),
        reply(StopReason::OutputLimit, vec![say("days_between ret")]),
    ];
    let (ended, _) = run_checked(script, limits()).await;

    assert_eq!(ended.end, EndReason::OutputLimit);
    assert_eq!(guard_texts(&ended), Vec::<String>::new());
}

#[tokio::test]
async fn the_finish_check_is_skipped_once_a_cap_is_reached() {
    let capped = Limits {
        max_turns: 2,
        ..limits()
    };
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
        done("done"),
    ];
    let (ended, _) = run_checked(script, capped).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(guard_texts(&ended), Vec::<String>::new());
}

#[tokio::test]
async fn a_failed_call_or_a_cut_reply_after_the_check_ends_the_prompt_as_completed() {
    let answers = [
        Err(ModelFailure::AuthFailed),
        reply(StopReason::OutputLimit, vec![say("Let me che")]),
        reply(StopReason::Refused, vec![]),
        reply(StopReason::OutputLimit, vec![shell("call_2", "touch ran")]),
        done(""),
    ];
    for answer in answers {
        let script = vec![
            reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
            done("done"),
            answer.clone(),
        ];
        let (ended, _) = run_checked(script, limits()).await;

        assert_eq!(ended.end, EndReason::Completed, "{answer:?}");
        assert_eq!(guard_texts(&ended).len(), 1);
    }
}

#[tokio::test]
async fn once_the_model_calls_a_tool_after_the_check_a_cap_ends_the_prompt_as_usual() {
    let capped = Limits {
        max_turns: 3,
        ..limits()
    };
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
        done("done"),
        reply(StopReason::ToolUse, vec![shell("call_2", "true")]),
        done("never sent"),
    ];
    let (ended, _) = run_checked(script, capped).await;

    assert_eq!(ended.end, EndReason::TurnCap);
    assert_eq!(ended.intents(), ["call_1", "call_2"]);
}

#[tokio::test]
async fn the_finish_check_is_asked_once_however_often_the_model_finishes() {
    let script = vec![
        reply(StopReason::ToolUse, vec![shell("call_1", "true")]),
        done("done"),
        reply(StopReason::ToolUse, vec![shell("call_2", "true")]),
        done("checked, still done"),
    ];
    let (ended, model) = run_checked(script, limits()).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(guard_texts(&ended).len(), 1);
    assert_eq!(model.requests().len(), 4);
}
