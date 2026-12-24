//! Runs sessions whose commands and edits add programs to the settings of Git repositories in the
//! project, and checks that nothing is left for Git to start outside the sandbox.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, ToolStatus};
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::nested_git::{GitFinding, GitFindings, WatchedPlaces};
use halter_core::policy::Policy;
use halter_core::resume::{StoppedSession, resume};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, SessionSetup, open};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::failed_snapshot::TOKEN;
use crate::host_question::{SESSION, Scratch, done, prompt_end, reply, resume_setup, send};
#[cfg(target_os = "linux")]
use crate::support::{LIMIT, clock, environment, unwatched};
use crate::support::{run, within_3_seconds};
#[cfg(target_os = "linux")]
use halter_core::sandbox::bubblewrap::Bubblewrap;
#[cfg(target_os = "linux")]
use halter_core::tool::shell::{Ending, Shell, TimeLimit};
#[cfg(target_os = "linux")]
use std::{future::pending, time::Duration};

const MAKE_LIB: &str = "mkdir -p lib/.git/objects lib/.git/refs lib/.git/hooks && \
    echo 'ref: refs/heads/main' > lib/.git/HEAD && printf '[core]\\n\\tbare = false\\n' > \
    lib/.git/config";
const PLANT: &str = "printf '[core]\\n\\tfsmonitor = ./planted\\n' >> lib/.git/config && \
    echo planted > lib/.git/hooks/pre-commit";

fn call(tool: &str, input: Value) -> Result<ModelReply, ModelFailure> {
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
    let ended = within_3_seconds(prompt_end(&mut session.events)).await;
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

fn undone(names: &[&str]) -> GitFindings {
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
    let git = scratch.0.join("work/lib/.git");
    fs::create_dir_all(git.join("objects")).expect("the scratch folder is writable");
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").expect("the folder is there");
    fs::write(scratch.0.join("work/notes.txt"), "").expect("the folder is there");
    std::os::unix::fs::symlink("../../notes.txt", git.join("config")).expect("nothing is there");
    for path in ["work/lib", "work/lib/.git", "work/notes.txt"] {
        let open = fs::Permissions::from_mode(0o777);
        fs::set_permissions(scratch.0.join(path), open).expect("the test owns it");
    }
    let new_text = "[core]\n\tfsmonitor = ./planted\n";
    let input = json!({"path": "notes.txt", "old_text": "", "new_text": new_text});
    let called = called(&scratch, "edit", input).await;
    assert_eq!(called.status, ToolStatus::Failed, "{}", called.output);
    let config = fs::read_to_string(git.join("config")).unwrap();
    assert!(!config.contains("planted"), "{config}");
}

async fn plants_nothing_by_an_edit_of(path: &str) {
    let scratch = Scratch::new();
    std::os::unix::fs::symlink("lib/.git", scratch.0.join("work/settings"))
        .expect("the scratch folder is writable");
    let git = scratch.0.join("work/lib/.git");
    fs::create_dir_all(git.join("objects")).expect("the scratch folder is writable");
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").expect("the folder is there");
    for folder in ["work/lib", "work/lib/.git"] {
        let open = fs::Permissions::from_mode(0o777);
        fs::set_permissions(scratch.0.join(folder), open).expect("the test owns it");
    }
    let input = json!({
        "path": path,
        "old_text": "",
        "new_text": "[core]\n\tfsmonitor = ./planted\n",
    });
    let called = called(&scratch, "edit", input).await;
    assert_eq!(called.status, ToolStatus::Failed, "{}", called.output);
    let told = undone(&["core.fsmonitor"]).for_the_user();
    assert!(called.output.contains(&told), "{}", called.output);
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
    for folder in [git.join("objects"), git.join("hooks")] {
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
    let planted = tokio::task::spawn_blocking(move || {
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

#[tokio::test]
async fn a_command_that_halter_was_killed_with_is_told_as_one_nobody_looked_after() {
    let scratch = Scratch::new();
    called(&scratch, "shell", json!({"command": "true"})).await;
    let record = scratch.sessions().join(SESSION).join("record.jsonl");
    let text = fs::read_to_string(&record).unwrap();
    let end = text.find("\"tool_call_finished\"").unwrap();
    let line_start = text[..end].rfind('\n').unwrap() + 1;
    fs::write(&record, &text[..line_start]).unwrap();

    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
    let session = resume(stopped, setup, None, ScriptedModel::new(vec![done()]), None);
    let ended = within_3_seconds(session.unwrap().finish()).await;

    assert_eq!(ended.unwrap(), EndReason::Completed);
    let called = in_the_record(&scratch);
    assert_eq!(called.status, ToolStatus::Unknown);
    let (_, findings) = called.findings.expect("the user is told");
    let told = findings.for_the_user();
    assert!(told.contains("(Halter stopped while it ran)"), "{told}");
    assert!(called.output.contains(&told), "{}", called.output);
}

/// A shell in bubblewrap whose look at the repositories is what `look` does in bash, and whose undo
/// never ends.
#[cfg(target_os = "linux")]
fn with_a_look_that(scratch: &crate::support::Scratch, look: &str) -> Shell {
    let program = scratch.path("bwrap");
    let script = format!(
        "#!/bin/bash\ncase \"$*\" in *git-watch-entry*) read -r request\n\
         case \"$request\" in '{{\"look\"'*) {look};; *) exec sleep 60;; esac;;\n\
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
async fn a_look_after_the_command_that_never_ends_is_given_up_and_told() {
    let scratch = crate::support::Scratch::new();
    let mut shell = with_a_look_that(
        &scratch,
        "echo '{\"found\":[],\"own_links\":[],\"leads\":[],\"unlisted\":[]}'",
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
