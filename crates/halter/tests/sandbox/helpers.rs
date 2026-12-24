//! Runs sessions whose model asks a helper in the sandbox, and checks what the helper's commands
//! can reach and what the session keeps after it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process::Command as Program;
use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::StopCall;
use halter_core::approval::Decision;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use halter_core::extensions::{HookEnding, HookTime, SetHook};
use halter_core::grant_use::GrantUse;
use halter_core::helper::{Helper, HelperTool, SharedModel};
use halter_core::helper_run::HelperRole;
use halter_core::hook::{Hook, HookRun, RunHook, RunningHook};
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::network_use::{HostRefusal, NetworkUse};
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, SessionSetup, open};
use serde_json::{Value, json};

use crate::failed_snapshot::TOKEN;
use crate::host_question::{SESSION, Scratch, decide_hosts, done, port, prompt_end, reply, send};
use crate::server::NOT_WRITTEN;
use crate::support::within_3_seconds;

type Reply = Result<ModelReply, ModelFailure>;

fn calls(id: &str, tool: &str, input: Value) -> Reply {
    let call = Block::ToolCall {
        id: id.to_owned(),
        name: tool.to_owned(),
        input,
    };
    reply(StopReason::ToolUse, vec![call])
}

fn runs(id: &str, command: &str) -> Reply {
    calls(id, "shell", json!({"command": command}))
}

fn asks(id: &str) -> Reply {
    calls(id, "explore", json!({"question": "What is here?"}))
}

/// Asks the proxy for a host whose addresses are this machine's. A client in the sandbox goes
/// straight to `localhost` unless it is told not to.
fn fetch(port: u16) -> String {
    format!("curl -sS --noproxy '' http://localhost:{port}/")
}

/// `setup` with the tool `explore`, whose helper answers with `script`.
fn with_helper(setup: SessionSetup<ManualClock>, script: Vec<Reply>) -> SessionSetup<ManualClock> {
    let helper = Helper {
        role: HelperRole::Explorer,
        profile: setup.profile.clone(),
        model: SharedModel::new(ScriptedModel::new(script)),
        instructions: "Answer the question.".to_owned(),
        max_turns: 20,
    };
    let tool = HelperTool {
        name: "explore".to_owned(),
        description: "Ask about the code.".to_owned(),
        limit: Duration::from_mins(1),
        writes_workspace: false,
    };
    SessionSetup {
        added_tools: vec![tool.asking(helper)],
        ..setup
    }
}

/// Runs a session of one prompt whose model answers with `script`. The first `hosts` questions
/// about hosts are answered with a yes.
async fn run(setup: SessionSetup<ManualClock>, script: Vec<Reply>, hosts: usize) {
    let mut session = open(setup, ScriptedModel::new(script), None).expect("the session opens");
    send(&session, Command::Message("look around".to_owned())).await;
    for _ in 0..hosts {
        decide_hosts(&mut session, Decision::Allowed).await;
    }
    assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
}

struct CallResult {
    status: ToolStatus,
    output: String,
    network: NetworkUse,
}

impl CallResult {
    /// Why the proxy refused the call's host.
    fn refusal(&self) -> Option<HostRefusal> {
        self.network.refused.first().map(|refused| refused.reason)
    }
}

fn results(lines: Vec<Line>) -> Vec<CallResult> {
    let result = |line: Line| match line.entry {
        Entry::ToolCallFinished {
            status,
            output,
            network,
            ..
        } => Some(CallResult {
            status,
            output,
            network: network.map_or_default(|network| *network),
        }),
        _ => None,
    };
    lines.into_iter().filter_map(result).collect()
}

/// The results of the calls that the session's first helper made.
fn helper_results(scratch: &Scratch) -> Vec<CallResult> {
    let folder = scratch.sessions().join(SESSION).join("helpers");
    results(read_lines(&folder, "1").expect("the helper has a record"))
}

#[tokio::test]
async fn a_helper_writes_the_workspace_and_no_part_of_git_s_folder() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let work = scratch.0.join("work");
        let made = Program::new("git").args(["init", "-q"]).arg(&work).status();
        assert!(made.unwrap().success());
        let before = fs::read_to_string(work.join(".git/config")).unwrap();
        let command = "echo made > new.txt; git status --short; \
             for file in config index refs/new; do echo x >> .git/$file; done 2>&1; \
             mv .git was 2>&1";
        let setup = with_helper(
            scratch.setup(Policy::default()),
            vec![runs("h1", command), done()],
        );

        run(setup, vec![asks("call_1"), done()], 0).await;

        let output = &helper_results(&scratch)[0].output;
        assert!(output.contains("?? new.txt"), "{output}");
        assert!(output.matches(NOT_WRITTEN).count() >= 3, "{output}");
        assert!(work.join("new.txt").is_file());
        let after = fs::read_to_string(work.join(".git/config")).unwrap();
        assert_eq!(after, before);
    })
    .await;
}

