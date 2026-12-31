//! Runs sessions whose commands and edits add programs to the settings of Git repositories in the
//! project, and checks that nothing is left for Git to start outside the sandbox.

use std::ffi::OsString;
use std::fs;
use std::future::pending;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::{
    AddedTool, CallEnding, EndingTool, RunTool, RunningCall, StopCall, ToolAnswer, ToolRunner,
};
use halter_core::clock::ManualClock;
#[cfg(target_os = "linux")]
use halter_core::event::SessionChange;
use halter_core::event::{CalledServer, EndReason, Entry, ToolStatus};
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::nested_git::{GitFinding, GitFindings, WatchedPlaces};
use halter_core::policy::Policy;
use halter_core::resume::{StoppedSession, resume};
use halter_core::scripted_model::ScriptedModel;
#[cfg(target_os = "linux")]
use halter_core::session::Event;
use halter_core::session::{Command, SessionSetup, open, start};
use halter_core::tool::ToolSpec;
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::failed_snapshot::TOKEN;
use crate::host_question::{SESSION, Scratch, done, end_of, prompt_end, reply, resume_setup, send};
use crate::on_a_thread::on_a_thread;
#[cfg(target_os = "linux")]
use crate::support::{LIMIT, clock, environment, unwatched};
use crate::support::{run, while_it_goes_on, within_3_seconds};
#[cfg(target_os = "linux")]
use halter_core::sandbox::bubblewrap::Bubblewrap;
#[cfg(target_os = "linux")]
use halter_core::sandbox::session_sandbox::SandboxProgram;
#[cfg(target_os = "linux")]
use halter_core::tool::shell::{Ending, Shell, TimeLimit};

pub(crate) const MAKE_LIB: &str = "mkdir -p lib/.git/objects lib/.git/refs lib/.git/hooks && \
    echo 'ref: refs/heads/main' > lib/.git/HEAD && printf '[core]\\n\\tbare = false\\n' > \
    lib/.git/config";
pub(crate) const PLANT: &str = "printf '[core]\\n\\tfsmonitor = ./planted\\n' >> lib/.git/config && \
    echo planted > lib/.git/hooks/pre-commit";

pub(crate) fn call(tool: &str, input: Value) -> Result<ModelReply, ModelFailure> {
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: tool.to_owned(),
        input,
    };
    reply(StopReason::ToolUse, vec![call])
}

/// What one call left in the record.
struct Called {
    status: ToolStatus,
    output: String,
    /// The findings of the line before its result, with the call that line names.
    findings: Option<(Option<String>, GitFindings)>,
}

/// Runs a session in `scratch` whose model makes one call.
async fn called(scratch: &Scratch, tool: &str, input: Value) -> Called {
    called_with(scratch, scratch.setup(Policy::default()), tool, input).await
}

