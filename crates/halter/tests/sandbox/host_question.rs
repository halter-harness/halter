//! Runs sessions in the sandbox whose commands ask the proxy for a host it refuses, and checks
//! the question a person at the terminal is asked, what each answer does, and that a resume
//! allows again only what the person allowed.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use halter_core::approval::{DecidedBy, Decision, Question};
use halter_core::checkpoints::CheckpointsOff;
use halter_core::clock::ManualClock;
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{EndReason, Entry, Line, SessionChange};
use halter_core::gate_environment::GateEnvironment;
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::model::{
    Block, ModelFailure, ModelReply, Provider, ProviderContent, StopReason, Usage,
};
use halter_core::network_use::HostRefusal;
use halter_core::person_at::PersonAt;
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::profile::Profile;
use halter_core::proxy::public_hosts::PublicHosts;
use halter_core::receipt::RewindKind;
use halter_core::resume::{ResumeSetup, StoppedSession, reopen, resume};
use halter_core::reviewer::{Fallback, Reviewer};
use halter_core::rewind::RewindTo;
use halter_core::rewind_plan::Include;
use halter_core::sandbox::file_rules::{SessionPaths, WorkspaceAccess};
use halter_core::sandbox::session_sandbox::{SandboxProgram, SessionSandbox};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{
    Command, Event, OpenSessionHandle, SessionError, SessionHandle, SessionSetup, open,
    recorded_allowed_hosts,
};
use halter_core::session_checkpoints::CheckpointSetup;
use halter_core::tool::output_file::OUTPUTS_FOLDER;
use halter_core::used_words::WordsCount;
use halter_core::when_asked::WhenAsked;
use serde_json::json;
use tokio::sync::mpsc::Receiver;

use crate::free_port::port;
use crate::new_folder::new_folder;
use crate::support::{while_it_goes_on, within_3_seconds};

pub(crate) const SESSION: &str = "example-host-question";

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
"#;

/// Halter's home, a workspace and a home folder, removed when the test ends, and the `PATH` that the
/// commands of its sessions get.
pub(crate) struct Scratch(pub(crate) PathBuf, OsString);

impl Scratch {
    pub(crate) fn new() -> Scratch {
        // The sandbox shows the session's temporary folder at /tmp, so a scratch folder under
        // the real /tmp would mean something else inside it.
        let root = new_folder("halter-host-question-test", |name| {
            Path::new("/var/tmp").join(name)
        });
        let root = root.expect("the temporary folder is writable");
        for folder in ["work", "home", "halter/sessions"] {
            fs::create_dir_all(root.join(folder)).expect("the temporary folder is writable");
        }
        let root = root.canonicalize().expect("the folder was just made");
        Scratch(
            root,
            std::env::var_os("PATH").expect("the tests have a PATH"),
        )
    }

    /// The same with `path` as the `PATH`. Halter looks at every link in the folders there before it
    /// asks about a folder, so the one of this machine would make a test as slow as it is long.
    pub(crate) fn with_path(mut self, path: &str) -> Scratch {
        self.1 = path.into();
        self
    }

    pub(crate) fn sessions(&self) -> PathBuf {
        self.0.join("halter/sessions")
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        fs::read_to_string(self.sessions().join(SESSION).join("record.jsonl"))
            .expect("the session has a record")
            .lines()
            .map(|text| serde_json::from_str(text).expect("every line on disk is whole"))
            .collect()
    }

    /// The session's sandbox, under `policy`.
    fn sandbox(&self, policy: &Policy) -> SessionSandbox {
        self.sandbox_of(program(), policy)
    }

    /// The session's sandbox, which `program` makes.
    pub(crate) fn sandbox_of(&self, program: SandboxProgram, policy: &Policy) -> SessionSandbox {
        self.sandbox_by(program, policy, WorkspaceAccess::Writable)
    }

    /// The session's sandbox without a policy, whose commands have `access` to the workspace.
    pub(crate) fn sandbox_with(&self, access: WorkspaceAccess) -> SessionSandbox {
        self.sandbox_by(program(), &Policy::default(), access)
    }

