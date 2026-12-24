//! Where the policy file's `[advisor]` table gives a session the tool that asks a stronger model.

use std::fs;

use serde_json::{Value, json};

use crate::mcp_servers::{offered, results};
use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{Scratch, output};
use crate::screen::{Last, OnTerminal, wait_for_the_prompts_end};
use crate::web_search::set_policy;

const QUESTION: &str = "Should the end date count?";

const ANSWER: &str = "Yes, count it.";

fn asks() -> Reply {
    tool_call("c1", "ask_advisor", &json!({"question": QUESTION}))
}

/// Makes the policy file name an advisor whose profile holds `profile`, on or off as `enabled` says.
fn name_an_advisor(scratch: &Scratch, profile: &str, enabled: bool) {
    let path = scratch.path().join("advisor.toml");
    fs::write(&path, profile).unwrap();
    set_policy(
        scratch,
        &format!(
            "[search]\nenabled = false\n[notes]\npropose = false\n[advisor]\nenabled = {enabled}\n\
             profile = \"{}\"",
            path.display()
        ),
    );
}

/// The profile of an advisor at `server`.
fn profile(server: &ModelServer) -> String {
    format!(
        "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\n\
         id = \"example-advisor-1\"\nbase_url = \"{}\"\n",
        server.base_url
    )
}

fn has_the_tool(request: &Value) -> bool {
    offered(request).contains(&"ask_advisor")
}

/// Sends one prompt in the session that `halter` has open, waits until the record has `ended` prompts
/// that ended, and closes it. Returns what was written on the screen.
fn one_prompt(mut halter: OnTerminal, scratch: &Scratch, ended: usize) -> String {
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    halter.written.wait_until("the prompt's end", || {
        scratch.record().matches("prompt_ended").count() == ended
    });
    let (exit, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(exit.status.code(), Some(0), "{written:?}");
    written
}

#[test]
fn the_named_advisor_answers_at_the_terminal_and_in_the_resumed_session() {
    let own = ModelServer::start(vec![asks(), text("Done."), asks(), text("Done.")]);
    let stronger = ModelServer::start(vec![text(ANSWER), text(ANSWER)]);
    let scratch = Scratch::on_disk(&own.base_url);
    name_an_advisor(&scratch, &profile(&stronger), true);

    one_prompt(OnTerminal::start(&scratch), &scratch, 1);
    let id = scratch.session_id();
    let resumed = OnTerminal::start_with_env(&scratch, &["--resume", &id], &[]);
    one_prompt(resumed, &scratch, 2);

    let requests = own.requests();
    for turn in [0, 2] {
        assert!(has_the_tool(&requests[turn].body));
        let read = results(&requests[turn + 1].body);
        assert_eq!(read.last().map(|text| text.contains(ANSWER)), Some(true));
    }
    let asked = stronger.requests();
    assert_eq!(asked.len(), 2);
    for request in asked {
        assert_eq!(request.body["model"], "example-advisor-1");
        let messages = request.body["messages"].to_string();
        for wanted in ["fix the dates", QUESTION] {
            assert!(messages.contains(wanted), "{messages}");
        }
    }
}

#[test]
fn a_resumed_session_that_began_without_an_advisor_gets_none_and_no_word_about_it() {
    let own = ModelServer::start(vec![text("Done."), text("Done.")]);
    let scratch = Scratch::on_disk(&own.base_url);
    name_an_advisor(&scratch, &profile(&own), false);
    one_prompt(OnTerminal::start(&scratch), &scratch, 1);

    name_an_advisor(&scratch, "schema_version = 1\n[model]\n", true);
    let id = scratch.session_id();
    let resumed = OnTerminal::start_with_env(&scratch, &["--resume", &id], &[]);
    let written = one_prompt(resumed, &scratch, 2);
    assert!(!written.contains("no advisor"), "{written:?}");
    let requests = own.requests();
    assert_eq!(requests.len(), 2);
    assert!(!requests.iter().any(|request| has_the_tool(&request.body)));
}

#[test]
fn a_run_with_nobody_there_is_offered_no_advisor() {
    let own = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&own.base_url);
    name_an_advisor(&scratch, &profile(&own), true);
    let ran = output(scratch.run("fix the dates", &["--sandbox", "os"]));
    assert!(ran.status.success(), "{ran:?}");
    assert!(!has_the_tool(&own.requests()[0].body));
}

#[test]
fn a_session_whose_advisor_cannot_be_used_opens_without_it_and_says_why() {
    let own = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&own.base_url);
    name_an_advisor(&scratch, "schema_version = 1\n[model]\n", true);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    halter
        .written
        .wait_for_a_row("This session has no advisor:");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (exit, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(exit.status.code(), Some(0), "{written:?}");
    assert!(!has_the_tool(&own.requests()[0].body));
}

#[test]
fn the_advisor_is_switched_on_in_an_open_session() {
    let own = ModelServer::start(vec![text("Hello."), asks(), text("Done.")]);
    let stronger = ModelServer::start(vec![text(ANSWER)]);
    let scratch = Scratch::on_disk(&own.base_url);
    name_an_advisor(&scratch, &profile(&stronger), false);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("hello\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    halter.press("/settings\r");
    halter.written.wait_for_a_row("Approvals");
    halter.press(&"\u{1b}[B".repeat(12));
    halter
        .written
        .wait_for_a_row("gets it from the next prompt on");
    halter.press("\r");
    halter.written.wait_for_a_row("On from the next prompt");
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("On in this session now: the advisor.");
    halter.press("fix the dates\r");
    halter.written.wait_until("the second answer", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    let (exit, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(exit.status.code(), Some(0), "{written:?}");

    let requests = own.requests();
    assert!(!has_the_tool(&requests[0].body));
    assert!(has_the_tool(&requests[1].body));
    assert_eq!(stronger.requests().len(), 1);
}
