//! Runs sessions whose model asks a helper in the sandbox, and checks what the helper's commands
//! can reach and what the session keeps after it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command as Program;
use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::StopCall;
use halter_core::approval::Decision;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, Line, SessionChange, SwitchedHook, ToolStatus};
use halter_core::extensions::{HookEnding, HookTime, SetHook};
use halter_core::grant_use::GrantUse;
use halter_core::helper::{Helper, HelperTool, SharedModel};
use halter_core::helper_run::HelperRole;
use halter_core::hook::{Hook, HookRun, RunHook, RunningHook};
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::network_use::{HostRefusal, NetworkUse};
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::resume::{StoppedSession, resume};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, SessionSetup, open};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::failed_snapshot::TOKEN;
use crate::free_port::port;
use crate::host_question::{
    SESSION, Scratch, decide_hosts, done, end_of, prompt_end, reply, resume_setup, send,
};
use crate::job_tool::ports::while_halter_looks;
use crate::on_a_thread::on_a_thread;
use crate::server::NOT_WRITTEN;
use crate::support::while_it_goes_on;

pub(crate) type Reply = Result<ModelReply, ModelFailure>;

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

pub(crate) fn asks(id: &str) -> Reply {
    calls(id, "explore", json!({"question": "What is here?"}))
}

/// Asks the proxy for a host whose addresses are this machine's. A client in the sandbox goes
/// straight to `localhost` unless it is told not to.
fn fetch(port: u16) -> String {
    format!("curl -sS --noproxy '' http://localhost:{port}/")
}

/// `setup` with the tool `explore`, whose helper answers with `script`.
fn with_helper(setup: SessionSetup<ManualClock>, script: Vec<Reply>) -> SessionSetup<ManualClock> {
    with_role(HelperRole::Explorer, setup, script)
}

/// The same with a helper of this `role`.
pub(crate) fn with_role(
    role: HelperRole,
    setup: SessionSetup<ManualClock>,
    script: Vec<Reply>,
) -> SessionSetup<ManualClock> {
    let helper = Helper {
        role,
        profile: setup.profile.clone(),
        model: SharedModel::new(ScriptedModel::new(script)),
        instructions: "Answer the question.".to_owned(),
        max_turns: 20,
    };
    let tool = HelperTool {
        name: "explore".to_owned(),
        description: "Ask about the code.".to_owned(),
        question: "Everything it has to know.".to_owned(),
        limit: Duration::from_mins(1),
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

pub(crate) struct CallResult {
    status: ToolStatus,
    pub(crate) output: String,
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
pub(crate) fn helper_results(scratch: &Scratch) -> Vec<CallResult> {
    let folder = scratch.sessions().join(SESSION).join("helpers");
    results(read_lines(&folder, "1").expect("the helper has a record"))
}

#[tokio::test]
async fn a_helper_writes_the_workspace_and_no_part_of_git_s_folder() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let work = scratch.0.join("work");
        let made = Program::new("git").args(["init", "-q"]).arg(&work).status();
        assert!(made.unwrap().success());
        let before = fs::read_to_string(work.join(".git/config")).unwrap();
        let command = "echo made > new.txt; git status --short; \
             for file in config index refs/new; do echo x >> .git/$file; done 2>&1; \
             mv .git was 2>&1";
        let setup = with_role(
            HelperRole::Inspector,
            scratch.setup(Policy::default()),
            vec![runs("h1", command), done()],
        );

        run(setup, vec![asks("call_1"), done()], 0).await;

        assert!(!cannot_write(&scratch));
        let output = &helper_results(&scratch)[0].output;
        assert!(output.contains("?? new.txt"), "{output}");
        assert!(output.matches(NOT_WRITTEN).count() >= 3, "{output}");
        assert!(work.join("new.txt").is_file());
        let after = fs::read_to_string(work.join(".git/config")).unwrap();
        assert_eq!(after, before);
    })
    .await;
}

/// Whether the record says that the session's first call could not change the workspace.
fn cannot_write(scratch: &Scratch) -> bool {
    let said = scratch.lines().iter().find_map(|line| match line.entry {
        Entry::ToolCallStarted {
            cannot_write_workspace,
            ..
        } => Some(cannot_write_workspace),
        _ => None,
    });
    said.expect("the session made a call")
}

#[tokio::test]
async fn an_explorer_can_change_nothing_in_the_workspace() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let work = scratch.0.join("work");
        fs::write(work.join("notes.txt"), "as it was").unwrap();
        let command = "echo x 2>&1 > new.txt; rm notes.txt 2>&1; cat notes.txt; \
             echo made > \"$TMPDIR/own.txt\" && cat \"$TMPDIR/own.txt\"";
        let setup = with_helper(
            scratch.setup(Policy::default()),
            vec![runs("h1", command), done()],
        );

        run(setup, vec![asks("call_1"), done()], 0).await;

        assert!(cannot_write(&scratch));
        let output = &helper_results(&scratch)[0].output;
        assert!(output.ends_with("as it wasmade\n"), "{output}");
        assert!(!work.join("new.txt").exists());
        assert!(work.join("notes.txt").is_file());
    })
    .await;
}