    fn sandbox_by(
        &self,
        program: SandboxProgram,
        policy: &Policy,
        access: WorkspaceAccess,
    ) -> SessionSandbox {
        let halter_home = self.0.join("halter");
        let temp = halter_home.join("temp").join(SESSION);
        let cache = halter_home.join("cache/work");
        let pages = halter_home.join("pages/work/files");
        for folder in [&temp, &cache, &pages] {
            fs::create_dir_all(folder).expect("Halter's home is writable");
        }
        let paths = SessionPaths {
            pages: Some(pages),
            workspace: self.0.join("work"),
            temp,
            cache,
            home: self.0.join("home"),
            outputs: self.sessions().join(SESSION).join(OUTPUTS_FOLDER),
            skills: None,
            sessions: self.sessions(),
            profile: halter_home.join("profile.toml"),
            halter_home,
        };
        let environment = std::env::vars_os()
            .filter(|(name, _)| name != "PATH")
            .chain([("PATH".into(), self.1.clone())]);
        SessionSandbox::new(program, &paths, policy, &[], environment, access)
            .expect("the sandbox sets up")
    }

    pub(crate) fn setup(&self, policy: Policy) -> SessionSetup<ManualClock> {
        SessionSetup {
            refuses_unreadable: false,
            profile: Profile::from_toml(PROFILE).expect("the test profile is valid"),
            workspace: self.0.join("work"),
            limits: limits(),
            sessions_dir: self.sessions(),
            halter: build(),
            session_id: SESSION.to_owned(),
            clock: clock(),
            profile_defaults: None,
            sandbox: SandboxSetting::Os,
            when_asked: WhenAsked::Ask,
            os_sandbox: Some(self.sandbox(&policy)),
            policy,
            environment_names: vec!["PATH".to_owned()],
            gate_environment: GateEnvironment::default(),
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
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn program() -> SandboxProgram {
    let program = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .map(|folder| folder.join("bwrap"))
        .find(|candidate| candidate.is_file())
        .expect("bubblewrap is installed");
    SandboxProgram::Bubblewrap {
        program,
        version: "bubblewrap 0.9.0".to_owned(),
        entry: PathBuf::from(env!("CARGO_BIN_EXE_halter")),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn program() -> SandboxProgram {
    SandboxProgram::Seatbelt {
        entry: PathBuf::from(env!("CARGO_BIN_EXE_halter")),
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

pub(crate) fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

fn build() -> BuildInfo {
    BuildInfo {
        version: "0.0.1".to_owned(),
        commit: "2222222222222222222222222222222222222222".to_owned(),
        dirty: false,
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "a script holds replies and failures side by side, so a reply comes as a Result"
)]
pub(crate) fn reply(stop: StopReason, blocks: Vec<Block>) -> Result<ModelReply, ModelFailure> {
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

pub(crate) fn done() -> Result<ModelReply, ModelFailure> {
    reply(
        StopReason::EndTurn,
        vec![Block::Text {
            text: "Done.".to_owned(),
        }],
    )
}

/// A call that asks the proxy for `localhost` on `port`, a name the allowed hosts don't hold
/// and whose addresses are this machine's. The sandbox tells clients to go straight to
/// `localhost`, so curl is told to use the proxy for it too.
fn fetch(id: &str, port: u16) -> Result<ModelReply, ModelFailure> {
    reply(
        StopReason::ToolUse,
        vec![Block::ToolCall {
            id: id.to_owned(),
            name: "shell".to_owned(),
            input: json!({"command": format!("curl -sS --noproxy '' http://localhost:{port}/")}),
        }],
    )
}

/// Reads events until the session asks about hosts, and returns the call and the hosts.
async fn next_host_question(events: &mut Receiver<Event>) -> (String, Vec<String>) {
    while let Some(event) = events.recv().await {
        if let Event::Recorded(Line {
            entry:
                Entry::ApprovalRequested {
                    call_id,
                    question: Question::Hosts { hosts },
                    ..
                },
            ..
        }) = event
        {
            return (call_id, hosts);
        }
    }
    panic!("the session ended without asking about hosts");
}

/// Reads events until the prompt ends, and says how.
pub(crate) async fn prompt_end(events: &mut Receiver<Event>) -> EndReason {
    while let Some(event) = events.recv().await {
        if let Event::Recorded(Line {
            entry: Entry::PromptEnded { end, .. },
            ..
        }) = event
        {
            return end;
        }
    }
    panic!("the session ended before the prompt did");
}

/// How a session of one prompt ended. Each event may take 3 seconds, since a slow machine takes long
/// for all the programs of a prompt.
pub(crate) async fn end_of(mut session: SessionHandle) -> Result<EndReason, SessionError> {
    while within_3_seconds(session.events.recv()).await.is_some() {}
    within_3_seconds(session.finish()).await
}

pub(crate) async fn send(session: &OpenSessionHandle, command: Command) {
    session
        .commands
        .send(command)
        .await
        .expect("the session takes commands");
}

/// Each call's result text and why the proxy refused its host, in record order.
fn results(lines: &[Line]) -> Vec<(String, Option<HostRefusal>)> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished {
                output, network, ..
            } => Some((
                output.clone(),
                network
                    .as_ref()
                    .and_then(|network| network.refused.first())
                    .map(|refused| refused.reason),
            )),
            _ => None,
        })
        .collect()
}

/// The decisions in the record, as who decided what.
fn decisions(lines: &[Line]) -> Vec<(Decision, DecidedBy)> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ApprovalDecided {
                decision,
                decided_by,
                ..
            } => Some((*decision, *decided_by)),
            _ => None,
        })
        .collect()
}

/// Runs a session at the terminal whose `calls` ask for `localhost:port` one after the other,
/// answers the one question about it with `answer`, and closes the session.
async fn fetch_answering(scratch: &Scratch, port: u16, calls: &[&str], answer: Decision) {
    let fetches = calls.iter().map(|id| fetch(id, port));
    let model = ScriptedModel::new(fetches.chain([done()]).collect());
    let mut session =
        open(scratch.setup(Policy::default()), model, None).expect("the session opens");
    send(&session, Command::Message("fetch the page".to_owned())).await;
    let (call_id, hosts) = next_host_question(&mut session.events).await;
    assert_eq!(call_id, calls[0]);
    assert_eq!(hosts, [format!("localhost:{port}")]);
    let decision = answer;
    send(&session, Command::Decide { call_id, decision }).await;
    assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
}

#[tokio::test]
async fn a_host_the_person_allows_gets_past_the_allowed_hosts_for_the_next_command() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();

        fetch_answering(&scratch, port, &["call_1", "call_2"], Decision::Allowed).await;

        let lines = scratch.lines();
        let results = results(&lines);
        assert!(
            results[0].0.ends_with(&format!(
                "The user then allowed localhost:{port} for the rest of this session, so a \
                 command can reach them now."
            )),
            "{}",
            results[0].0
        );
        assert_eq!(results[0].1, Some(HostRefusal::NotAllowed));
        // Allowed now, the name's addresses are checked, and this machine's are refused, with
        // no second question.
        assert_eq!(results[1].1, Some(HostRefusal::PrivateAddress));
        assert_eq!(decisions(&lines), [(Decision::Allowed, DecidedBy::Person)]);
        // The question comes after the command ran and before its result.
        let kinds: Vec<&str> = lines
            .iter()
            .filter_map(|line| match &line.entry {
                Entry::ToolCallStarted { .. } => Some("started"),
                Entry::ApprovalRequested { .. } => Some("asked"),
                Entry::ApprovalDecided { .. } => Some("decided"),
                Entry::ToolCallFinished { .. } => Some("finished"),
                _ => None,
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "started", "asked", "decided", "finished", "started", "finished"
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn a_public_host_changed_while_the_session_is_open_counts_for_the_next_command() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        let host = format!("localhost:{port}");
        let setup = scratch.setup(Policy::default());
        let public_hosts = setup
            .os_sandbox
            .as_ref()
            .expect("the session has a sandbox")
            .public_hosts();
        let calls = ["call_1", "call_2", "call_3"];
        let script = calls.iter().flat_map(|id| [fetch(id, port), done()]);
        let model = ScriptedModel::new(script.collect());
        let mut session = open(setup, model, None).expect("the session opens");

        // The no to the first question still counts once the host is off the list again.
        for asked in [true, false, false] {
            send(&session, Command::Message("fetch the page".to_owned())).await;
            if asked {
                let (call_id, _) = next_host_question(&mut session.events).await;
                let decision = Decision::Refused;
                send(&session, Command::Decide { call_id, decision }).await;
            }
            assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
            let written = if asked {
                vec![host.clone()]
            } else {
                Vec::new()
            };
            public_hosts.update(&host, &written);
        }
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");

        // An allowed name's addresses are checked, and this machine's are refused.
        let reasons: Vec<_> = results(&scratch.lines())
            .into_iter()
            .map(|(_, reason)| reason)
            .collect();
        assert_eq!(
            reasons,
            [
                Some(HostRefusal::NotAllowed),
                Some(HostRefusal::PrivateAddress),
                Some(HostRefusal::NotAllowed),
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn a_host_taken_back_is_asked_about_again_and_no_resume_allows_it() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        let host = format!("localhost:{port}");
        let model = ScriptedModel::new(vec![
            fetch("call_1", port),
            done(),
            fetch("call_2", port),
            gated("call_3"),
            done(),
        ]);
        let (mut session, public_hosts, reviewer_model) = reviewed(&scratch, model);
        send(&session, Command::Message("fetch the page".to_owned())).await;
        decide_hosts(&mut session, Decision::Allowed).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        assert_eq!(public_hosts.allowed_in_session().join(" "), host);

        public_hosts.take_back(&host);
        let taken_back = Command::Change(SessionChange {
            hosts_taken_back: vec![host.clone()],
            ..SessionChange::default()
        });
        send(&session, taken_back).await;
        send(&session, Command::Message("fetch it again".to_owned())).await;
        decide_hosts(&mut session, Decision::Refused).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");

        let asked = format!("{:?}", reviewer_model.requests());
        assert!(
            asked.contains("It runs in a sandbox that reaches no host."),
            "{asked}"
        );
        let refused = resume_fetching(&scratch, port, Policy::default()).await;
        assert_eq!(refused, Some(HostRefusal::NotAllowed));
    })
    .await;
}

#[tokio::test]
async fn a_host_taken_back_while_a_rewind_runs_stays_taken_back() {
    while_it_goes_on(async {
        let again = Command::Message("fetch it again".to_owned());
        rewind_after_a_host_was_taken_back(|taken_back| [taken_back, again.clone()]).await;
        rewind_after_a_host_was_taken_back(|taken_back| [again.clone(), taken_back]).await;
    })
    .await;
}

/// Takes a host back at once, while the session hears of it only after a rewind, in the commands
/// that `later` makes of it. The next command that wants the host has to ask.
async fn rewind_after_a_host_was_taken_back(later: impl FnOnce(Command) -> [Command; 2]) {
    let scratch = Scratch::new();
    let port = port();
    let host = format!("localhost:{port}");
    let model = ScriptedModel::new(vec![
        fetch("call_1", port),
        done(),
        done(),
        fetch("call_2", port),
        done(),
    ]);
    let (mut session, public_hosts, _) = reviewed(&scratch, model);
    send(&session, Command::Message("fetch the page".to_owned())).await;
    decide_hosts(&mut session, Decision::Allowed).await;
    assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
    let target = scratch.lines().last().expect("the prompt has lines").seq;
    send(&session, Command::Message("go on".to_owned())).await;
    assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);

    public_hosts.take_back(&host);
    let rewind = Command::Rewind(RewindTo {
        target,
        kind: RewindKind::Conversation,
        include: Include::default(),
    });
    send(&session, rewind).await;
    let taken_back = Command::Change(SessionChange {
        hosts_taken_back: vec![host],
        ..SessionChange::default()
    });
    for command in later(taken_back) {
        send(&session, command).await;
    }
    decide_hosts(&mut session, Decision::Refused).await;
    assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");

    let lines = scratch.lines();
    let rewinds = lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::Rewound { .. }));
    assert_eq!(rewinds.count(), 1);
}

