//! The notes the user keeps about a project: sent with the first message of each new session in
//! it, and of no other project's.

use std::fs;

use halter_core::event::Entry;
use halter_core::notes::{NewNote, NoteText, NotesFile, Writer};
use halter_core::sha256::sha256_hex;
use serde_json::Value;

use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, last_error_line, output};

const BLOCK: &str = "<project_notes>\nThe user kept these notes about this project in earlier \
    sessions, newest first, each with the day it was written. The project may have changed \
    since.\n- 2027-01-11: The API client is generated.\n- 2027-01-10: Use tabs.\n\
    </project_notes>\n\n";

/// The notes file of the scratch workspace, in Halter's home as the test's sessions find it.
pub(crate) fn notes_file(scratch: &Scratch) -> NotesFile {
    let workspace = scratch.workspace().canonicalize().unwrap();
    let hash = sha256_hex(workspace.as_os_str().as_encoded_bytes());
    let name = workspace.file_name().unwrap().to_str().unwrap();
    let project = format!("{name}-{}", &hash[..12]);
    let halter_home = scratch.path().join("home/.halter");
    NotesFile::new(halter_home.join("notes").join(project).join("notes.jsonl"))
}

/// Keeps two notes of the user's, and one of a model that nobody said yes to.
fn keep_two(scratch: &Scratch) {
    keep(scratch, "2027-01-10T09:00:00Z", "Use tabs.");
    keep(
        scratch,
        "2027-01-11T09:00:00Z",
        "The API client is generated.",
    );
    propose(scratch, "2027-01-12T09:00:00Z", "Nobody said yes.");
}

/// Keeps one more note of the user's.
pub(crate) fn keep(scratch: &Scratch, at: &str, text: &str) {
    write(scratch, at, text, Writer::User);
}

/// Writes a note of a model's, which waits.
pub(crate) fn propose(scratch: &Scratch, at: &str, text: &str) {
    let session = "example-session".to_owned();
    write(scratch, at, text, Writer::Model { session });
}

fn write(scratch: &Scratch, at: &str, text: &str, writer: Writer) {
    let note = NewNote {
        text: NoteText::new(text).unwrap(),
        writer,
        about: Vec::new(),
    };
    notes_file(scratch)
        .write(note, at.parse().unwrap())
        .unwrap();
}

