//! The question about a project's files with credentials, on a pseudo-terminal before the session.

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

use nix::sys::signal::Signal;

use crate::model_server::{ModelServer, text};
use crate::scratch::Scratch;
use crate::screen::{Last, OnTerminal};

/// What the screen asks.
const QUESTION: &str = "Hide files with credentials from commands?";

/// What an open session with nothing in it says.
const OPEN_SESSION: &str = "Type what you want done";

/// What the model answers.
const REPLY: &str = "The dates are fixed.";

/// How the warning about the files starts, which the session shows with its first prompt.
const WARNING: &str = "Commands can read these files";

/// Leaves the alternate screen.
const LEAVE_ALTERNATE_SCREEN: &str = "\u{1b}[?1049l";

/// Gives the open session its first prompt, and ends Halter once the reply is there. Returns what
/// it wrote.
fn after_a_prompt(mut halter: OnTerminal) -> String {
    halter.press("fix the dates\r");
    halter.written.wait_for_a_row(REPLY);
    let (ended, written) = halter.end_with(Last::Signal(Signal::SIGTERM));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    written
}

fn with_env_file() -> (ModelServer, Scratch) {
    let server = ModelServer::start(vec![text(REPLY), text(REPLY)]);
    let scratch = Scratch::new(&server.base_url);
    fs::write(scratch.workspace().join(".env"), "SHOP_KEY=made-up\n").unwrap();
    (server, scratch)
}

fn policy(scratch: &Scratch) -> String {
    fs::read_to_string(scratch.path().join("home/.halter/policy.toml")).unwrap_or_default()
}

#[test]
fn a_file_hidden_on_the_question_is_hidden_in_the_session_that_follows() {
    let (_server, scratch) = with_env_file();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for_a_row(QUESTION);
    assert!(!scratch.sessions().exists(), "the question comes first");

    halter.press_once_in_sight("y", OPEN_SESSION);
    let written = after_a_prompt(halter);

    assert!(!written.contains(WARNING), "{written:?}");
    assert!(policy(&scratch).contains("hidden = [\".env\"]"));
    let hidden = scratch.workspace().join(".env");
    let boundary = scratch.record().lines().next().unwrap().to_owned();
    let boundary: serde_json::Value = serde_json::from_str(&boundary).unwrap();
    let is_hidden = boundary
        .to_string()
        .matches(hidden.to_str().unwrap())
        .count();
    assert!(is_hidden > 0, "{boundary}");
}

#[test]
fn a_file_left_readable_brings_no_question_and_no_warning_again() {
    let (_server, scratch) = with_env_file();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for_a_row(QUESTION);
    halter.press_once_in_sight("n", OPEN_SESSION);
    let first = after_a_prompt(halter);

    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for_a_row(OPEN_SESSION);
    let second = after_a_prompt(halter);

    assert!(policy(&scratch).contains("left_readable = [\".env\"]"));
    for written in [first, second] {
        assert!(!written.contains(WARNING), "{written:?}");
    }
}

#[test]
fn a_question_put_off_leaves_the_warning_in_the_session() {
    let (_server, scratch) = with_env_file();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for_a_row(QUESTION);

    halter.press_once_in_sight("\u{1b}[27u", OPEN_SESSION);
    let written = after_a_prompt(halter);

    assert!(written.contains(WARNING), "{written:?}");
    assert!(!policy(&scratch).contains("[[project]]"));
}

#[test]
fn the_users_editor_opens_the_policy_file_from_the_question() {
    let (_server, scratch) = with_env_file();
    let editor = scratch.path().join("editor.sh");
    let workspace = scratch.workspace();
    let table = format!(
        "[[project]]\\npath = \"{}\"\\nhidden = [\".env\"]\\n",
        workspace.to_str().unwrap()
    );
    fs::write(&editor, format!("printf '{table}' > \"$1\"\n")).unwrap();
    let editor = format!("sh {}", editor.to_str().unwrap());
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[("VISUAL", &editor)]);
    halter.written.wait_for_a_row(QUESTION);

    halter.press_once_in_sight("e", OPEN_SESSION);
    let written = after_a_prompt(halter);

    assert!(!written.contains(WARNING), "{written:?}");
}