/// The `public_hosts` in each line about changed hosts, with the kind of line it follows.
fn host_changes(lines: &[Line]) -> Vec<(&'static str, Vec<String>)> {
    lines
        .windows(2)
        .filter_map(|pair| match &pair[1].entry {
            Entry::SessionChanged(change) => {
                let after = match &pair[0].entry {
                    Entry::ApprovalRequested { .. } => "the question",
                    Entry::PromptEnded { .. } => "the prompt",
                    _ => "another line",
                };
                Some((after, change.public_hosts.clone().unwrap_or_default()))
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn hosts_the_person_changes_are_recorded_at_once_even_with_a_question_open() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        let changed = |host: &str| {
            Command::Change(SessionChange {
                public_hosts: Some(vec![host.to_owned()]),
                ..SessionChange::default()
            })
        };
        let model = ScriptedModel::new(vec![fetch("call_1", port), done()]);
        let mut session =
            open(scratch.setup(Policy::default()), model, None).expect("the session opens");
        send(&session, Command::Message("fetch the page".to_owned())).await;
        let (call_id, _) = next_host_question(&mut session.events).await;
        send(&session, changed("one.example")).await;
        let decision = Decision::Allowed;
        send(&session, Command::Decide { call_id, decision }).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, changed("two.example")).await;
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");

        let lines = scratch.lines();
        assert_eq!(
            host_changes(&lines),
            [
                ("the question", vec!["one.example".to_owned()]),
                ("the prompt", vec!["two.example".to_owned()]),
            ]
        );
        // The answer still counts for the question the first line came after.
        assert_eq!(
            recorded_allowed_hosts(&lines, WhenAsked::Ask),
            [format!("localhost:{port}")]
        );
    })
    .await;
}

