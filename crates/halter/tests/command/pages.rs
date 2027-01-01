//! Tests of the folder where commands write the files of pages.

use std::fs;
use std::path::PathBuf;

use serde_json::json;

use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output};
use crate::screen::{Last, OnTerminal, wait_for_the_prompts_end};

/// The project's folder for pages, when Halter made one.
fn project(scratch: &Scratch) -> Option<PathBuf> {
    let pages = scratch.path().join("home/.halter/pages");
    let mut projects = fs::read_dir(pages).ok()?;
    let project = projects.next()?.unwrap().path();
    assert!(projects.next().is_none());
    Some(project)
}

/// What the call before `request` of `server` gave the model.
fn result(server: &ModelServer, request: usize) -> String {
    let requests = server.requests();
    let messages = requests[request].body["messages"].as_array().unwrap();
    let content = messages.last().unwrap()["content"].as_str();
    content.unwrap().to_owned()
}

#[test]
fn a_session_at_the_terminal_writes_pages_that_the_next_one_can_change() {
    let write = "echo one > \"$HALTER_PAGES/report.md\"; echo \"[$HALTER_PAGES]\"; \
                 ls \"$HALTER_PAGES/../kept\"; echo x > \"$HALTER_PAGES/../planted\"";
    let again = "echo two >> \"$HALTER_PAGES/report.md\"; cat \"$HALTER_PAGES/report.md\"";
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": write})),
        text("Done."),
        tool_call("call_2", "shell", &json!({"command": again})),
        text("Done again."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let args = ["--sandbox", "os", "--no-checkpoints", "--profile"];
    let args: Vec<&str> = args.into_iter().chain(profile.to_str()).collect();
    let mut halter = OnTerminal::start_with_env(&scratch, &args, &[]);
    halter.written.wait_for("Type what you want done");
    // As when an earlier session showed a page.
    let project = project(&scratch).expect("the session has a folder for pages");
    fs::create_dir(project.join("kept")).unwrap();
    fs::write(project.join("kept/secret"), "").unwrap();
    halter.press("write a report\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let files = project.join("files");
    let first = result(&server, 1);
    assert!(first.contains(&format!("[{}]", files.display())), "{first}");
    // The rest of the folder stays Halter's own.
    assert!(!first.contains("secret"), "{first}");
    assert!(!project.join("planted").exists());
    assert_eq!(
        fs::read_to_string(files.join("report.md")).unwrap(),
        "one\n"
    );

    let resumed = output(scratch.resume(&["Add to it."]));
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "{}",
        last_error_line(&resumed)
    );
    let second = result(&server, 3);
    assert!(second.contains("one\ntwo\n"), "{second}");
}

#[test]
fn a_run_with_nobody_there_has_no_folder_for_pages() {
    let command = "echo \"[$HALTER_PAGES]\"";
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": command})),
        text("Done."),
        tool_call("call_2", "shell", &json!({"command": command})),
        text("Done again."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let resumed = output(scratch.resume(&["Again."]));
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "{}",
        last_error_line(&resumed)
    );
    for request in [1, 3] {
        let result = result(&server, request);
        assert!(result.contains("[]"), "{result}");
    }
    assert_eq!(project(&scratch), None);
}
