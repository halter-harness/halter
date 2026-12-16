//! The workspace's AGENTS.md: read once at the start, reported in the plain log, and kept for a
//! resume.

use std::fs;

use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, last_error_line, output};

/// The first user message's text in a request the stand-in server got.
fn first_user_text(body: &serde_json::Value) -> String {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "user")
        .unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_resume_sends_the_instructions_read_at_the_start_and_the_log_says_so() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::new(&server.base_url);
    fs::write(scratch.workspace().join("AGENTS.md"), "Use tabs.\n").unwrap();

    let first = output(scratch.run("say hello", &[]));
    assert_eq!(first.status.code(), Some(0), "{}", last_error_line(&first));
    fs::write(scratch.workspace().join("AGENTS.md"), "Use spaces.\n").unwrap();
    let again = output(scratch.resume(&["say it again"]));

    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let log = String::from_utf8(first.stdout).unwrap();
    assert!(log.contains("\nAGENTS.md read: 10 bytes\n"), "{log}");
    let requests = server.requests();
    let block =
        "<project_instructions file=\"AGENTS.md\">\nUse tabs.\n\n</project_instructions>\n\n";
    assert_eq!(
        first_user_text(&requests[0].body),
        format!("{block}say hello")
    );
    assert_eq!(
        first_user_text(&requests[1].body),
        format!("{block}say hello")
    );
}

#[test]
fn a_linked_file_is_refused_and_the_log_says_why() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    let elsewhere = scratch.path().join("elsewhere.md");
    fs::write(&elsewhere, "a made-up secret").unwrap();
    std::os::unix::fs::symlink(&elsewhere, scratch.workspace().join("AGENTS.md")).unwrap();

    let run = output(scratch.run("say hello", &[]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let log = String::from_utf8(run.stdout).unwrap();
    assert!(
        log.contains("\nAGENTS.md not used: it is a link, which could point at any file\n"),
        "{log}"
    );
    assert_eq!(first_user_text(&server.requests()[0].body), "say hello");
}
