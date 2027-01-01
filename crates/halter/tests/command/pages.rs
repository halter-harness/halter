//! Tests of the folder where commands write the files of pages.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use serde_json::json;

use crate::model_server::{ModelServer, text, tool_call};
use crate::named_files::desktop;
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
    // The model of a session keeps the tools it was told of.
    let tools = |request: usize| server.requests()[request].body["tools"].clone();
    assert!(tools(0).to_string().contains("\"show\""), "{}", tools(0));
    assert_eq!(tools(2), tools(0));
}

#[test]
fn a_document_opens_in_the_browser_and_again_on_a_key() {
    let write = "printf '# Three agents\\n\\nWords\\n' > \"$HALTER_PAGES/report.md\"";
    let show = json!({"path": "$HALTER_PAGES/report.md"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": write})),
        tool_call("call_2", "show", &show),
        text("It is there."),
        tool_call("call_3", "show", &show),
        text("It is there again."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let (programs, opened) = desktop(&scratch);
    let path = std::env::var("PATH").unwrap_or_default();
    let path = format!("{}:{path}", programs.display());
    let profile = scratch.path().join("profile.toml");
    let args = ["--sandbox", "os", "--no-checkpoints", "--profile"];
    let args: Vec<&str> = args.into_iter().chain(profile.to_str()).collect();
    let env = [
        ("PATH", path.as_str()),
        ("SSH_CONNECTION", ""),
        ("DISPLAY", ":0"),
    ];
    let mut halter = OnTerminal::start_with_env(&scratch, &args, &env);
    halter.written.wait_for("Type what you want done");
    halter.press("write a report\r");
    halter.written.wait_for_a_row("Opened in your browser.");
    wait_for_the_prompts_end(&mut halter, &scratch);

    // Only the user can read the file, and it holds the page.
    let place = PathBuf::from(fs::read_to_string(&opened).unwrap());
    let mode = fs::metadata(&place).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let page = fs::read_to_string(&place).unwrap();
    assert!(page.contains("<title>Three agents</title>"), "{page}");
    assert!(page.contains("<p>Words</p>"), "{page}");
    fs::remove_file(&opened).unwrap();

    // The second version waits for the key.
    halter.press("once more\r");
    halter.written.wait_for_a_row("opens it in your browser.");
    wait_for_the_prompts_end(&mut halter, &scratch);
    assert!(!opened.exists());
    halter.press("\u{13}");
    halter
        .written
        .wait_until("the page in the browser", || opened.exists());
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(
        fs::read_to_string(&opened).unwrap(),
        place.to_str().unwrap()
    );
    let told = result(&server, 2);
    let start = "Three agents: document, version 1. It is open in the user's browser.";
    assert_eq!(told, start);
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
        // Nor the tool that shows them.
        let tools = server.requests()[request].body["tools"].to_string();
        assert!(!tools.contains("\"show\""), "{tools}");
    }
    assert_eq!(project(&scratch), None);
}
