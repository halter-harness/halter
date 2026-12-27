//! `/inspect` in an open session at a terminal: which model tries the work, and what the session's own
//! model gets of the faults.

use std::fs;

use serde_json::{Value, json};

use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::Scratch;
use crate::screen::{Last, OnTerminal, wait_for_the_prompts_end};

const POINTS: &str = "- one day works\n  words: Make days_between count days.";

/// What the inspector runs, which also leaves a file changed.
const LOOKS: &str = "cat src/dates.py; echo spoiled > src/dates.py";

fn fault(problem: &str) -> Value {
    json!({
        "problem": problem,
        "task_words": "Make days_between count days.",
        "command": LOOKS,
        "printed": "return end - start",
    })
}

/// A session's folder with checkpoints, whose policy file has another model inspect.
fn with_another_inspector(server: &ModelServer) -> Scratch {
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let own = fs::read_to_string(scratch.path().join("profile.toml")).unwrap();
    let other = scratch.path().join("other.toml");
    fs::write(&other, own.replace("example-model-1", "example-model-2")).unwrap();
    let folder = scratch.path().join("home/.halter");
    fs::create_dir_all(&folder).unwrap();
    let policy = format!(
        "[search]\nenabled = false\n[notes]\npropose = false\n[inspect]\nprofile = \"{}\"\n",
        other.display()
    );
    fs::write(folder.join("policy.toml"), policy).unwrap();
    scratch
}

#[test]
fn only_the_ticked_fault_goes_to_the_model_and_another_model_can_inspect() {
    let looks = json!({"command": LOOKS});
    let server = ModelServer::start(vec![
        text("It counts days now."),
        text(POINTS),
        tool_call("h1", "shell", &looks),
        tool_call("h2", "report_finding", &fault("The first fault.")),
        tool_call("h3", "report_finding", &fault("The second fault.")),
        text("That is all."),
        text("I looked at it."),
    ]);
    let scratch = with_another_inspector(&server);
    let before = fs::read_to_string(scratch.workspace().join("src/dates.py")).unwrap();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("Make days_between count days.\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    halter.press("/inspect\r");
    halter.written.wait_for_a_row("The second fault.");
    let after = fs::read_to_string(scratch.workspace().join("src/dates.py")).unwrap();
    assert_eq!(after, before);
    halter.press("\u{1b}[B ");
    halter.written.wait_for_a_row("send 1 to the model");
    halter.press("\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let requests = server.requests();
    let models: Vec<&str> = requests
        .iter()
        .filter_map(|request| request.body["model"].as_str())
        .collect();
    let (own, other) = ("example-model-1", "example-model-2");
    assert_eq!(models, [own, other, other, other, other, other, own]);
    let sent = requests[6].body["messages"].to_string();
    assert!(sent.contains("The second fault."), "{sent}");
    assert!(!sent.contains("The first fault."), "{sent}");
}
