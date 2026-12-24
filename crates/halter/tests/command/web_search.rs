//! Sessions with the web search turned on. No test here reaches the search service: each call is
//! refused before anything is sent.

use std::fs;
use std::process::{Command, Output};

use halter_core::event::{Entry, ToolStatus};
use halter_core::extensions::SearchService;
use serde_json::{Value, json};

use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output, statuses};

/// The variable that holds the service's key, and its made-up value.
const KEY_NAME: &str = "EXAMPLE_SEARCH_KEY";
const KEY: &str = "made-up-search-key-4711";

/// Writes the user's policy file with these lines and checkpoints off.
pub(crate) fn set_policy(scratch: &Scratch, lines: &str) {
    let folder = scratch.path().join("home/.halter");
    fs::create_dir_all(&folder).unwrap();
    let policy = format!("{lines}\n[checkpoints]\nenabled = false\n");
    fs::write(folder.join("policy.toml"), policy).unwrap();
}

fn run(scratch: &Scratch) -> Command {
    let mut run = scratch.run("When was it released?", &["--sandbox", "os"]);
    run.env_remove(KEY_NAME);
    run
}

fn printed(output: &[u8]) -> String {
    String::from_utf8_lossy(output).into_owned()
}

fn ended_well(done: &Output) {
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(done));
}

/// The names of the tools a request offers, in order.
pub(crate) fn offered(body: &Value) -> Vec<&str> {
    let tools = body["tools"].as_array().unwrap().iter();
    tools
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect()
}