#[tokio::test]
async fn a_host_the_person_refused_is_not_asked_about_again() {
    while_it_goes_on(async {
        let scratch = Scratch::new();

        fetch_answering(&scratch, port(), &["call_1", "call_2"], Decision::Refused).await;

        let lines = scratch.lines();
        let results = results(&lines);
        for (output, refused) in &results {
            assert!(!output.contains("The user then allowed"), "{output}");
            assert_eq!(*refused, Some(HostRefusal::NotAllowed));
        }
        let says_why = |(output, _): &(String, _)| output.contains("The user already said no to");
        assert_eq!(
            results.iter().map(says_why).collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(decisions(&lines), [(Decision::Refused, DecidedBy::Person)]);
    })
    .await;
}

#[tokio::test]
async fn an_open_session_with_nobody_to_ask_about_a_host_keeps_it_refused_and_goes_on() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let model = ScriptedModel::new(vec![fetch("call_1", port()), done()]);
        let mut setup = scratch.setup(Policy::default());
        setup.person = PersonAt::Nowhere;
        let mut session = open(setup, model, None).expect("the session opens");
        send(&session, Command::Message("fetch the page".to_owned())).await;

        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);

        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        let lines = scratch.lines();
        assert_eq!(results(&lines)[0].1, Some(HostRefusal::NotAllowed));
        assert_eq!(decisions(&lines), []);
        let asked = |line: &Line| matches!(line.entry, Entry::ApprovalRequested { .. });
        assert!(!lines.iter().any(asked));
    })
    .await;
}

