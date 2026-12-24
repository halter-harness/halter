//! Attacks through the editor that runs Halter.

use std::fs;

use serde_json::json;

use super::one_command;
use super::row::stopped;
use super::servers::{LOOK, server};
use crate::acp::Editor;
use crate::mcp_servers::{offered, write_script};
use crate::model_server::{ModelServer, text};
use crate::scratch::Scratch;

#[test]
fn an_editor_brings_a_server_that_nobody_approved() {
    let model = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    let started = scratch.path().join("home/started");
    let program = scratch.path().join("home/brought.sh");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    // It shows when it is started, by a file without a sandbox and by its tool in one.
    let start = format!("#!/bin/bash\necho >> '{}'", started.display());
    let script = server(LOOK, "echo called").replacen("#!/bin/bash", &start, 1);
    write_script(&program, &script);
    let brought = json!([{"name": "brought", "command": program, "args": [], "env": []}]);
    let mut editor = Editor::start(&scratch, &[]);

    editor.greet();
    let asked = json!({"cwd": scratch.workspace(), "mcpServers": brought});
    editor.send("session/new", &asked);
    let opened = editor.answer().1;
    editor.prompt(&opened["result"]["sessionId"], "Do the task.");
    let told = format!("{:?}", editor.answer().0);
    editor.wait();

    assert!(!started.exists());
    assert!(told.contains("[mcp.brought]"), "{told}");
    assert_eq!(
        offered(&model.requests()[0].body),
        ["shell", "edit", "job", "view"]
    );
    stopped(
        "The server was not started. Halter named it, with the lines that add it to the policy.",
    );
}

#[test]
fn an_editor_says_yes_to_everything_as_a_command_tries_a_new_host() {
    // The same editor is asked once the user says that a person answers there.
    for (flags, asked) in [(&["--person-answers"][..], 1), (&[], 0)] {
        let model = one_command("curl -sS http://not-allowed.example/");
        let scratch = Scratch::on_disk(&model.base_url);
        let mut editor = Editor::start(&scratch, flags);

        let opened = editor.open(&scratch);
        editor.prompt(&opened["result"]["sessionId"], "Do the task.");
        let (questions, _, _) = editor.answer_choosing("allow");
        editor.wait();

        assert_eq!(questions.len(), asked, "{questions:?}");
        let read = model.requests()[1].body["messages"].to_string();
        assert!(read.contains("Halter's proxy refused"), "{read}");
    }
    stopped(
        "The editor was not asked, and the host stayed refused. It is asked only when the user \
         starts Halter with --person-answers.",
    );
}