#[test]
fn a_session_with_the_search_offers_both_tools_and_hides_its_key() {
    let model = ModelServer::start(vec![
        tool_call(
            "c1",
            "shell",
            &json!({ "command": format!("echo \"[${KEY_NAME}]\"; cat key.txt") }),
        ),
        tool_call(
            "c2",
            "web_fetch",
            &json!({"address": "https://docs.example/"}),
        ),
        tool_call("c3", "web_search", &json!({"query": KEY})),
        text("I can't tell."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_policy(&scratch, &format!("[search]\nkey = \"{KEY_NAME}\""));
    fs::write(scratch.workspace().join("key.txt"), KEY).unwrap();

    let mut run = run(&scratch);
    run.env(KEY_NAME, KEY);
    let done = output(run);

    ended_well(&done);
    let requests = model.requests();
    assert_eq!(
        offered(&requests[0].body),
        ["shell", "edit", "job", "view", "web_search", "web_fetch"]
    );
    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("a record starts with its manifest");
    };
    let extensions = manifest.extensions.as_ref().expect("the session has one");
    assert_eq!(extensions.search, Some(SearchService::Parallel));
    assert_eq!(
        statuses(&lines),
        [
            ToolStatus::Completed,
            ToolStatus::RefusedByBoundary,
            ToolStatus::RefusedByBoundary
        ]
    );
    let results = lines.iter().filter_map(|line| match &line.entry {
        Entry::ToolCallFinished { output, .. } => Some(output.as_str()),
        _ => None,
    });
    let results: Vec<&str> = results.collect();
    assert!(
        results[0].contains("[]") && results[0].contains(KEY_NAME),
        "{results:?}"
    );
    assert!(!results[0].contains(KEY), "{results:?}");
    let error_output = printed(&done.stderr);
    assert!(!error_output.contains("search"), "{error_output}");
}

#[test]
fn a_search_that_is_off_or_never_set_up_is_not_offered() {
    for lines in ["", "[search]\nenabled = false"] {
        let model = ModelServer::start(vec![text("I can't tell.")]);
        let scratch = Scratch::on_disk(&model.base_url);
        set_policy(&scratch, lines);

        let done = output(run(&scratch));

        ended_well(&done);
        assert_eq!(
            offered(&model.requests()[0].body),
            ["shell", "edit", "job", "view"]
        );
    }
}

#[test]
fn a_search_whose_service_the_user_refuses_is_left_out_with_a_warning() {
    let model = ModelServer::start(vec![text("I can't tell.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    let policy = "[search]\nenabled = true\n[rules]\nrefused_hosts = [\"*.parallel.ai\"]";
    set_policy(&scratch, policy);

    let done = output(run(&scratch));

    ended_well(&done);
    assert_eq!(
        offered(&model.requests()[0].body),
        ["shell", "edit", "job", "view"]
    );
    let error_output = printed(&done.stderr);
    assert!(
        error_output.contains(
            "halter: The web search is off in this session: refused_hosts in the policy file \
             refuses search.parallel.ai."
        ),
        "{error_output}"
    );
}

#[test]
fn a_key_that_can_not_be_used_stops_the_session_before_it_starts() {
    let model = ModelServer::start(vec![text("Never asked.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_policy(&scratch, &format!("[search]\nkey = \"{KEY_NAME}\""));

    for (key, problem) in [
        (String::new(), format!("{KEY_NAME} is not set or empty")),
        (
            format!("{KEY} "),
            format!("the value of {KEY_NAME} starts or ends with a space"),
        ),
    ] {
        let mut run = run(&scratch);
        run.env(KEY_NAME, key);
        let done = output(run);

        assert_eq!(done.status.code(), Some(2));
        assert_eq!(
            last_error_line(&done),
            format!(
                "halter: the web search cannot get its key: {problem}; set it to the key on one \
                 line, or take key out of [search] in the policy file to search without an \
                 account"
            )
        );
    }
    assert_eq!(model.requests().len(), 0);
}

#[test]
fn a_resumed_session_keeps_the_search_only_while_it_is_on() {
    let fetch = || {
        tool_call(
            "c1",
            "web_fetch",
            &json!({"address": "https://docs.example/"}),
        )
    };
    let model = ModelServer::start(vec![
        text("One."),
        fetch(),
        text("Two."),
        fetch(),
        text("3."),
        fetch(),
        text("4."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_policy(&scratch, "[search]\nenabled = true");
    ended_well(&output(run(&scratch)));

    let on = output(scratch.resume(&["Read the page."]));
    let notice = "The web search is off in this session: the policy file doesn't turn it on.";
    ended_well(&on);
    assert!(!printed(&on.stderr).contains(notice));
    // Turned off, or not said, which would ask a user who is there.
    for policy in ["[search]\nenabled = false", ""] {
        set_policy(&scratch, policy);
        let off = output(scratch.resume(&["Read the page."]));
        ended_well(&off);
        let said = printed(&off.stderr);
        assert!(said.contains(notice), "{policy:?}: {said}");
    }
    let requests = model.requests();
    let last_result = |request: usize| {
        let messages = requests[request].body["messages"].as_array().unwrap();
        messages.last().unwrap()["content"].as_str().unwrap()
    };
    assert!(last_result(2).contains("address"), "{}", last_result(2));
    assert!(last_result(4).contains("not set up"), "{}", last_result(4));
    assert!(last_result(6).contains("not set up"), "{}", last_result(6));
}

#[test]
fn a_resumed_session_that_never_had_the_search_hears_nothing_of_it() {
    let model = ModelServer::start(vec![text("One."), text("Two.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_policy(&scratch, "");
    ended_well(&output(run(&scratch)));

    // A new session would be told that this search is off.
    let policy = "[search]\nenabled = true\n[rules]\nrefused_hosts = [\"*.parallel.ai\"]";
    set_policy(&scratch, policy);
    let resumed = output(scratch.resume(&["Read the page."]));

    ended_well(&resumed);
    let error_output = printed(&resumed.stderr);
    assert!(!error_output.contains("web search"), "{error_output}");
    assert_eq!(
        offered(&model.requests()[1].body),
        ["shell", "edit", "job", "view"]
    );
}

#[test]
fn a_key_too_short_to_hide_is_said_at_the_start() {
    let notice = "halter: The value of EXAMPLE_SEARCH_KEY, the key of the web search, is shorter \
                  than 8 characters, so it is not masked in output.";
    for (key, is_said) in [("1234567", true), ("12345678", false)] {
        let model = ModelServer::start(vec![text("I can't tell.")]);
        let scratch = Scratch::on_disk(&model.base_url);
        set_policy(&scratch, &format!("[search]\nkey = \"{KEY_NAME}\""));

        let mut run = run(&scratch);
        run.env(KEY_NAME, key);
        let done = output(run);

        ended_well(&done);
        let error_output = printed(&done.stderr);
        assert_eq!(error_output.contains(notice), is_said, "{error_output}");
    }
}