/// Runs a session at the terminal in which `when_asked` answers, with a reviewer whose unanswered
/// questions go to `fallback`, and whose one call asks for a new host. Refuses the host when asked,
/// and returns every decision once the prompt has completed.
async fn decisions_about_a_new_host(
    when_asked: WhenAsked,
    fallback: Option<Fallback>,
) -> Vec<(Decision, DecidedBy)> {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![fetch("call_1", port()), done()]);
    let mut setup = scratch.setup(Policy::default());
    setup.when_asked = when_asked;
    let reviewer = fallback.map(|fallback| Reviewer {
        fallback,
        ..allowing_reviewer(&scratch).0
    });
    let mut session = open(setup, model, reviewer).expect("the session opens");
    send(&session, Command::Message("fetch the page".to_owned())).await;
    let end = loop {
        let event = session.events.recv().await.expect("the prompt ends");
        let Event::Recorded(line) = event else {
            continue;
        };
        match line.entry {
            Entry::ApprovalRequested { call_id, .. } => {
                let decision = Decision::Refused;
                send(&session, Command::Decide { call_id, decision }).await;
            }
            Entry::PromptEnded { end, .. } => break end,
            _ => {}
        }
    };
    assert_eq!(end, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
    let lines = scratch.lines();
    assert_eq!(results(&lines)[0].1, Some(HostRefusal::NotAllowed));
    decisions(&lines)
}

#[tokio::test]
async fn a_terminal_session_set_to_refuse_goes_on_without_asking_about_a_new_host() {
    while_it_goes_on(async {
        let refuse = decisions_about_a_new_host(WhenAsked::Refuse, None).await;
        assert_eq!(refuse, []);

        let refuse = Some(Fallback::Refuse);
        let review_then_refuse = decisions_about_a_new_host(WhenAsked::Review, refuse).await;
        assert_eq!(review_then_refuse, []);
    })
    .await;
}

#[tokio::test]
async fn a_terminal_session_that_allows_or_reviews_commands_still_asks_about_a_new_host() {
    while_it_goes_on(async {
        let by_the_person = [(Decision::Refused, DecidedBy::Person)];
        let allow = decisions_about_a_new_host(WhenAsked::Allow, None).await;
        assert_eq!(allow, by_the_person);

        let person = Some(Fallback::Person);
        let review = decisions_about_a_new_host(WhenAsked::Review, person).await;
        assert_eq!(review, by_the_person);
    })
    .await;
}

