//! `halter report` on sessions of the real binary, against a stand-in model server.

use std::fs;

use halter_core::record::lock_session;
use serde_json::json;

use crate::checkpoints_off::{resume, run, switch_off_in_the_policy};
use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{KEY, Scratch, last_error_line, output};

fn command(id: &str, command: &str) -> Reply {
    tool_call(id, "shell", &json!({"command": command}))
}

/// What `halter report` printed, without the summary and the times, which no two runs share.
fn reported(scratch: &Scratch) -> String {
    let ended = output(scratch.report());
    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
    let id = scratch.session_id();
    assert_eq!(
        last_error_line(&ended),
        format!("halter: the report on session {id}")
    );
    let printed = String::from_utf8(ended.stdout).expect("the output is text");
    let blocks: Vec<&str> = printed.split("\n## ").collect();
    let (title, _) = blocks[0].split_once("\n\n").expect("a summary follows");
    assert_eq!(title, format!("# Session {id}"));
    let times = blocks.iter().position(|block| block.starts_with("Time\n"));
    let times = times.expect("the report has the times");
    let rest = [&blocks[1..times], &blocks[times + 1..]].concat();
    format!("## {}", rest.join("\n## "))
}

#[test]
fn the_report_tells_what_a_session_changed_and_what_its_check_said() {
    let server = ModelServer::start(vec![
        command("call_1", "echo two >> kept.txt; echo a > tests/test_new.py"),
        text("Done, all of it."),
        command("call_2", "touch fixed"),
        text("Now it is."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    fs::write(scratch.workspace().join("kept.txt"), "one\n").unwrap();
    run(&scratch, &["--check", "test -f fixed"]);
    // This is the user's, so it is no part of what the session changed.
    fs::write(scratch.workspace().join("later.txt"), "mine\n").unwrap();
    let before = scratch.record();

    let report = reported(&scratch);

    let sent_back = "Exit 1, sent back to the model.";
    let seqs: Vec<u64> = scratch
        .lines()
        .iter()
        .filter(|line| {
            let line = serde_json::to_value(line).unwrap();
            line["type"] == "check_started" || line["type"] == "prompt_started"
        })
        .map(|line| line.seq)
        .collect();
    let [prompt, first, second, third] = seqs[..] else {
        panic!("three runs and a prompt, got {seqs:?}");
    };
    let last = scratch.lines().iter().rev().find_map(|line| {
        let is_reply = serde_json::to_value(line).unwrap()["type"] == "assistant_message";
        is_reply.then_some(line.seq)
    });
    let last = last.expect("the model replied");
    assert_eq!(
        report,
        format!(
            "## Waiting for you\n\n\
             - Nothing.\n\n\
             ## Asked\n\n\
             - `#{prompt}` `Say hello.` Done. The check passed.\n\n\
             ## Check\n\n\
             - `test -f fixed`\n\
             - `#{first}` Exit 1 before any work.\n\
             - `#{second}` {sent_back}\n\
             - `#{third}` Exit 0. No file changed since.\n\n\
             ## Changed\n\n\
             - 3 files, +2 −0\n\
             - `fixed`\n\
             - `kept.txt`\n\
             - `tests/test_new.py`\n\n\
             ## Tests\n\n\
             - 1 file with test or spec in the path changed.\n\
             - `tests/test_new.py`\n\
             - `fixed` The check names this file, and it changed.\n\n\
             ## Left the machine\n\n\
             - Nothing.\n\n\
             ## Needs a look\n\n\
             - Nothing.\n\n\
             ## The model's last words\n\n\
             - `#{last}` `Now it is.`\n"
        )
    );
    assert_eq!(scratch.record(), before, "a report writes no line");
    assert_eq!(scratch.temporary_folders(), [""; 0]);

    // A session that was cut off has left its folder, and may go on with it.
    let id = scratch.session_id();
    let left = scratch.path().join("home/.halter/temp").join(&id);
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("notes.txt"), "half done\n").unwrap();
    assert_eq!(reported(&scratch), report);
    assert_eq!(
        fs::read_to_string(left.join("notes.txt")).unwrap(),
        "half done\n"
    );
}

#[test]
fn a_session_that_runs_is_reported_from_its_edits() {
    let server = ModelServer::start(vec![command("call_1", "touch new.txt"), text("Done.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &[]);
    let id = scratch.session_id();
    // As another Halter that has the session open.
    let _lock = lock_session(&scratch.sessions(), &id).unwrap();

    let report = reported(&scratch);

    let changed = "## Changed\n\n- No file by the edit tool.\n- Changes that commands made are \
                   missing, because ";
    assert!(report.contains(changed), "{report}");
    assert!(report.contains("in use"), "{report}");
}

#[test]
fn a_session_without_checkpoints_says_why_its_commands_changes_are_missing() {
    let server = ModelServer::start(vec![command("call_1", "touch new.txt"), text("Done.")]);
    let scratch = Scratch::new(&server.base_url);
    run(&scratch, &[]);

    let report = reported(&scratch);

    let missing =
        "- Changes that commands made are missing, because the session took no checkpoints.";
    assert!(report.contains(missing), "{report}");
}

#[test]
fn checkpoints_switched_off_after_the_session_are_not_taken_for_none() {
    let server = ModelServer::start(vec![command("call_1", "touch new.txt"), text("Done.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &[]);
    switch_off_in_the_policy(&scratch);

    let report = reported(&scratch);

    let missing = "- Changes that commands made are missing, because checkpoints are off in your \
                   policy file, so the session's were not read.";
    assert!(report.contains(missing), "{report}");
}

#[test]
fn a_key_that_the_record_holds_is_not_in_the_report() {
    let server = ModelServer::start(vec![
        text("Hello."),
        text(&format!("Your key is {KEY}, on two\nlines.")),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &[]);
    resume(&scratch, &["Again."]);
    assert!(scratch.record().contains(KEY));

    let report = reported(&scratch);

    assert!(!report.contains(KEY), "{report}");
    let told = "Your key is [EXAMPLE_API_KEY], on two\n  lines.\n";
    assert!(report.contains(told), "{report}");
}

#[test]
fn a_session_that_does_not_exist_has_no_report() {
    let scratch = Scratch::new("http://localhost:9");
    let sessions = scratch.sessions();
    let ended = output(scratch.halter(&[
        "report",
        "no-such-session",
        "--session-dir",
        sessions.to_str().unwrap(),
    ]));
    assert_eq!(ended.status.code(), Some(2));
    assert_eq!(ended.stdout, b"");
}