#[tokio::test]
async fn a_helper_gets_none_of_the_sessions_credentials() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let mut setup = scratch.setup(Policy::default());
        let granted = setup.os_sandbox.take().unwrap().granting(
            &["CI_TOKEN".to_owned()],
            [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))],
            &BTreeMap::from([("CI_TOKEN".to_owned(), GrantUse::Free)]),
            &[],
        );
        setup.os_sandbox = Some(granted.unwrap());
        let command = "echo \"${CI_TOKEN:+it is set}.\"";
        let wants_it = json!({"command": command, "grants": ["CI_TOKEN"]});
        // A helper that comes by it all the same shows it to nobody.
        let spells_it = format!("printf '%s%s\\n' {} {}", &TOKEN[..9], &TOKEN[9..]);
        let setup = with_helper(
            setup,
            vec![
                calls("h1", "shell", wants_it.clone()),
                runs("h2", &spells_it),
                done(),
            ],
        );

        let script = vec![calls("call_1", "shell", wants_it), asks("call_2"), done()];
        run(setup, script, 0).await;

        let own = results(scratch.lines());
        assert!(own[0].output.contains("it is set."), "{}", own[0].output);
        let helpers = helper_results(&scratch);
        assert!(
            !helpers[0].output.contains("it is set."),
            "{}",
            helpers[0].output
        );
        assert!(!helpers[1].output.contains(TOKEN), "{}", helpers[1].output);
    })
    .await;
}

#[tokio::test]
async fn a_helper_asks_nobody_about_a_host_and_its_line_names_it() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let port = port();
        let setup = with_helper(
            scratch.setup(Policy::default()),
            vec![runs("h1", &fetch(port)), done()],
        );

        run(setup, vec![asks("call_1"), done()], 0).await;

        let lines = scratch.lines();
        let ended = lines.iter().find_map(|line| match &line.entry {
            Entry::HelperEnded { network, .. } => network.as_deref(),
            _ => None,
        });
        let refused = &ended.unwrap().refused[0];
        assert_eq!(refused.host, format!("localhost:{port}"));
        assert_eq!(refused.reason, HostRefusal::NotAllowed);
        let asked = |line: &Line| matches!(line.entry, Entry::ApprovalRequested { .. });
        assert!(!lines.iter().any(asked));
        let own = &results(lines)[0];
        assert_eq!(own.status, ToolStatus::Completed);
        assert_eq!(own.network, NetworkUse::default());
    })
    .await;
}

#[tokio::test]
async fn a_host_the_person_allowed_is_the_helpers_too_and_stays_the_sessions_after_it() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let fetch = fetch(port());
        let setup = with_helper(
            scratch.setup(Policy::default()),
            vec![runs("h1", &fetch), done()],
        );
        let script = vec![
            runs("call_1", &fetch),
            asks("call_2"),
            runs("call_3", &fetch),
            done(),
        ];

        run(setup, script, 1).await;

        // An allowed name's addresses are checked, and this machine's are refused.
        let private = Some(HostRefusal::PrivateAddress);
        let own = results(scratch.lines());
        assert_eq!(own[0].refusal(), Some(HostRefusal::NotAllowed));
        assert_eq!(helper_results(&scratch)[0].refusal(), private);
        assert_eq!(own[2].refusal(), private);
    })
    .await;
}

#[tokio::test]
async fn a_helper_reads_its_own_long_outputs_and_not_the_sessions() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let session = scratch.sessions().join(SESSION);
        let numbers = "seq 1 50000";
        let find = |folder: PathBuf| format!("cat {}/*.txt | grep -c 25000", folder.display());
        let setup = with_helper(
            scratch.setup(Policy::default()),
            vec![
                runs("h1", numbers),
                runs("h2", &find(session.join("helpers/1/outputs"))),
                runs("h3", &find(session.join("outputs"))),
                done(),
            ],
        );

        let script = vec![runs("call_1", numbers), asks("call_2"), done()];
        run(setup, script, 0).await;

        let own = fs::read_dir(session.join("outputs")).unwrap();
        assert!(own.count() > 0, "the session has a long output too");
        let helpers = helper_results(&scratch);
        assert!(helpers[1].output.contains("\n1\n"), "{}", helpers[1].output);
        assert!(helpers[2].output.contains("\n0\n"), "{}", helpers[2].output);
    })
    .await;
}

/// A hook that refuses every call.
#[derive(Debug)]
struct Refusing;

impl RunHook for Refusing {
    fn run<'a>(&'a self, _: &'a str, _: Duration, _: StopCall<'a>) -> RunningHook<'a> {
        let run = HookRun::silent(HookEnding::Exited { code: 2 });
        Box::pin(std::future::ready(run))
    }

    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn the_users_hooks_see_a_helpers_commands() {
    within_3_seconds(async {
        let scratch = Scratch::new();
        let hook = Hook {
            set: SetHook {
                when: HookTime::BeforeCall,
                tools: vec!["shell".to_owned()],
                command: vec!["refusing".to_owned()],
                pin_sha256: "77aa".to_owned(),
            },
            settings_sha256: "88bb".to_owned(),
            is_on: true,
            limit: Duration::from_secs(10),
            runner: Arc::new(Refusing),
        };
        let setup = SessionSetup {
            hooks: vec![hook],
            ..with_helper(
                scratch.setup(Policy::default()),
                vec![runs("h1", "echo made > new.txt"), done()],
            )
        };

        run(setup, vec![asks("call_1"), done()], 0).await;

        let status = helper_results(&scratch)[0].status;
        assert_eq!(status, ToolStatus::RefusedByBoundary);
        assert!(!scratch.0.join("work/new.txt").exists());
    })
    .await;
}
