//! A session that takes checkpoints: the record names a snapshot before and after every call, and
//! the store under Halter's home holds each one.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use halter_core::checkpoints::{Checkpoints, CheckpointsOff};
use halter_core::event::Entry;
use serde_json::json;

use crate::checkpoints_off::{off, recorded, resume, run};
use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{DATES, Scratch, last_error_line, output};

const NEW_DATES: &str = "def days_between(start, end):\n    return (end - start).days\n";

/// The snapshots before and after each finished call, in file order.
fn snapshots(scratch: &Scratch) -> Vec<(Option<String>, Option<String>)> {
    let mut snapshots = Vec::new();
    let mut before = None;
    for line in scratch.lines() {
        match line.entry {
            Entry::ToolCallStarted {
                workspace_before, ..
            } => before = workspace_before,
            Entry::ToolCallFinished {
                workspace_after, ..
            } => snapshots.push((before.take(), workspace_after)),
            _ => {}
        }
    }
    snapshots
}

/// The folder of the one store that the scratch folder's Halter made.
fn store(scratch: &Scratch) -> PathBuf {
    let stores = fs::read_dir(scratch.path().join("home/.halter/checkpoints"))
        .expect("Halter made its folder of stores");
    let mut stores: Vec<PathBuf> = stores
        .map(|entry| entry.expect("the folder reads").path())
        .collect();
    assert_eq!(stores.len(), 1, "one project has one store: {stores:?}");
    stores.remove(0)
}

/// What `path` held in `snapshot`, read from the store with git itself.
fn held(scratch: &Scratch, snapshot: Option<&String>, path: &str) -> String {
    let snapshot = snapshot.expect("the call has a snapshot");
    let shown = Command::new("git")
        .arg("--git-dir")
        .arg(store(scratch))
        .args(["cat-file", "blob", &format!("{snapshot}:{path}")])
        .output()
        .expect("git starts");
    assert!(shown.status.success(), "{shown:?}");
    String::from_utf8(shown.stdout).expect("the file is text")
}

/// An edit call and a command that each change a file, and a reply.
fn an_edit_and_a_command() -> Vec<Reply> {
    vec![
        tool_call(
            "call_1",
            "edit",
            &json!({"path": "src/dates.py", "old_text": "end - start", "new_text": "(end - start).days"}),
        ),
        tool_call(
            "call_2",
            "shell",
            &json!({"command": "echo made > made.txt"}),
        ),
        text("Done."),
    ]
}

/// Checks the snapshots around the calls of [`an_edit_and_a_command`].
fn assert_each_call_has_its_snapshots(scratch: &Scratch) {
    let Some(Checkpoints::On { store: name, .. }) = &recorded(scratch)[0] else {
        panic!("line 0 says what it took: {:?}", recorded(scratch));
    };
    assert!(store(scratch).ends_with(name));
    let calls = snapshots(scratch);
    let [(edit_before, edit_after), (command_before, command_after)] = &calls[..] else {
        panic!("the session made two calls: {calls:?}");
    };
    assert_eq!(held(scratch, edit_before.as_ref(), "src/dates.py"), DATES);
    assert_eq!(
        held(scratch, edit_after.as_ref(), "src/dates.py"),
        NEW_DATES
    );
    assert_eq!(
        edit_after, command_before,
        "nothing changed between the calls"
    );
    assert_eq!(held(scratch, command_after.as_ref(), "made.txt"), "made\n");
}

#[test]
fn a_sandboxed_session_keeps_a_snapshot_before_and_after_every_call() {
    let server = ModelServer::start(an_edit_and_a_command());
    let scratch = Scratch::with_checkpoints(&server.base_url);

    run(&scratch, &[]);

    assert_each_call_has_its_snapshots(&scratch);
}

#[test]
fn a_session_with_no_sandbox_keeps_a_snapshot_before_and_after_every_call() {
    let server = ModelServer::start(an_edit_and_a_command());
    let scratch = Scratch::with_checkpoints(&server.base_url);

    run(&scratch, &["--sandbox", "outside"]);

    assert_each_call_has_its_snapshots(&scratch);
}

#[test]
fn a_resumed_session_goes_on_in_the_same_store() {
    let server = ModelServer::start(vec![
        text("Hello."),
        tool_call(
            "call_1",
            "shell",
            &json!({"command": "echo made > made.txt"}),
        ),
        text("Done."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);

    run(&scratch, &[]);
    resume(&scratch, &["Make a file."]);

    let said = recorded(&scratch);
    assert!(matches!(said[0], Some(Checkpoints::On { .. })), "{said:?}");
    assert_eq!(said[0], said[1]);
    let calls = snapshots(&scratch);
    assert_eq!(held(&scratch, calls[0].1.as_ref(), "made.txt"), "made\n");
}

#[test]
fn a_session_that_can_have_no_store_says_why_and_works_on() {
    let server = ModelServer::start(vec![
        tool_call(
            "call_1",
            "shell",
            &json!({"command": "echo made > made.txt"}),
        ),
        text("Done."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let mut in_the_home_folder = scratch.run("Make a file.", &["--sandbox", "outside"]);
    in_the_home_folder.env("HOME", scratch.workspace());

    let ended = output(in_the_home_folder);

    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
    let said = String::from_utf8(ended.stderr).expect("the messages are text");
    assert!(
        said.contains("halter: No checkpoints are taken, so changes in the workspace can't be undone: the workspace is"),
        "{said}"
    );
    assert_eq!(recorded(&scratch), [Some(off(CheckpointsOff::HomeFolder))]);
    assert_eq!(snapshots(&scratch), [(None, None)]);
    assert!(scratch.workspace().join("made.txt").exists());
}

#[test]
fn a_command_that_would_lose_files_for_good_stops_for_a_decision() {
    let server = ModelServer::start(vec![tool_call(
        "call_1",
        "shell",
        &json!({"command": "rm -rf src"}),
    )]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let mut in_the_home_folder = scratch.run(
        "Clean up.",
        &["--sandbox", "outside", "--when-asked", "wait"],
    );
    in_the_home_folder.env("HOME", scratch.workspace());

    let ended = output(in_the_home_folder);

    assert_eq!(ended.status.code(), Some(5), "{}", last_error_line(&ended));
    assert!(
        last_error_line(&ended).contains(
            "would delete or overwrite files in the workspace, and no checkpoint could be taken \
             to bring them back (`rm -rf src`)"
        ),
        "{}",
        last_error_line(&ended)
    );
    assert!(scratch.workspace().join("src/dates.py").exists());
}
