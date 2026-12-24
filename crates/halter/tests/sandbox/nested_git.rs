//! Runs sessions whose commands and edits add programs to the settings of Git repositories in the
//! project, and checks that nothing is left for Git to start outside the sandbox.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use halter_core::event::{EndReason, Entry, ToolStatus};
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::nested_git::{GitFinding, GitFindings};
use halter_core::policy::Policy;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, open};
use serde_json::{Value, json};

use crate::host_question::{Scratch, done, prompt_end, reply, send};
use crate::support::within_3_seconds;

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
    // The sandbox maps root to another user, who must still be able to use the folder.
    let work = scratch.0.join("work");
    fs::set_permissions(&work, fs::Permissions::from_mode(0o777)).expect("the test owns it");
    let model = ScriptedModel::new(vec![call(tool, input), done()]);
    let setup = scratch.setup(Policy::default());
    let mut session = open(setup, model, None).expect("the session opens");
    send(&session, Command::Message("go on".to_owned())).await;
    let ended = within_3_seconds(prompt_end(&mut session.events)).await;
    assert_eq!(ended, EndReason::Completed);
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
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