#[tokio::test]
async fn bypass_opens_a_host_and_a_resume_in_another_mode_has_it_closed_again() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        let model = ScriptedModel::new(vec![fetch("call_1", port), fetch("call_2", port), done()]);
        let mut setup = scratch.setup(Policy::default());
        setup.when_asked = WhenAsked::Bypass;
        setup.person = PersonAt::Nowhere;
        let mut session = open(setup, model, None).expect("the session opens");
        send(&session, Command::Message("fetch the page".to_owned())).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");

        let lines = scratch.lines();
        let refusals = results(&lines).into_iter().map(|(_, why)| why);
        // The second got past the allowed hosts. What stopped it is that nothing public is there.
        assert_eq!(
            refusals.collect::<Vec<_>>(),
            [
                Some(HostRefusal::NotAllowed),
                Some(HostRefusal::PrivateAddress)
            ]
        );
        let by_bypass = [(Decision::Allowed, DecidedBy::BypassSetting)];
        assert_eq!(decisions(&lines), by_bypass);

        let refused = resume_fetching(&scratch, port, Policy::default()).await;
        assert_eq!(refused, Some(HostRefusal::NotAllowed));
    })
    .await;
}

#[tokio::test]
async fn a_stop_at_the_question_ends_the_prompt_after_the_calls_result() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let model = ScriptedModel::new(vec![fetch("call_1", port()), done()]);
        let mut session =
            open(scratch.setup(Policy::default()), model, None).expect("the session opens");
        send(&session, Command::Message("fetch the page".to_owned())).await;
        next_host_question(&mut session.events).await;

        send(&session, Command::Cancel).await;

        assert_eq!(prompt_end(&mut session.events).await, EndReason::Cancelled);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        let lines = scratch.lines();
        assert_eq!(decisions(&lines), [(Decision::Refused, DecidedBy::Cancel)]);
        assert_eq!(results(&lines).len(), 1);
    })
    .await;
}

#[tokio::test]
async fn the_prompts_time_does_not_run_while_the_question_is_open() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        let mut setup = scratch.setup(Policy::default());
        let clock = setup.clock.clone();
        setup.limits.max_seconds = 60;
        let model = ScriptedModel::new(vec![fetch("call_1", port), fetch("call_2", port), done()]);
        let mut session = open(setup, model, None).expect("the session opens");
        send(&session, Command::Message("fetch the page".to_owned())).await;
        let (call_id, _) = next_host_question(&mut session.events).await;

        clock.advance(Duration::from_secs(120));
        send(
            &session,
            Command::Decide {
                call_id,
                decision: Decision::Allowed,
            },
        )
        .await;

        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        assert_eq!(
            results(&scratch.lines())[1].1,
            Some(HostRefusal::PrivateAddress)
        );
    })
    .await;
}

pub(crate) fn resume_setup(
    scratch: &Scratch,
    policy: Policy,
    when_asked: WhenAsked,
) -> ResumeSetup<ManualClock> {
    ResumeSetup {
        refuses_unreadable: false,
        limits: limits(),
        halter: build(),
        clock: clock(),
        os_sandbox: Some(scratch.sandbox(&policy)),
        policy,
        when_asked,
        environment_names: vec!["PATH".to_owned()],
        gate_environment: GateEnvironment::default(),
        checkpoints: CheckpointSetup::Off(CheckpointsOff::Flag),
        skills: None,
        person: PersonAt::Terminal,
        decision: None,
        check: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
    }
}

/// Resumes the session with one more prompt that asks for `localhost:port`, under `policy`,
/// and returns why the proxy refused it.
async fn resume_fetching(scratch: &Scratch, port: u16, policy: Policy) -> Option<HostRefusal> {
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
    let model = ScriptedModel::new(vec![fetch("call_3", port), done()]);
    let session = resume(
        stopped,
        resume_setup(scratch, policy, WhenAsked::Wait),
        Some("fetch it again".to_owned()),
        model,
        None,
    )
    .expect("the session resumes");
    assert_eq!(
        end_of(session).await.expect("the prompt runs"),
        EndReason::Completed
    );
    results(&scratch.lines())
        .last()
        .expect("the call has a result")
        .1
}

#[tokio::test]
async fn a_resume_allows_again_what_the_person_allowed() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        fetch_answering(&scratch, port, &["call_1"], Decision::Allowed).await;

        let refused = resume_fetching(&scratch, port, Policy::default()).await;

        assert_eq!(refused, Some(HostRefusal::PrivateAddress));
    })
    .await;
}