#[tokio::test]
async fn a_helper_has_no_folder_for_pages_and_its_session_has_one() {
    while_it_goes_on(async {
        for role in [HelperRole::Explorer, HelperRole::Inspector] {
            let scratch = Scratch::new();
            let folder = scratch.0.join("halter/pages/work/files");
            let write = |name: &str| {
                let file = folder.join(name);
                format!(
                    "echo \"[$HALTER_PAGES]\"; echo x 2>&1 > '{}'",
                    file.display()
                )
            };
            let setup = with_role(
                role,
                scratch.setup(Policy::default()),
                vec![runs("h1", &write("helper.md")), done()],
            );

            let script = vec![runs("call_1", &write("own.md")), asks("call_2"), done()];
            run(setup, script, 0).await;

            let own = &results(scratch.lines())[0].output;
            assert!(own.contains(&format!("[{}]", folder.display())), "{own}");
            let helper = &helper_results(&scratch)[0].output;
            assert!(helper.contains("[]\n"), "{role:?}: {helper}");
            assert!(folder.join("own.md").is_file());
            assert!(!folder.join("helper.md").exists(), "{role:?}");
        }
    })
    .await;
}

#[tokio::test]
async fn no_command_gets_the_key_of_a_helpers_model_that_the_policy_passes_on() {
    Box::pin(while_it_goes_on(async {
        // Cargo sets this one for each test.
        let key = "CARGO_PKG_VERSION";
        let policy = Policy {
            pass: vec![key.to_owned()],
            ..Policy::default()
        };
        let shows_it = format!("echo \"[${key}]\"");
        for (names_it, expected) in [(false, false), (true, true)] {
            let scratch = Scratch::new();
            let mut setup = scratch.setup(policy.clone());
            let own = setup.profile.clone();
            if names_it {
                setup.profile.model.api_key_env = Some(key.to_owned());
            }
            // The helper takes the profile of the setup, and the session keeps its own.
            let mut setup = with_helper(setup, vec![runs("h1", &shows_it), done()]);
            setup.profile = own;

            let script = vec![runs("call_1", &shows_it), asks("call_2"), done()];
            run(setup, script, 0).await;

            for result in [&results(scratch.lines())[0], &helper_results(&scratch)[0]] {
                let is_empty = result.output.contains("[]\n");
                assert_eq!(is_empty, expected, "{}", result.output);
            }
        }
    }))
    .await;
}

#[tokio::test]
async fn a_helper_gets_none_of_the_sessions_credentials() {
    while_it_goes_on(async {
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
        let refused = "lists the credential CI_TOKEN, which the user did not grant";
        assert!(helpers[0].output.contains(refused), "{}", helpers[0].output);
        assert!(!helpers[1].output.contains(TOKEN), "{}", helpers[1].output);
    })
    .await;
}

#[tokio::test]
async fn a_helper_asks_nobody_about_a_host_and_its_line_names_it() {
    while_it_goes_on(async {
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
    while_it_goes_on(async {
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
    while_it_goes_on(async {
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

/// A hook that lets every call go on.
#[derive(Debug)]
pub(crate) struct Allowing;

impl RunHook for Allowing {
    fn run<'a>(&'a self, _: &'a str, _: Duration, _: StopCall<'a>) -> RunningHook<'a> {
        let run = HookRun::silent(HookEnding::Exited { code: 0 });
        Box::pin(std::future::ready(run))
    }

    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

/// A hook that runs at this time of each shell call and refuses it.
pub(crate) fn hook(when: HookTime, is_on: bool) -> Hook {
    Hook {
        set: SetHook {
            when,
            tools: vec!["shell".to_owned()],
            command: vec!["refusing".to_owned()],
            pin_sha256: "77aa".to_owned(),
        },
        settings_sha256: "88bb".to_owned(),
        is_on,
        limit: Duration::from_secs(10),
        runner: Arc::new(Refusing),
    }
}

#[tokio::test]
async fn an_explorer_may_change_files_through_a_hook_after_its_commands() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let setup = SessionSetup {
            hooks: vec![hook(HookTime::AfterCall, true)],
            ..with_helper(scratch.setup(Policy::default()), vec![done()])
        };

        run(setup, vec![asks("call_1"), done()], 0).await;

        assert!(!cannot_write(&scratch));
    })
    .await;
}

#[tokio::test]
async fn a_hook_that_the_user_switches_on_while_a_helper_runs_sees_its_next_command() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let pipe = scratch.0.join("work/go-on");
        let made = Program::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let guard = hook(HookTime::BeforeCall, false);
        let setup = SessionSetup {
            hooks: vec![guard.clone()],
            ..with_helper(
                scratch.setup(Policy::default()),
                vec![runs("h1", "cat go-on"), runs("h2", "true"), done()],
            )
        };
        let script = ScriptedModel::new(vec![asks("call_1"), done()]);
        let mut session = open(setup, script, None).expect("the session opens");
        send(&session, Command::Message("look around".to_owned())).await;
        // It opens once the helper's first command reads from it.
        let opened = on_a_thread(|| fs::File::create(pipe));
        let go_on = opened.await.unwrap().unwrap();

        let switched = SwitchedHook {
            hook: guard.set,
            on: true,
        };
        let change = SessionChange {
            hooks: vec![switched],
            ..SessionChange::default()
        };
        send(&session, Command::Change(change)).await;
        while let Some(event) = session.events.recv().await {
            if let Event::Recorded(line) = event
                && matches!(line.entry, Entry::SessionChanged(_))
            {
                break;
            }
        }
        drop(go_on);

        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        let ran = helper_results(&scratch).into_iter();
        let statuses: Vec<ToolStatus> = ran.map(|result| result.status).collect();
        assert_eq!(
            statuses,
            [ToolStatus::Completed, ToolStatus::RefusedByBoundary]
        );
    })
    .await;
}