/// The text of each user message in a request the stand-in server got.
pub(crate) fn user_texts(body: &Value) -> Vec<String> {
    let messages = body["messages"].as_array().unwrap().iter();
    messages
        .filter(|message| message["role"] == "user")
        .map(|message| message["content"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_new_session_is_sent_the_kept_notes_after_the_instructions_and_a_resume_the_same_ones() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::new(&server.base_url);
    fs::write(scratch.workspace().join("AGENTS.md"), "Be brief.\n").unwrap();
    keep_two(&scratch);

    let first = output(scratch.run("say hello", &["--sandbox", "os"]));
    assert_eq!(first.status.code(), Some(0), "{}", last_error_line(&first));
    keep(
        &scratch,
        "2027-01-13T09:00:00Z",
        "Written after the session began.",
    );
    let again = output(scratch.resume(&["say it again"]));

    assert_eq!(again.status.code(), Some(0), "{}", last_error_line(&again));
    let log = String::from_utf8(first.stdout).unwrap();
    assert!(
        log.contains("\nAGENTS.md read: 10 bytes\n2 notes sent\n"),
        "{log}"
    );
    let Entry::SessionStarted(manifest) = &scratch.lines()[0].entry else {
        panic!("line 0 is the manifest");
    };
    assert_eq!(manifest.extensions.as_ref().unwrap().notes.len(), 2);
    let instructions =
        "<project_instructions file=\"AGENTS.md\">\nBe brief.\n\n</project_instructions>\n\n";
    let opening = format!("{instructions}{BLOCK}say hello");
    let requests = server.requests();
    assert_eq!(user_texts(&requests[0].body), [opening.as_str()]);
    assert_eq!(user_texts(&requests[1].body), [&opening, "say it again"]);
}

#[test]
fn a_note_that_holds_a_granted_credential_is_not_sent_however_short_the_value() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    keep_two(&scratch);
    for text in ["Log in with made-up-token-01.", "The staging PIN is 4930."] {
        keep(&scratch, "2027-01-14T09:00:00Z", text);
    }

    let mut run = scratch.run(
        "say hello",
        &[
            "--sandbox",
            "os",
            "--hand-over",
            "CI_TOKEN",
            "--hand-over",
            "PIN",
        ],
    );
    run.env("CI_TOKEN", "made-up-token-01").env("PIN", "4930");
    let run = output(run);

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let errors = String::from_utf8(run.stderr).unwrap();
    let warning =
        "halter: Notes left out since they hold a credential this session was granted: 2.\n";
    assert!(errors.contains(warning), "{errors}");
    let sent = user_texts(&server.requests()[0].body);
    assert_eq!(sent, [format!("{BLOCK}say hello")]);
    let record = scratch.record();
    assert!(!record.contains("made-up-token-01") && !record.contains("staging PIN"));
}

#[test]
fn a_session_with_no_sandbox_of_halters_is_sent_none_and_says_so() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    keep_two(&scratch);

    let run = output(scratch.run("say hello", &["--sandbox", "outside"]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let errors = String::from_utf8(run.stderr).unwrap();
    assert!(
        errors.contains(
            "halter: Your notes about this project are off, since Halter adds no sandbox here.\n"
        ),
        "{errors}"
    );
    assert_eq!(user_texts(&server.requests()[0].body), ["say hello"]);
}

#[test]
fn a_session_starts_without_notes_when_the_file_is_damaged_and_says_why() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    keep_two(&scratch);
    let halter_home = scratch.path().join("home/.halter/notes");
    let project = fs::read_dir(halter_home).unwrap().next().unwrap().unwrap();
    let damaged = "{\"type\":\"\\u001b[2Jcleared\"}\n";
    fs::write(project.path().join("notes.jsonl"), damaged).unwrap();

    let run = output(scratch.run("say hello", &["--sandbox", "os"]));

    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let errors = String::from_utf8(run.stderr).unwrap();
    assert!(
        errors.contains("halter: The session starts without your notes: line 1 of the notes in ")
            && errors.contains("\\u{1b}[2Jcleared")
            && !errors.contains('\u{1b}'),
        "{errors}"
    );
    assert_eq!(user_texts(&server.requests()[0].body), ["say hello"]);
}

#[test]
fn halter_notes_lists_the_notes_of_the_project_it_is_pointed_at() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    keep_two(&scratch);
    let workspace = scratch.workspace();
    let list = |folder: &std::path::Path| {
        let mut command = scratch.halter(&["notes", "--workspace", folder.to_str().unwrap()]);
        command.env("TZ", "UTC");
        output(command)
    };

    let listed = list(&workspace);
    let elsewhere = list(scratch.path());

    assert_eq!(listed.status.code(), Some(0), "{listed:?}");
    let text = String::from_utf8(listed.stdout.clone()).unwrap();
    let texts: Vec<&str> = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("  "))
        .collect();
    assert_eq!(
        texts,
        [
            "Halter won't send these until you keep them.",
            "- Nobody said yes.",
            "Halter sends these to every new session.",
            "- The API client is generated.",
            "- Use tabs."
        ]
    );
    assert_eq!(
        last_error_line(&listed),
        "halter: 1 waiting for your answer, 2 kept. Start halter and type /notes to answer or change them."
    );
    assert_eq!(elsewhere.status.code(), Some(0), "{elsewhere:?}");
    assert!(elsewhere.stdout.is_empty(), "{elsewhere:?}");
}

#[test]
fn halter_notes_says_what_is_wrong_with_a_folder_or_a_damaged_file() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    keep_two(&scratch);
    let file = notes_file(&scratch);
    let workspace = scratch.workspace();
    let list = |folder: &str| output(scratch.halter(&["notes", "--workspace", folder]));

    let gone = list(workspace.join("gone").to_str().unwrap());
    assert_eq!(gone.status.code(), Some(2), "{gone:?}");
    assert!(
        last_error_line(&gone).contains("cannot use the workspace"),
        "{gone:?}"
    );

    let project = fs::read_dir(scratch.path().join("home/.halter/notes"));
    let project = project.unwrap().next().unwrap().unwrap().path();
    fs::write(
        project.join("notes.jsonl"),
        "{\"type\":\"\\u001b[2Jcleared\"}\n",
    )
    .unwrap();
    assert!(file.read().is_err());
    let damaged = list(workspace.to_str().unwrap());
    assert_eq!(damaged.status.code(), Some(2), "{damaged:?}");
    let line = last_error_line(&damaged);
    assert!(
        line.contains("line 1 of the notes in ") && line.contains("\\u{1b}[2Jcleared"),
        "{line}"
    );
    assert!(damaged.stdout.is_empty(), "{damaged:?}");
}