#[tokio::test]
async fn a_host_question_left_open_is_closed_with_its_call_and_the_record_still_opens() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let record = scratch.sessions().join(SESSION).join("record.jsonl");
        let call = |id: &str, command: String| Block::ToolCall {
            id: id.to_owned(),
            name: "shell".to_owned(),
            input: json!({ "command": command }),
        };
        let url = format!("http://localhost:{}/", port());
        let two_calls = reply(
            StopReason::ToolUse,
            vec![
                call("call_1", format!("curl -sS --noproxy '' {url}")),
                call("call_2", "true".to_owned()),
            ],
        );
        let mut session = open(
            scratch.setup(Policy::default()),
            ScriptedModel::new(vec![two_calls]),
            None,
        )
        .expect("the session opens");
        send(&session, Command::Message("fetch the page".to_owned())).await;
        next_host_question(&mut session.events).await;
        let cut_off = fs::read_to_string(&record).expect("the session has a record");
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        fs::write(&record, &cut_off).expect("the record can be cut");

        // The second time, the process stops again right after the first call was closed.
        for _ in 0..2 {
            let stopped =
                StoppedSession::open(&scratch.sessions(), SESSION).expect("the record opens");
            let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Ask);
            let mut session = reopen(stopped, setup, ScriptedModel::new(vec![done()]), None)
                .expect("the session opens again");
            send(&session, Command::CarryOn).await;
            assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
            send(&session, Command::Close).await;
            session.finish().await.expect("the session ends cleanly");

            let lines = scratch.lines();
            assert_eq!(decisions(&lines), [(Decision::Refused, DecidedBy::Cancel)]);
            assert_eq!(results(&lines).len(), 2);
            let text = fs::read_to_string(&record).expect("the session has a record");
            let closed = lines
                .iter()
                .position(|line| matches!(line.entry, Entry::ToolCallFinished { .. }))
                .expect("the first call is closed");
            let cut_off: String = text.split_inclusive('\n').take(closed + 1).collect();
            fs::write(&record, cut_off).expect("the record can be cut");
        }
    })
    .await;
}

#[tokio::test]
async fn a_session_opened_again_asks_about_a_new_host_and_not_about_an_allowed_one() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        let session = open(
            scratch.setup(Policy::default()),
            ScriptedModel::new(vec![]),
            None,
        )
        .expect("the session opens");
        session.finish().await.expect("the session ends cleanly");

        for (call, asked) in [("call_1", true), ("call_2", false)] {
            let stopped =
                StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
            let model = ScriptedModel::new(vec![fetch(call, port), done()]);
            let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Ask);
            let mut session = reopen(stopped, setup, model, None).expect("the session opens again");
            send(&session, Command::Message("fetch the page".to_owned())).await;
            if asked {
                let (call_id, hosts) = next_host_question(&mut session.events).await;
                assert_eq!(hosts, [format!("localhost:{port}")]);
                let decision = Decision::Allowed;
                send(&session, Command::Decide { call_id, decision }).await;
            }
            assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
            send(&session, Command::Close).await;
            session.finish().await.expect("the session ends cleanly");
        }

        assert_eq!(
            decisions(&scratch.lines()),
            [(Decision::Allowed, DecidedBy::Person)]
        );
    })
    .await;
}

#[tokio::test]
async fn a_resume_keeps_refusing_what_the_person_refused() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        fetch_answering(&scratch, port, &["call_1"], Decision::Refused).await;

        let refused = resume_fetching(&scratch, port, Policy::default()).await;

        assert_eq!(refused, Some(HostRefusal::NotAllowed));
    })
    .await;
}

#[tokio::test]
async fn a_refuse_rule_added_before_a_resume_wins_over_what_the_person_allowed() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        fetch_answering(&scratch, port, &["call_1"], Decision::Allowed).await;
        let policy = Policy {
            rules: vec![SourcedRule {
                rule: PolicyRule::RefusedHost("localhost".to_owned()),
                from: scratch.0.join("halter/policy.toml"),
            }],
            ..Policy::default()
        };

        let refused = resume_fetching(&scratch, port, policy).await;

        assert_eq!(refused, Some(HostRefusal::Rule));
    })
    .await;
}

/// A call that a rule of [`reviewed`] sends to the reviewer.
fn gated(id: &str) -> Result<ModelReply, ModelFailure> {
    reply(
        StopReason::ToolUse,
        vec![Block::ToolCall {
            id: id.to_owned(),
            name: "shell".to_owned(),
            input: json!({"command": "echo gated"}),
        }],
    )
}

/// A reviewer that allows the first call it is asked about, for a prompt that says to fetch the
/// page, with what records what it is asked.
pub(crate) fn allowing_reviewer(scratch: &Scratch) -> (Reviewer<ScriptedModel>, ScriptedModel) {
    let reviewer_model = ScriptedModel::new(vec![reply(
        StopReason::EndTurn,
        vec![Block::Text {
            text: "allow\nquote: fetch the page".to_owned(),
        }],
    )]);
    let reviewer = Reviewer {
        model: reviewer_model.clone(),
        profile_path: scratch.0.join("halter/reviewer.toml").display().to_string(),
        profile: Profile::from_toml(PROFILE).expect("the test profile is valid"),
        fallback: Fallback::Person,
        send_files: true,
        words_count: WordsCount::Always,
    };
    (reviewer, reviewer_model)
}