#[tokio::test]
async fn the_users_hooks_see_a_helpers_commands() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let hook = hook(HookTime::BeforeCall, true);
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

#[tokio::test]
async fn a_helper_that_was_cut_off_during_a_command_is_told_as_one_nobody_looked_after() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let helper = vec![runs("h1", "true"), done()];
        let setup = with_helper(scratch.setup(Policy::default()), helper);
        run(setup, vec![asks("call_1"), done()], 0).await;
        let session = scratch.sessions().join(SESSION);
        for (record, last) in [
            ("record.jsonl", "\"helper_started\""),
            ("helpers/1/record.jsonl", "\"tool_call_started\""),
        ] {
            let record = session.join(record);
            let text = fs::read_to_string(&record).unwrap();
            let end = text.find(last).unwrap();
            let line_end = end + text[end..].find('\n').unwrap() + 1;
            fs::write(&record, &text[..line_end]).unwrap();
        }

        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
        let resumed = resume(stopped, setup, None, ScriptedModel::new(vec![done()]), None);
        end_of(resumed.unwrap()).await.unwrap();

        let told: Vec<_> = scratch
            .lines()
            .into_iter()
            .filter_map(|line| match line.entry {
                Entry::GitChecked { call_id, findings } => Some((call_id, findings.not_looked)),
                _ => None,
            })
            .collect();
        let why = "Halter stopped while it ran".to_owned();
        assert_eq!(told, [(Some("call_1".to_owned()), Some(why))]);
    })
    .await;
}

#[tokio::test]
async fn what_a_helper_plants_in_a_nested_repository_is_told_in_the_session_too() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        // The sandbox maps root to another user, who must still be able to use the folder.
        let open = fs::Permissions::from_mode(0o777);
        fs::set_permissions(scratch.0.join("work"), open).unwrap();
        let plant = "mkdir -p lib/.git/objects lib/.git/refs && echo x > lib/.git/HEAD && \
                     printf '[core]\\n\\tpager = ./planted\\n' > lib/.git/config";
        let helper = vec![runs("h1", plant), done()];
        let setup = with_role(
            HelperRole::Inspector,
            scratch.setup(Policy::default()),
            helper,
        );
        run(setup, vec![asks("call_1"), done()], 0).await;
        let told: Vec<_> = scratch
            .lines()
            .into_iter()
            .filter_map(|line| match line.entry {
                Entry::GitChecked { call_id, findings } => Some((call_id, findings)),
                _ => None,
            })
            .collect();
        let [(Some(call), findings)] = &told[..] else {
            panic!("one line for the call: {told:?}");
        };
        assert_eq!(call, "call_1");
        assert_eq!(findings.undone[0].names, ["core.pager"]);
    })
    .await;
}

/// Serves a page to one client after another on the port that it is given.
const SERVER: &str = "\
import socket, sys
server = socket.create_server(('127.0.0.1', int(sys.argv[1])))
while True:
    client = server.accept()[0]
    client.recv(4096)
    client.sendall(b'HTTP/1.0 200 OK\\r\\n\\r\\nhi')
    client.close()
";

/// A server can do for a helper what the helper itself may not, such as change a file.
#[tokio::test]
async fn a_helper_does_not_reach_the_port_of_a_job() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let port = port();
        fs::write(scratch.0.join("work/serve.py"), SERVER).unwrap();
        let serve = format!("exec python3 serve.py {port}");
        let start = json!({"action": "start", "command": serve, "ports": [port]});
        let ask = format!("curl -sS -o page http://localhost:{port}/ 2> why; echo $?");
        let own_folder = format!("cd \"$TMPDIR\"; {ask}");
        let setup = SessionSetup {
            job_tool: true,
            ..with_helper(
                scratch.setup(Policy::default()),
                vec![runs("h1", &own_folder), done()],
            )
        };
        let script = vec![
            calls("call_1", "job", start),
            asks("call_2"),
            runs("call_3", &own_folder),
            done(),
        ];

        let clock = setup.clock.clone();

        while_halter_looks(&clock, Box::pin(run(setup, script, 0))).await;

        // curl's own number for a port on which nobody listens.
        assert_eq!(helper_results(&scratch)[0].output, "exit code 0\n7\n");
        assert_eq!(results(scratch.lines())[2].output, "exit code 0\n0\n");
    })
    .await;
}
