//! Runs sessions in the sandbox whose commands ask the proxy for a host it refuses, and checks
//! the question a person at the terminal is asked, what each answer does, and that a resume
//! allows again what the person allowed.

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::approval::{DecidedBy, Decision, Question};
use halter_core::clock::ManualClock;
use halter_core::credential_files::CredentialFiles;
use halter_core::event::{EndReason, Entry, Line};
use halter_core::gate_environment::GateEnvironment;
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::model::{
    Block, ModelFailure, ModelReply, Provider, ProviderContent, StopReason, Usage,
};
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::profile::Profile;
use halter_core::resume::{ResumeSetup, StoppedSession, resume};
use halter_core::sandbox::file_rules::{SessionPaths, WorkspaceAccess};
use halter_core::sandbox::session_sandbox::{SandboxProgram, SessionSandbox};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle, SessionSetup, open};
use halter_core::tool::output_file::OUTPUTS_FOLDER;
use halter_core::when_asked::WhenAsked;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::Receiver;

use crate::support::within_3_seconds;

const SESSION: &str = "example-host-question";

const PROFILE: &str = r#"
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
"#;

/// What the test server answers every request with.
const GREETING: &str = "made-up greeting";

/// Halter's home, a workspace and a home folder, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-host-question-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        // The sandbox shows the session's temporary folder at /tmp, so a scratch folder under
        // the real /tmp would mean something else inside it.
        let root = PathBuf::from("/var/tmp").join(name);
        for folder in ["work", "home", "halter/sessions"] {
            fs::create_dir_all(root.join(folder)).expect("the temporary folder is writable");
        }
        Scratch(root.canonicalize().expect("the folder was just made"))
    }

    fn sessions(&self) -> PathBuf {
        self.0.join("halter/sessions")
    }

    fn lines(&self) -> Vec<Line> {
        fs::read_to_string(self.sessions().join(SESSION).join("record.jsonl"))
            .expect("the session has a record")
            .lines()
            .map(|text| serde_json::from_str(text).expect("every line on disk is whole"))
            .collect()
    }

    /// The session's sandbox, under `policy`.
    fn sandbox(&self, policy: &Policy) -> SessionSandbox {
        let halter_home = self.0.join("halter");
        let temp = halter_home.join("temp").join(SESSION);
        let cache = halter_home.join("cache/work");
        for folder in [&temp, &cache] {
            fs::create_dir_all(folder).expect("Halter's home is writable");
        }
        let paths = SessionPaths {
            workspace: self.0.join("work"),
            temp,
            cache,
            home: self.0.join("home"),
            outputs: self.sessions().join(SESSION).join(OUTPUTS_FOLDER),
            sessions: self.sessions(),
            profile: halter_home.join("profile.toml"),
            halter_home,
        };
        SessionSandbox::new(
            program(),
            &paths,
            policy,
            &[],
            std::env::vars_os(),
            WorkspaceAccess::Writable,
        )
        .expect("the sandbox sets up")
    }

    fn setup(&self, policy: Policy) -> SessionSetup<ManualClock> {
        SessionSetup {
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
fn program() -> SandboxProgram {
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
fn program() -> SandboxProgram {
    SandboxProgram::Seatbelt {
        entry: PathBuf::from(env!("CARGO_BIN_EXE_halter")),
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

fn done() -> Result<ModelReply, ModelFailure> {
    reply(
        StopReason::EndTurn,
        vec![Block::Text {
            text: "Done.".to_owned(),
        }],
    )
}

/// A call that fetches the test server's page through the proxy. The sandbox tells clients to
/// go straight to this machine's own addresses, so curl is told to use the proxy for it too.
fn fetch(id: &str, server: SocketAddr) -> Result<ModelReply, ModelFailure> {
    reply(
        StopReason::ToolUse,
        vec![Block::ToolCall {
            id: id.to_owned(),
            name: "shell".to_owned(),
            input: json!({"command": format!("curl -sS --noproxy '' http://{server}/")}),
        }],
    )
}

/// A server on this machine that answers each request with [`GREETING`] and counts them.
async fn greeting_server() -> (SocketAddr, Arc<AtomicU32>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a loopback port is free");
    let address = listener
        .local_addr()
        .expect("a bound listener has an address");
    let answered = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&answered);
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = Vec::new();
            let mut byte = [0_u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            count.fetch_add(1, Ordering::Relaxed);
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{GREETING}",
                GREETING.len()
            );
            // A client that left early has nothing to read the answer.
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    (address, answered, task)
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
async fn prompt_end(events: &mut Receiver<Event>) -> EndReason {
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

async fn send(session: &OpenSessionHandle, command: Command) {
    session
        .commands
        .send(command)
        .await
        .expect("the session takes commands");
}

/// Each call's result text, by call id, in record order.
fn results(lines: &[Line]) -> Vec<(String, String)> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished {
                call_id, output, ..
            } => Some((call_id.clone(), output.clone())),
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

/// Runs a session at the terminal whose two calls fetch the server, answers the question
/// about the first call with `answer`, and closes the session.
async fn fetch_twice_answering(scratch: &Scratch, server: SocketAddr, answer: Decision) {
    let model = ScriptedModel::new(vec![
        fetch("call_1", server),
        fetch("call_2", server),
        done(),
    ]);
    let mut session =
        open(scratch.setup(Policy::default()), model, None).expect("the session opens");
    send(&session, Command::Message("fetch the page".to_owned())).await;
    let (call_id, hosts) = next_host_question(&mut session.events).await;
    assert_eq!(call_id, "call_1");
    assert_eq!(hosts, [server.to_string()]);
    send(
        &session,
        Command::Decide {
            call_id,
            decision: answer,
        },
    )
    .await;
    if answer == Decision::Refused {
        let (call_id, _) = next_host_question(&mut session.events).await;
        assert_eq!(call_id, "call_2");
        send(
            &session,
            Command::Decide {
                call_id,
                decision: Decision::Refused,
            },
        )
        .await;
    }
    assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
}

#[tokio::test]
async fn a_host_the_person_allows_is_reached_by_the_next_command() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let (server, answered, _server_task) = greeting_server().await;

        fetch_twice_answering(&scratch, server, Decision::Allowed).await;

        let lines = scratch.lines();
        let results = results(&lines);
        assert!(
            results[0].1.ends_with(&format!(
                "The user then allowed {server} for the rest of this session, so a command can \
                 reach them now."
            )),
            "{}",
            results[0].1
        );
        assert!(results[1].1.contains(GREETING), "{}", results[1].1);
        assert_eq!(answered.load(Ordering::Relaxed), 1);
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
async fn a_host_the_person_keeps_refusing_is_asked_about_again_and_never_reached() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let (server, answered, _server_task) = greeting_server().await;

        fetch_twice_answering(&scratch, server, Decision::Refused).await;

        let lines = scratch.lines();
        for (_, output) in results(&lines) {
            assert!(!output.contains("The user then allowed"), "{output}");
            assert!(!output.contains(GREETING), "{output}");
        }
        assert_eq!(answered.load(Ordering::Relaxed), 0);
        assert_eq!(
            decisions(&lines),
            [
                (Decision::Refused, DecidedBy::Person),
                (Decision::Refused, DecidedBy::Person)
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn a_stop_at_the_question_ends_the_prompt_after_the_calls_result() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let (server, _answered, _server_task) = greeting_server().await;
        let model = ScriptedModel::new(vec![fetch("call_1", server), done()]);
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

/// Resumes the session with one more prompt that fetches the server, under `policy`.
async fn resume_fetching(scratch: &Scratch, server: SocketAddr, policy: Policy) {
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
    let setup = ResumeSetup {
        limits: limits(),
        halter: build(),
        clock: clock(),
        os_sandbox: Some(scratch.sandbox(&policy)),
        policy,
        when_asked: WhenAsked::Wait,
        environment_names: vec!["PATH".to_owned()],
        gate_environment: GateEnvironment::default(),
        decision: None,
    };
    let model = ScriptedModel::new(vec![fetch("call_3", server), done()]);
    let session = resume(
        stopped,
        setup,
        Some("fetch it again".to_owned()),
        model,
        None,
    )
    .expect("the session resumes");
    assert_eq!(
        session.finish().await.expect("the prompt runs"),
        EndReason::Completed
    );
}

#[tokio::test]
async fn a_resume_allows_again_what_the_person_allowed() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let (server, answered, _server_task) = greeting_server().await;
        fetch_twice_answering(&scratch, server, Decision::Allowed).await;

        resume_fetching(&scratch, server, Policy::default()).await;

        let results = results(&scratch.lines());
        assert!(results[2].1.contains(GREETING), "{}", results[2].1);
        assert_eq!(answered.load(Ordering::Relaxed), 2);
    })
    .await;
}

#[tokio::test]
async fn a_refuse_rule_added_before_a_resume_wins_over_what_the_person_allowed() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let (server, answered, _server_task) = greeting_server().await;
        fetch_twice_answering(&scratch, server, Decision::Allowed).await;
        let policy = Policy {
            rules: vec![SourcedRule {
                rule: PolicyRule::RefusedHost(server.to_string()),
                from: scratch.0.join("halter/policy.toml"),
            }],
            ..Policy::default()
        };

        resume_fetching(&scratch, server, policy).await;

        let results = results(&scratch.lines());
        assert!(!results[2].1.contains(GREETING), "{}", results[2].1);
        assert!(
            results[2].1.contains("Halter's proxy refused"),
            "{}",
            results[2].1
        );
        assert_eq!(answered.load(Ordering::Relaxed), 1);
    })
    .await;
}