/// A session at the terminal with a reviewer, which allows a call [`gated`] when it is asked.
/// Returns what records what the reviewer is asked too.
fn reviewed(
    scratch: &Scratch,
    model: ScriptedModel,
) -> (OpenSessionHandle, PublicHosts, ScriptedModel) {
    let policy = Policy {
        rules: vec![SourcedRule {
            rule: PolicyRule::Ask(vec!["echo".to_owned(), "gated".to_owned()]),
            from: scratch.0.join("halter/policy.toml"),
        }],
        ..Policy::default()
    };
    let mut setup = scratch.setup(policy);
    setup.when_asked = WhenAsked::Review;
    let sandbox = setup.os_sandbox.as_ref();
    let public_hosts = sandbox.expect("the session has a sandbox").public_hosts();
    let (reviewer, reviewer_model) = allowing_reviewer(scratch);
    let session = open(setup, model, Some(reviewer)).expect("the session opens");
    (session, public_hosts, reviewer_model)
}

/// Answers the next question about hosts.
pub(crate) async fn decide_hosts(session: &mut OpenSessionHandle, decision: Decision) {
    let (call_id, _) = next_host_question(&mut session.events).await;
    send(session, Command::Decide { call_id, decision }).await;
}

#[tokio::test]
async fn a_reviewer_is_told_the_public_hosts_in_a_session_that_opens_again() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let policy = Policy {
            rules: vec![SourcedRule {
                rule: PolicyRule::Ask(vec!["echo".to_owned(), "gated".to_owned()]),
                from: scratch.0.join("halter/policy.toml"),
            }],
            public_hosts: vec!["uploads.example".to_owned()],
            ..Policy::default()
        };
        let first = open(
            scratch.setup(policy.clone()),
            ScriptedModel::new(vec![]),
            None,
        );
        let first = first.expect("the session opens");
        send(&first, Command::Close).await;
        first.finish().await.expect("the session ends cleanly");

        let (reviewer, reviewer_model) = allowing_reviewer(&scratch);
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let setup = resume_setup(&scratch, policy, WhenAsked::Review);
        let model = ScriptedModel::new(vec![gated("call_1"), done()]);
        let mut session = reopen(stopped, setup, model, Some(reviewer)).expect("it opens again");
        send(&session, Command::Message("fetch the page".to_owned())).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");

        let asked = format!("{:?}", reviewer_model.requests());
        assert!(asked.contains("uploads.example"), "{asked}");
    })
    .await;
}

#[tokio::test]
async fn a_reviewer_is_told_a_host_the_person_allowed() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        let model = ScriptedModel::new(vec![fetch("call_1", port), gated("call_2"), done()]);
        let (mut session, _, reviewer_model) = reviewed(&scratch, model);
        send(&session, Command::Message("fetch the page".to_owned())).await;
        decide_hosts(&mut session, Decision::Allowed).await;

        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        let asked = format!("{:?}", reviewer_model.requests());
        assert!(
            asked.contains(&format!(
                "It runs in a sandbox that reaches localhost:{port}."
            )),
            "{asked}"
        );
    })
    .await;
}

#[tokio::test]
async fn a_host_allowed_in_what_a_rewind_leaves_is_asked_about_again() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        let model = ScriptedModel::new(vec![
            fetch("call_1", port),
            done(),
            fetch("call_2", port),
            gated("call_3"),
            done(),
        ]);
        let (mut session, _, reviewer_model) = reviewed(&scratch, model);
        send(&session, Command::Message("fetch the page".to_owned())).await;
        decide_hosts(&mut session, Decision::Allowed).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);

        let to = RewindTo {
            target: 0,
            kind: RewindKind::Conversation,
            include: Include::default(),
        };
        send(&session, Command::Rewind(to)).await;
        send(&session, Command::Message("fetch the page".to_owned())).await;
        decide_hosts(&mut session, Decision::Refused).await;

        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        assert_eq!(
            results(&scratch.lines())[1].1,
            Some(HostRefusal::NotAllowed)
        );
        let asked = format!("{:?}", reviewer_model.requests());
        assert!(
            asked.contains("It runs in a sandbox that reaches no host."),
            "{asked}"
        );
    })
    .await;
}