#[test]
fn leaving_at_the_question_opens_no_session() {
    for last in [Last::Keys("\u{3}"), Last::Signal(Signal::SIGTERM)] {
        let (_server, scratch) = with_env_file();
        let mut halter = OnTerminal::start(&scratch);
        halter.written.wait_for_a_row(QUESTION);

        let (ended, written) = halter.end_with(last);

        assert_eq!(ended.status.code(), Some(0), "{written:?}");
        assert!(written.contains(LEAVE_ALTERNATE_SCREEN), "{written:?}");
        assert!(written.contains("no session opened"), "{written:?}");
        assert!(!scratch.sessions().exists());
        assert!(!policy(&scratch).contains("[[project]]"));
    }
}

#[test]
fn a_signal_while_the_editor_is_open_ends_it_and_opens_no_session() {
    let (_server, scratch) = with_env_file();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    // It waits for a line that never comes, so only Halter can end it.
    let editor = "sh -c 'echo the editor waits; read line'";
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[("VISUAL", editor)]);
    halter.written.wait_for_a_row(QUESTION);
    halter.press_once_in_sight("e", "the editor waits");
    let (ended, written) = halter.end_with(Last::Signal(Signal::SIGTERM));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(written.contains("no session opened"), "{written:?}");
}

#[test]
fn a_session_that_has_no_profile_says_so_and_asks_nothing() {
    let (_server, scratch) = with_env_file();
    let missing = scratch.path().join("missing.toml");
    let flags = ["--profile", missing.to_str().unwrap()];
    let halter = OnTerminal::start_with_env(&scratch, &flags, &[]);

    let (ended, written) = halter.end_with(Last::Keys(""));

    assert_ne!(ended.status.code(), Some(0), "{written:?}");
    assert!(written.contains("missing.toml"), "{written:?}");
    assert!(!written.contains(QUESTION), "{written:?}");
}

#[test]
fn a_policy_file_kept_in_the_project_brings_no_question_and_stays_as_it_is() {
    let (_server, scratch) = with_env_file();
    let kept = scratch.workspace().join("policy.toml");
    let place = scratch.path().join("home/.halter/policy.toml");
    fs::rename(&place, &kept).unwrap();
    let before = fs::read_to_string(&kept).unwrap();
    symlink(&kept, &place).unwrap();
    let halter = OnTerminal::start(&scratch);

    let (ended, written) = halter.end_with(Last::Keys(""));

    assert_ne!(ended.status.code(), Some(0), "{written:?}");
    assert!(written.contains("policy"), "{written:?}");
    assert!(!written.contains(QUESTION), "{written:?}");
    assert_eq!(fs::read_to_string(&kept).unwrap(), before);
}

#[test]
fn a_profile_that_comes_through_a_pipe_brings_the_question_too() {
    let (_server, scratch) = with_env_file();
    let pipe = scratch.path().join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let flags = ["--profile", pipe.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[]);

    halter.written.wait_for_a_row(QUESTION);

    let (ended, written) = halter.end_with(Last::Keys("\u{3}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_signal_between_the_question_and_the_session_ends_halter_at_once() {
    let (_server, scratch) = with_env_file();
    let profile = scratch.path().join("profile.toml");
    // The editor answers the question and puts a pipe in the profile's place, where reading it waits
    // for a writer that never comes.
    let answer = scratch.path().join("home/.halter/policy.toml");
    let editor = scratch.path().join("editor.sh");
    let script = format!(
        "printf 'sandbox = \"outside\"\\n' > '{}'; rm '{profile}'; mkfifo '{profile}'\n",
        answer.display(),
        profile = profile.display(),
    );
    fs::write(&editor, script).unwrap();
    let editor = format!("sh {}", editor.to_str().unwrap());
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[("VISUAL", &editor)]);
    halter.written.wait_for_a_row(QUESTION);
    // It leaves the screen for the editor, and again once that has answered.
    halter.press_until_seen(600, "e", |written| {
        let seen = String::from_utf8_lossy(&written.seen);
        seen.matches(LEAVE_ALTERNATE_SCREEN).count() == 2
    });

    let (ended, written) = halter.end_with(Last::Signal(Signal::SIGTERM));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(written.contains("no session opened"), "{written:?}");
}

#[test]
fn with_the_sandbox_outside_there_is_no_question() {
    let (_server, scratch) = with_env_file();
    let profile = scratch.path().join("profile.toml");
    let flags = [
        "--profile",
        profile.to_str().unwrap(),
        "--sandbox",
        "outside",
    ];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[]);

    halter.written.wait_for_a_row(OPEN_SESSION);
    let written = after_a_prompt(halter);

    assert!(written.contains(WARNING), "{written:?}");
    assert!(!written.contains(QUESTION), "{written:?}");
}
