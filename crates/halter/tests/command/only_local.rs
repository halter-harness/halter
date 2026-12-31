//! Sessions where a policy file allows only models that run on this machine.

use std::fs;

use serde_json::json;

use crate::model_server::{ModelServer, Reply, text};
use crate::scratch::{Scratch, last_error_line, output};
use crate::screen::{Last, OnTerminal};

const ONLY_LOCAL: &str = "[rules]\nlocal_only = true\n";

/// What a server says that isn't Ollama and has the model of the made-up profile, as it is asked
/// before a session starts.
fn says_it_has_the_model() -> [Reply; 2] {
    let models = json!({"data": [{"id": "example-model-1", "owned_by": "vllm"}]});
    [Reply::Status(404, json!({})), Reply::Status(200, models)]
}

/// Has the project's own policy file allow only local models.
fn only_local_in_the_project(scratch: &Scratch) {
    let folder = scratch.workspace().join(".halter");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("policy.toml"), ONLY_LOCAL).unwrap();
}

#[test]
fn a_project_that_allows_only_local_models_runs_one_and_refuses_the_rest() {
    let [ollama, models] = says_it_has_the_model();
    let server = ModelServer::start_to_be_found(vec![ollama, models, text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    only_local_in_the_project(&scratch);

    let ran = output(scratch.run("fix the dates", &[]));
    assert_eq!(ran.status.code(), Some(0), "{}", last_error_line(&ran));
    assert_eq!(server.finish().len(), 3);

    let hosted = ["--base-url", "https://models.example/v1"];
    let refused = output(scratch.run("fix the dates", &hosted));
    assert_eq!(refused.status.code(), Some(2));
    let why = last_error_line(&refused);
    let says = "the project's policy file allows only models that run on this machine, and \
                example-model-1 runs elsewhere";
    assert!(why.contains(says), "{why}");
}

#[test]
fn a_session_at_the_terminal_opens_on_a_hosted_model_and_sends_it_nothing() {
    let scratch = Scratch::new("https://models.example/v1");
    only_local_in_the_project(&scratch);
    let mut halter = OnTerminal::start(&scratch);
    let why = "Only local models are allowed, and example-model-1 runs elsewhere.";
    halter.written.wait_for_a_row("Choose a model");
    halter
        .written
        .wait_for_a_row("Nothing can be sent yet: example-model-1 runs elsewhere.");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    halter.press("fix the dates");
    halter.press_until_a_row("\r", why);
    let (ended, written) = halter.end_with(Last::Keys("\u{3}\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let record = scratch
        .sessions()
        .join(scratch.session_id())
        .join("record.jsonl");
    let record = fs::read_to_string(record).unwrap();
    assert!(!record.contains("fix the dates"), "{record}");
}

#[test]
fn only_local_models_are_not_switched_on_under_a_hosted_reviewer() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    let own = scratch.path().join("profile.toml");
    let hosted = fs::read_to_string(&own)
        .unwrap()
        .replace(&server.base_url, "https://models.example/v1")
        .replace("example-model-1", "example-reviewer");
    let reviewer = scratch.path().join("reviewer.toml");
    fs::write(&reviewer, hosted).unwrap();
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let text = format!("[review]\nprofile = \"{}\"\n", reviewer.display());
    fs::write(&policy, &text).unwrap();
    let flags = ["--profile", own.to_str().unwrap(), "--mode", "allow"];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[]);
    halter.written.wait_for_a_row("Type what you want done");
    // It would answer again each time that the session is opened anew, as for another model.
    halter.press("\u{1b}[Z");
    halter.written.wait_for_a_row("Ask mode.");

    halter.press("/settings\r");
    halter.written.wait_for_a_row("Approvals");
    halter.press(&"\u{1b}[B".repeat(11));
    halter.written.wait_for_a_row("Local only");
    halter.press_until_a_row("\r", "example-reviewer runs");
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(fs::read_to_string(&policy).unwrap(), text);
}

#[test]
fn a_session_on_a_hosted_model_is_not_resumed_where_only_local_ones_are_allowed() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let ran = output(scratch.run("fix the dates", &[]));
    assert_eq!(ran.status.code(), Some(0), "{}", last_error_line(&ran));
    let record = scratch
        .sessions()
        .join(scratch.session_id())
        .join("record.jsonl");
    let hosted = fs::read_to_string(&record)
        .unwrap()
        .replace(&server.base_url, "https://models.example/v1");
    fs::write(&record, &hosted).unwrap();
    only_local_in_the_project(&scratch);

    let refused = output(scratch.resume(&["go on"]));

    assert_eq!(refused.status.code(), Some(2));
    let why = last_error_line(&refused);
    assert!(why.contains("example-model-1 runs elsewhere"), "{why}");
    assert_eq!(fs::read_to_string(&record).unwrap(), hosted);
}