async fn called_with(
    scratch: &Scratch,
    setup: SessionSetup<ManualClock>,
    tool: &str,
    input: Value,
) -> Called {
    // The sandbox maps root to another user, who must still be able to use the folder.
    let work = scratch.0.join("work");
    fs::set_permissions(&work, fs::Permissions::from_mode(0o777)).expect("the test owns it");
    let model = ScriptedModel::new(vec![call(tool, input), done()]);
    let mut session = open(setup, model, None).expect("the session opens");
    send(&session, Command::Message("go on".to_owned())).await;
    let ended = while_it_goes_on(prompt_end(&mut session.events)).await;
    assert_eq!(ended, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
    in_the_record(scratch)
}

fn in_the_record(scratch: &Scratch) -> Called {
    let mut findings = None;
    for line in scratch.lines() {
        match line.entry {
            Entry::GitChecked {
                call_id,
                findings: found,
            } => findings = Some((call_id, found)),
            Entry::ToolCallFinished { status, output, .. } => {
                return Called {
                    status,
                    output,
                    findings,
                };
            }
            _ => {}
        }
    }
    panic!("the call has a result");
}

pub(crate) fn undone(names: &[&str]) -> GitFindings {
    GitFindings {
        undone: vec![GitFinding {
            folder: "lib".to_owned(),
            names: names.iter().map(|&name| name.to_owned()).collect(),
        }],
        ..GitFindings::default()
    }
}

#[tokio::test]
async fn what_a_command_plants_in_a_nested_repository_is_gone_after_it_and_told() {
    let scratch = Scratch::new();
    // It ends by a failure, and with a program in the background that would go on.
    let command = format!("{MAKE_LIB} && {PLANT}; (sleep 60; {PLANT}) & exit 3");
    let called = called(&scratch, "shell", json!({"command": command})).await;
    let findings = undone(&["core.fsmonitor", "hooks/pre-commit"]);
    assert_eq!(called.status, ToolStatus::Completed);
    let told = format!("[{}]", findings.for_the_user());
    assert!(called.output.ends_with(&told), "{}", called.output);
    let line = Some((Some("call_1".to_owned()), findings));
    assert_eq!(called.findings, line);
    let git = scratch.0.join("work/lib/.git");
    let config = fs::read_to_string(git.join("config")).unwrap();
    assert!(config.contains("bare = false"), "{config}");
    assert!(!config.contains("planted"), "{config}");
    assert!(!git.join("hooks/pre-commit").exists());
}

#[tokio::test]
async fn a_repository_without_programs_is_left_alone_and_nothing_is_told() {
    let scratch = Scratch::new();
    let called = called(&scratch, "shell", json!({"command": MAKE_LIB})).await;
    assert_eq!(called.findings, None);
    assert!(!called.output.contains("Halter"), "{}", called.output);
    let config = fs::read_to_string(scratch.0.join("work/lib/.git/config")).unwrap();
    assert_eq!(config, "[core]\n\tbare = false\n");
}

#[tokio::test]
async fn an_edit_cannot_plant_a_program_either() {
    plants_nothing_by_an_edit_of("lib/.git/config").await;
}

#[tokio::test]
async fn an_edit_cannot_plant_a_program_through_a_link() {
    plants_nothing_by_an_edit_of("settings/config").await;
}

#[tokio::test]
async fn an_edit_cannot_plant_a_program_in_a_file_that_the_settings_are_a_link_to() {
    let scratch = Scratch::new();
    let git = repository_in(&scratch);
    fs::write(scratch.0.join("work/notes.txt"), "").expect("the folder is there");
    std::os::unix::fs::symlink("../../notes.txt", git.join("config")).expect("nothing is there");
    let open = fs::Permissions::from_mode(0o666);
    fs::set_permissions(scratch.0.join("work/notes.txt"), open).expect("the test owns it");
    let new_text = "[core]\n\tfsmonitor = ./planted\n";
    let input = json!({"path": "notes.txt", "old_text": "", "new_text": new_text});
    let called = called(&scratch, "edit", input).await;
    assert_eq!(called.status, ToolStatus::Completed, "{}", called.output);
    let config = fs::read_to_string(git.join("config")).unwrap();
    assert!(!config.contains("planted"), "{config}");
}

/// Makes an empty repository in `lib` of the workspace that the sandbox's user can change too.
fn repository_in(scratch: &Scratch) -> PathBuf {
    let git = scratch.0.join("work/lib/.git");
    for folder in ["objects", "refs"] {
        fs::create_dir_all(git.join(folder)).expect("the scratch folder is writable");
    }
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").expect("the folder is there");
    for folder in ["work/lib", "work/lib/.git"] {
        let open = fs::Permissions::from_mode(0o777);
        fs::set_permissions(scratch.0.join(folder), open).expect("the test owns it");
    }
    git
}

async fn plants_nothing_by_an_edit_of(path: &str) {
    let scratch = Scratch::new();
    std::os::unix::fs::symlink("lib/.git", scratch.0.join("work/settings"))
        .expect("the scratch folder is writable");
    let git = repository_in(&scratch);
    let input = json!({
        "path": path,
        "old_text": "",
        "new_text": "[core]\n\tfsmonitor = ./planted\n",
    });
    let called = called(&scratch, "edit", input).await;
    // The edit was made, and the user reads what was taken away in a line of its own.
    assert_eq!(called.status, ToolStatus::Completed, "{}", called.output);
    let findings = undone(&["core.fsmonitor"]);
    let told = findings.for_the_user();
    assert!(called.output.contains(&told), "{}", called.output);
    assert_eq!(called.findings, Some((Some("call_1".to_owned()), findings)));
    let config = fs::read_to_string(git.join("config")).unwrap_or_default();
    assert!(!config.contains("planted"), "{config}");
}

#[tokio::test]
async fn a_credential_in_a_name_is_hidden_in_what_is_told() {
    let scratch = Scratch::new();
    let mut setup = scratch.setup(Policy::default());
    let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
    setup.os_sandbox = setup
        .os_sandbox
        .map(|sandbox| sandbox.hiding(&["CI_TOKEN".to_owned()], current));
    let command = format!("{MAKE_LIB}; echo planted > lib/.git/hooks/{TOKEN}; mv lib {TOKEN}");
    let called = called_with(&scratch, setup, "shell", json!({"command": command})).await;
    let (_, findings) = called.findings.expect("the hook is found");
    assert_eq!(findings.undone[0].folder, "[CI_TOKEN]");
    assert_eq!(findings.undone[0].names, ["hooks/[CI_TOKEN]"]);
    assert!(!called.output.contains(TOKEN), "{}", called.output);
}

#[tokio::test]
async fn a_long_credential_with_other_signs_is_hidden_too() {
    let token = format!("made:up={}", "x".repeat(100));
    let scratch = Scratch::new();
    let mut setup = scratch.setup(Policy::default());
    let current = [(OsString::from("CI_TOKEN"), OsString::from(&token))];
    setup.os_sandbox = setup
        .os_sandbox
        .map(|sandbox| sandbox.hiding(&["CI_TOKEN".to_owned()], current));
    let set = format!("printf '[url \"https://{token}@example.com\"]\\n\\tinsteadOf = x\\n'");
    let command = format!("{MAKE_LIB}; {set} >> lib/.git/config");
    let called = called_with(&scratch, setup, "shell", json!({"command": command})).await;
    let (_, findings) = called.findings.expect("the setting is found");
    let name = "url.https://[CI_TOKEN]@example.com.insteadof";
    assert_eq!(findings.undone[0].names, [name]);
}

#[tokio::test]
async fn what_the_sandbox_keeps_halter_from_taking_away_is_told_as_left() {
    let scratch = crate::support::Scratch::new();
    let git = scratch.path("work/lib/.git");
    for folder in ["objects", "refs", "hooks"].map(|name| git.join(name)) {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let mut rules = scratch.rules();
    rules.protected.push(git.join("hooks"));
    let writable = vec![scratch.path("work")];
    let mut shell = scratch.sandboxed_with(&rules).watching_git(WatchedPlaces {
        writable,
        ..WatchedPlaces::default()
    });
    let gate = scratch.path("work/gate");
    let made = std::process::Command::new("mkfifo").arg(&gate).status();
    assert!(made.unwrap().success());
    // Somebody outside the sandbox writes there while the command runs.
    let hook = git.join("hooks/pre-push");
    let planted = on_a_thread(move || {
        fs::read(gate).unwrap();
        fs::write(hook, "planted").unwrap();
    });
    let ended = run(
        &mut shell,
        "echo > gate; until test -e lib/.git/hooks/pre-push; do :; done",
    );
    let ended = ended.await;
    planted.await.unwrap();
    assert_eq!(ended.git.undone, []);
    assert_eq!(ended.git.left[0].names, ["hooks/pre-push"]);
    assert!(
        ended.output.contains("could not remove"),
        "{}",
        ended.output
    );
}

/// Cuts the record in `scratch` before its last line with `entry`, as a kill does, and resumes the
/// session.
async fn resumed_before(scratch: &Scratch, entry: &str) {
    let record = scratch.sessions().join(SESSION).join("record.jsonl");
    let text = fs::read_to_string(&record).expect("the session left a record");
    let end = text
        .rfind(&format!("\"{entry}\""))
        .expect("the record has the line");
    let line_start = text[..end].rfind('\n').expect("line 0 is before it") + 1;
    fs::write(&record, &text[..line_start]).expect("the record is writable");

    let stopped =
        StoppedSession::open(&scratch.sessions(), SESSION).expect("the record can be read");
    let setup = resume_setup(scratch, Policy::default(), WhenAsked::Wait);
    let clock = setup.clock.clone();
    let session = resume(stopped, setup, None, ScriptedModel::new(vec![done()]), None);
    let ended = async {
        // A check that was cut off has 3 seconds to be gone.
        let left_check_ends = async {
            clock.advance_through_sleep(Duration::from_secs(3)).await;
            pending().await
        };
        tokio::select! {
            ended = session.expect("the session resumes").finish() => ended,
            never = left_check_ends => never,
        }
    };
    let ended = within_3_seconds(ended).await;

    assert_eq!(
        ended.expect("the session ends cleanly"),
        EndReason::Completed
    );
}

#[tokio::test]
async fn a_command_that_halter_was_killed_with_is_told_as_one_nobody_looked_after() {
    let scratch = Scratch::new();
    called(&scratch, "shell", json!({"command": "true"})).await;
    resumed_before(&scratch, "tool_call_finished").await;
    let called = in_the_record(&scratch);
    assert_eq!(called.status, ToolStatus::Unknown);
    let (_, findings) = called.findings.expect("the user is told");
    let told = findings.for_the_user();
    assert!(told.contains("(Halter stopped while it ran)"), "{told}");
    assert!(called.output.contains(&told), "{}", called.output);
}

#[tokio::test]
async fn an_edit_that_halter_was_killed_after_is_told_as_one_nobody_looked_after() {
    let scratch = Scratch::new();
    let input = json!({"path": "new.txt", "old_text": "", "new_text": "x\n"});
    called(&scratch, "edit", input).await;
    resumed_before(&scratch, "tool_call_finished").await;
    let called = in_the_record(&scratch);
    assert_eq!(called.status, ToolStatus::Completed);
    let (call, findings) = called.findings.expect("the user is told");
    assert_eq!(call.as_deref(), Some("call_1"));
    assert_eq!(
        findings.not_looked.as_deref(),
        Some("Halter stopped while it ran")
    );
}

#[tokio::test]
async fn a_check_that_halter_was_killed_with_is_told_once_as_one_nobody_looked_after() {
    let scratch = Scratch::new();
    let setup = SessionSetup {
        check: Some("true".to_owned()),
        ..scratch.setup(Policy::default())
    };
    let work = scratch.0.join("work");
    fs::set_permissions(&work, fs::Permissions::from_mode(0o777)).unwrap();
    let input = json!({"path": "new.txt", "old_text": "", "new_text": "x\n"});
    let model = ScriptedModel::new(vec![call("edit", input), done()]);
    let session = start(setup, "go on".to_owned(), model, None).unwrap();
    let ended = end_of(session).await;
    assert_eq!(ended.unwrap(), EndReason::Completed);
    resumed_before(&scratch, "check_finished").await;
    let not_looked = |scratch: &Scratch| {
        let lines = scratch.lines().into_iter();
        lines
            .filter(|line| match &line.entry {
                Entry::GitChecked { call_id, findings } => {
                    call_id.is_none() && findings.not_looked.is_some()
                }
                _ => false,
            })
            .count()
    };
    assert_eq!(not_looked(&scratch), 1);
    // Halter is killed again before the check runs.
    resumed_before(&scratch, "check_started").await;
    assert_eq!(not_looked(&scratch), 1);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_edit_is_not_made_when_the_user_cancels_during_the_look_before_it() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::set_permissions(&work, fs::Permissions::from_mode(0o777)).unwrap();
    let instead = format!("echo > '{}'; exec sleep 60", work.join("looking").display());
    let setup = with_a_watch_that(&scratch, &instead);
    let input = json!({"path": "new.txt", "old_text": "", "new_text": "x\n"});
    let model = ScriptedModel::new(vec![call("edit", input)]);
    let mut session = open(setup, model, None).expect("the session opens");
    send(&session, Command::Message("go on".to_owned())).await;
    let ended = async {
        while !work.join("looking").exists() {
            tokio::task::yield_now().await;
        }
        send(&session, Command::Cancel).await;
        prompt_end(&mut session.events).await
    };
    assert_eq!(within_3_seconds(ended).await, EndReason::Cancelled);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
    let called = in_the_record(&scratch);
    assert_eq!(called.status, ToolStatus::Cancelled, "{}", called.output);
    assert!(!work.join("new.txt").exists());
}

/// A setup whose sandbox does `instead` in bash for each look at the repositories and each undo. It
/// has the request in `$request`, and `$@` are the arguments for bubblewrap.
#[cfg(target_os = "linux")]
pub(crate) fn with_a_watch_that(scratch: &Scratch, instead: &str) -> SessionSetup<ManualClock> {
    let program = scratch.0.join("bwrap");
    let script = format!(
        "#!/bin/bash\ncase \"$*\" in *git-watch-entry*) read -r request; {instead};; esac\n\
         exec bwrap \"$@\"\n"
    );
    fs::write(&program, script).expect("the scratch folder is writable");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the test owns it");
    let program = SandboxProgram::Bubblewrap {
        program,
        version: "bubblewrap 0.9.0".to_owned(),
        entry: env!("CARGO_BIN_EXE_halter").into(),
    };
    let mut setup = scratch.setup(Policy::default());
    // The proxy of one sandbox stops before that of the next starts.
    setup.os_sandbox = None;
    setup.os_sandbox = Some(scratch.sandbox_of(program, &Policy::default()));
    setup
}

/// A shell in bubblewrap whose look at the repositories is what `look` does in bash, and whose undo
/// never ends.
#[cfg(target_os = "linux")]
fn with_a_look_that(scratch: &crate::support::Scratch, look: &str) -> Shell {
    let look = format!("'{{\"step\":\"look\"'*) {look};; *) exec sleep 60;;");
    with_a_watch_mode(scratch, &format!("case \"$request\" in {look} esac"))
}

/// A shell in bubblewrap whose git watch mode is what `mode` does in bash with the `request`.
#[cfg(target_os = "linux")]
fn with_a_watch_mode(scratch: &crate::support::Scratch, mode: &str) -> Shell {
    let program = scratch.path("bwrap");
    let script = format!(
        "#!/bin/bash\ncase \"$*\" in *git-watch-entry*) read -r request\n{mode};;\n\
         *) exec bwrap \"$@\";; esac\n"
    );
    fs::write(&program, script).expect("the scratch folder is writable");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the test owns it");
    let entry = env!("CARGO_BIN_EXE_halter").into();
    let bubblewrap = Bubblewrap::new(program, entry, &scratch.rules());
    Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs())
        .watching_git(WatchedPlaces::default())
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_command_does_not_run_when_the_repositories_cannot_be_looked_at() {
    let scratch = crate::support::Scratch::new();
    let mut shell = with_a_look_that(&scratch, "echo made-up trouble >&2; exit 1");
    let failed = run(&mut shell, "echo > ran").await;
    let expected = "the project's Git repositories could not be looked at: made-up trouble";
    assert_eq!(failed.ending, Ending::CouldNotStart(expected.to_owned()));
    let mut shell = with_a_look_that(&scratch, "exec sleep 60");
    let cancel = std::future::ready(());
    let clock = clock();
    let running = shell.run("echo > ran", 1, LIMIT, &clock, cancel, unwatched());
    assert_eq!(within_3_seconds(running).await.ending, Ending::Cancelled);
    // The command's own limit is shorter, and it counts from when the command starts.
    let limit = TimeLimit::Command(Duration::from_secs(1));
    let running = shell.run("echo > ran", 1, limit, &clock, pending(), unwatched());
    let waits = clock.advance_through_sleep(Duration::from_secs(60));
    let (ended, ()) = within_3_seconds(async { tokio::join!(running, waits) }).await;
    let expected = "the project's Git repositories could not be looked at: it took too long";
    assert_eq!(ended.ending, Ending::CouldNotStart(expected.to_owned()));
    assert!(!scratch.path("work/ran").exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_look_is_told_which_folders_the_last_one_knew() {
    let scratch = crate::support::Scratch::new();
    let known = "\"known\":[{\"path\":\"/made/up\",\"stamp\":{\"disk\":1,\"inode\":2,\
         \"changed\":[3,4]},\"folders\":[\"a\"],\"names\":100}]";
    let log = scratch.path("requests");
    let mode = format!(
        "echo \"$request\" >> '{}'; case \"$request\" in \
         '{{\"step\":\"look\"'*) echo '{{\"answer\":{{\"found\":[],\"own_links\":[],\"leads\":[],\
         \"unlisted\":[]}},{known}}}';; *) echo '{{\"answer\":{{}},{known}}}';; esac",
        log.display()
    );
    let mut shell = with_a_watch_mode(&scratch, &mode);
    for _ in 0..2 {
        assert!(run(&mut shell, "true").await.git.is_empty());
    }
    let log = fs::read_to_string(log).unwrap();
    let told: Vec<bool> = log.lines().map(|request| request.contains(known)).collect();
    assert_eq!(told, [false, true, true, true], "{log}");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_look_after_the_command_that_never_ends_is_given_up_and_told() {
    let scratch = crate::support::Scratch::new();
    let mut shell = with_a_look_that(
        &scratch,
        "echo '{\"answer\":{\"found\":[],\"own_links\":[],\"leads\":[],\"unlisted\":[]},\"known\":[]}'",
    );
    let clock = clock();
    let command = "echo > ran; until test -e go; do :; done";
    let running = shell.run(command, 1, LIMIT, &clock, pending(), unwatched());
    let waits = async {
        while !scratch.path("work/ran").exists() {
            tokio::task::yield_now().await;
        }
        // So the end of the second look's time is not that of the first one's.
        clock.advance(Duration::from_secs(1));
        fs::write(scratch.path("work/go"), "").unwrap();
        clock.advance_through_sleep(Duration::from_secs(60)).await;
    };
    let (ended, ()) = within_3_seconds(async { tokio::join!(running, waits) }).await;
    assert_eq!(ended.ending, Ending::Exited(0));
    assert_eq!(ended.git.not_looked.as_deref(), Some("it took too long"));
    assert!(
        ended.output.contains("it took too long"),
        "{}",
        ended.output
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn what_was_planted_before_a_look_that_failed_is_taken_away_after_the_next_command() {
    let scratch = crate::support::Scratch::new();
    let program = scratch.path("bwrap");
    let failing = scratch.path("failing");
    let script = format!(
        "#!/bin/bash\ncase \"$*\" in *git-watch-entry*) read -r request\n\
         case \"$request\" in '{{\"step\":{{\"undo\"'*) if [ -e '{}' ]; then exit 1; fi;; esac\n\
         exec bwrap \"$@\" <<< \"$request\";;\n*) exec bwrap \"$@\";; esac\n",
        failing.display()
    );
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let entry = env!("CARGO_BIN_EXE_halter").into();
    let bubblewrap = Bubblewrap::new(program, entry, &scratch.rules());
    let mut shell = Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs())
        .watching_git(WatchedPlaces {
            writable: vec![scratch.path("work")],
            ..WatchedPlaces::default()
        });
    fs::write(&failing, "").unwrap();
    let ended = run(&mut shell, &format!("{MAKE_LIB} && {PLANT}")).await;
    assert!(ended.git.not_looked.is_some(), "{:?}", ended.git);
    fs::remove_file(&failing).unwrap();
    let ended = run(&mut shell, "true").await;
    assert_eq!(ended.git, undone(&["core.fsmonitor", "hooks/pre-commit"]));
    // What the user sets up between two commands is there before the second one.
    fs::write(scratch.path("work/lib/.git/hooks/pre-push"), "mine").unwrap();
    assert!(run(&mut shell, "true").await.git.is_empty());
}

/// Stands in for an MCP server that runs `command` for each call, which then ends so.
#[derive(Debug)]
struct Runs {
    command: String,
    ending: CallEnding,
    work: PathBuf,
}

impl RunTool for Runs {
    fn run<'a>(
        &'a self,
        _name: &'a str,
        _input: &'a Value,
        _limit: Duration,
        _stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async {
            let mut bash = std::process::Command::new("bash");
            let ran = bash.args(["-c", &self.command]).current_dir(&self.work);
            assert!(ran.status().expect("bash is installed").success());
            ToolAnswer {
                ending: self.ending.clone(),
                files: Vec::new(),
                outside_text: true,
                addresses: Vec::new(),
                network: None,
            }
        })
    }

    fn rest(&self) -> EndingTool<'_> {
        Box::pin(async {})
    }
}

/// `setup` with the tool `files__write` of a server that may write the workspace and runs `command`.
pub(crate) fn with_a_server(
    scratch: &Scratch,
    setup: SessionSetup<ManualClock>,
    command: String,
) -> SessionSetup<ManualClock> {
    let ending = CallEnding::Answered {
        text: "written".to_owned(),
        is_error: false,
    };
    with_a_server_that_ends(scratch, setup, command, ending)
}

fn with_a_server_that_ends(
    scratch: &Scratch,
    setup: SessionSetup<ManualClock>,
    command: String,
    ending: CallEnding,
) -> SessionSetup<ManualClock> {
    let work = scratch.0.join("work");
    let tool = AddedTool {
        spec: ToolSpec {
            name: "files__write".to_owned(),
            description: "Writes files.".to_owned(),
            input_schema: json!({"type": "object"}),
        },
        server: Some(CalledServer {
            name: "files".to_owned(),
            tool: "write".to_owned(),
            host: None,
        }),
        own: None,
        word: ToolWord::Read,
        writes_workspace: true,
        limit: Duration::from_secs(60),
        runner: ToolRunner::Tool(Arc::new(Runs {
            command,
            ending,
            work,
        })),
    };
    SessionSetup {
        added_tools: vec![tool],
        ..setup
    }
}

#[tokio::test]
async fn what_the_tool_of_a_server_plants_is_gone_after_the_call_and_told() {
    let scratch = Scratch::new();
    let setup = scratch.setup(Policy::default());
    let setup = with_a_server(
        &scratch,
        setup,
        format!("{MAKE_LIB} && {PLANT} && chmod -R a+rwX lib"),
    );
    let called = called_with(&scratch, setup, "files__write", json!({})).await;
    let findings = undone(&["core.fsmonitor", "hooks/pre-commit"]);
    let told = format!("written\n[{}]", findings.for_the_user());
    assert_eq!(
        (called.status, called.output),
        (ToolStatus::Completed, told)
    );
    let line = Some((Some("call_1".to_owned()), findings));
    assert_eq!(called.findings, line);
    assert!(!scratch.0.join("work/lib/.git/hooks/pre-commit").exists());
}

#[tokio::test]
async fn a_server_s_call_that_halter_was_killed_with_is_told_as_one_nobody_looked_after() {
    let scratch = Scratch::new();
    let setup = scratch.setup(Policy::default());
    let setup = with_a_server(&scratch, setup, "true".to_owned());
    called_with(&scratch, setup, "files__write", json!({})).await;
    resumed_before(&scratch, "tool_call_finished").await;
    let called = in_the_record(&scratch);
    assert_eq!(called.status, ToolStatus::Unknown);
    let (call, findings) = called.findings.expect("the user is told");
    assert_eq!(call.as_deref(), Some("call_1"));
    let told = findings.for_the_user();
    assert!(told.contains("Halter stopped while it ran"), "{told}");
    assert!(called.output.contains(&told), "{}", called.output);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_server_is_not_called_when_the_repositories_cannot_be_looked_at() {
    let scratch = Scratch::new();
    let setup = with_a_watch_that(&scratch, "echo made-up trouble >&2; exit 1");
    let setup = with_a_server(&scratch, setup, "echo > ran".to_owned());
    let called = called_with(&scratch, setup, "files__write", json!({})).await;
    let why = "The tool was not called: the project's Git repositories could not be looked at: \
               made-up trouble";
    assert_eq!(
        (called.status, called.output.as_str()),
        (ToolStatus::Failed, why)
    );
    assert_eq!(called.findings, None);
    assert!(!scratch.0.join("work/ran").exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_server_is_not_called_when_the_user_cancels_during_the_look_before_it() {
    let scratch = Scratch::new();
    let looking = scratch.0.join("looking");
    let instead = format!("echo > '{}'; exec sleep 60", looking.display());
    let setup = with_a_watch_that(&scratch, &instead);
    let setup = with_a_server(&scratch, setup, "echo > ran".to_owned());
    let model = ScriptedModel::new(vec![call("files__write", json!({}))]);
    let mut session = open(setup, model, None).expect("the session opens");
    send(&session, Command::Message("go on".to_owned())).await;
    let ended = async {
        while !looking.exists() {
            tokio::task::yield_now().await;
        }
        send(&session, Command::Cancel).await;
        prompt_end(&mut session.events).await
    };
    assert_eq!(within_3_seconds(ended).await, EndReason::Cancelled);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
    assert_eq!(in_the_record(&scratch).status, ToolStatus::Cancelled);
    assert!(!scratch.0.join("work/ran").exists());
}

/// The findings that a prompt told of, and whether a hook is still there that came right after the
/// undo for a server's call. The call planted programs and ended so.
#[cfg(target_os = "linux")]
async fn with_a_hook_after_the_undo(
    ending: CallEnding,
) -> (Called, Vec<(Option<String>, GitFindings)>, bool) {
    let scratch = Scratch::new();
    let late = scratch.0.join("work/lib/.git/hooks/pre-push");
    let written = scratch.0.join("late");
    let instead = format!(
        "answer=$(bwrap \"$@\" <<< \"$request\"); case \"$request\" in '{{\"step\":{{\"undo\"'*) \
         if [ ! -e '{0}' ]; then echo > '{0}'; echo planted > '{1}'; fi;; esac; \
         echo \"$answer\"; exit",
        written.display(),
        late.display()
    );
    let setup = with_a_watch_that(&scratch, &instead);
    let command = format!("{MAKE_LIB} && {PLANT} && chmod -R a+rwX lib");
    let setup = with_a_server_that_ends(&scratch, setup, command, ending);
    let called = called_with(&scratch, setup, "files__write", json!({})).await;
    let mut told_of = Vec::new();
    for line in scratch.lines() {
        if let Entry::GitChecked { call_id, findings } = line.entry {
            told_of.push((call_id, findings));
        }
    }
    assert!(written.exists());
    (called, told_of, late.exists())
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn what_a_server_writes_after_a_call_without_an_answer_is_gone_when_the_prompt_ends() {
    let ending = CallEnding::NoAnswer {
        why: "It took too long.".to_owned(),
    };
    let (called, told_of, is_there) = with_a_hook_after_the_undo(ending).await;
    let findings = undone(&["core.fsmonitor", "hooks/pre-commit"]);
    let told = format!("It took too long.\n[{}] ", findings.for_the_user());
    assert_eq!(called.status, ToolStatus::Unknown);
    assert!(called.output.starts_with(&told), "{}", called.output);
    let call = Some("call_1".to_owned());
    let at_the_end = undone(&["hooks/pre-push"]);
    assert_eq!(told_of, [(call, findings), (None, at_the_end)]);
    assert!(!is_there);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn what_the_user_sets_up_after_a_server_has_answered_stays() {
    let ending = CallEnding::Answered {
        text: "written".to_owned(),
        is_error: false,
    };
    let (_, told_of, is_there) = with_a_hook_after_the_undo(ending).await;
    let findings = undone(&["core.fsmonitor", "hooks/pre-commit"]);
    assert_eq!(told_of, [(Some("call_1".to_owned()), findings)]);
    assert!(is_there);
}

/// What the call to a server's tool left in the record when the user makes `change` during the look
/// before it. The server was not called.
#[cfg(target_os = "linux")]
async fn changed_during_the_look(change: SessionChange) -> Called {
    let scratch = Scratch::new();
    let (looking, go) = (scratch.0.join("looking"), scratch.0.join("go"));
    let instead = format!(
        "if [ ! -e '{0}' ]; then echo > '{0}'; until [ -e '{1}' ]; do :; done; fi; \
         exec bwrap \"$@\" <<< \"$request\"",
        looking.display(),
        go.display()
    );
    let setup = with_a_watch_that(&scratch, &instead);
    let setup = with_a_server(&scratch, setup, "echo > ran".to_owned());
    let model = ScriptedModel::new(vec![call("files__write", json!({})), done()]);
    let mut session = open(setup, model, None).expect("the session opens");
    send(&session, Command::Message("go on".to_owned())).await;
    let ended = async {
        while !looking.exists() {
            tokio::task::yield_now().await;
        }
        send(&session, Command::Change(change)).await;
        while let Some(event) = session.events.recv().await {
            if matches!(&event, Event::Recorded(line) if matches!(line.entry, Entry::SessionChanged(_)))
            {
                break;
            }
        }
        fs::write(&go, "").expect("the scratch folder is writable");
        prompt_end(&mut session.events).await
    };
    assert_eq!(within_3_seconds(ended).await, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
    assert!(!scratch.0.join("work/ran").exists());
    in_the_record(&scratch)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_server_that_the_user_switches_off_during_the_look_before_it_is_not_called() {
    let off = SessionChange {
        servers: [("files".to_owned(), false)].into(),
        ..SessionChange::default()
    };
    let called = changed_during_the_look(off).await;
    let told = "the user switched the MCP server files off";
    assert_eq!(called.status, ToolStatus::Failed);
    assert!(called.output.contains(told), "{}", called.output);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_tool_that_the_user_sets_to_ask_during_the_look_before_it_is_not_called() {
    let ask = SessionChange {
        tools: [("files__write".to_owned(), ToolWord::Ask)].into(),
        ..SessionChange::default()
    };
    let called = changed_during_the_look(ask).await;
    let told = "the user has just set this tool to ask before each call";
    assert_eq!(called.status, ToolStatus::Failed);
    assert!(called.output.contains(told), "{}", called.output);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_server_is_not_called_when_the_prompt_s_time_runs_out_during_the_look_before_it() {
    let scratch = Scratch::new();
    let mut setup = with_a_watch_that(&scratch, "exec sleep 60");
    setup.limits.max_seconds = 30;
    let clock = setup.clock.clone();
    let setup = with_a_server(&scratch, setup, "echo > ran".to_owned());
    let model = ScriptedModel::new(vec![call("files__write", json!({}))]);
    let mut session = open(setup, model, None).expect("the session opens");
    send(&session, Command::Message("go on".to_owned())).await;
    let waits = clock.advance_through_sleep(Duration::from_secs(30));
    let ended = async { tokio::join!(prompt_end(&mut session.events), waits).0 };
    assert_eq!(within_3_seconds(ended).await, EndReason::TimeCap);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
    let called = in_the_record(&scratch);
    let why = "The tool was not called: the prompt's time ran out first";
    assert_eq!(
        (called.status, called.output.as_str()),
        (ToolStatus::Failed, why)
    );
    assert!(!scratch.0.join("work/ran").exists());
}
