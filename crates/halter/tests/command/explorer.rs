//! Where the policy file's `[explore]` table gives a session the tool that asks explorers.

use std::fs;

use serde_json::{Value, json};

use crate::mcp_servers::{offered, results};
use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, output};
use crate::screen::{
    CLEAR_SCREEN, Last, OnTerminal, PAGER_READY, start_with_saving_pager, wait_for_the_prompts_end,
};
use crate::web_search::set_policy;

const ANSWER: &str = "src/dates.py:2 subtracts them.";

/// A session's folder whose policy file switches explorers on.
fn with_explorers(server: &ModelServer) -> Scratch {
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(
        &scratch,
        "[search]\nenabled = false\n[notes]\npropose = false\n[explore]\nenabled = true",
    );
    scratch
}

fn has_the_tool(request: &Value) -> bool {
    offered(request).contains(&"explore")
}

fn is_told_of_three_tools(request: &Value) -> bool {
    let prompt = request["messages"][0]["content"].to_string();
    prompt.contains("You have three tools.") && prompt.contains("`explore` asks a helper")
}

#[test]
fn the_model_asks_an_explorer_at_the_terminal_and_in_the_resumed_session() {
    let question = json!({"question": "Where are two dates subtracted?"});
    let asks_and_goes_on = || {
        let asks = tool_call("c1", "explore", &question);
        vec![asks, text(ANSWER), text("I found it.")]
    };
    let server = ModelServer::start(
        [asks_and_goes_on(), asks_and_goes_on()]
            .into_iter()
            .flatten()
            .collect(),
    );
    let scratch = with_explorers(&server);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let id = scratch.session_id();
    let mut halter = OnTerminal::start_with_env(&scratch, &["--resume", &id], &[]);
    halter.written.wait_for("Type what you want done");
    halter.press("and once more\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let requests = server.requests();
    for turn in [0, 3] {
        assert!(has_the_tool(&requests[turn].body));
        assert!(is_told_of_three_tools(&requests[turn].body));
        let explorers = &requests[turn + 1].body;
        assert_eq!(offered(explorers), ["shell"]);
        let messages = explorers["messages"].to_string();
        assert!(messages.contains("You answer one question"), "{messages}");
        assert!(messages.contains("Where are two dates"), "{messages}");
        assert!(!messages.contains("fix the dates"), "{messages}");
        let read = results(&requests[turn + 2].body);
        assert_eq!(read.last().map(|text| text.contains(ANSWER)), Some(true));
    }
}

#[test]
fn a_session_that_began_without_explorers_has_none_when_it_is_resumed() {
    let question = json!({"question": "Where are two dates subtracted?"});
    let server = ModelServer::start(vec![
        text("Hello."),
        tool_call("c1", "explore", &question),
        text("I can't ask."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let quiet = "[search]\nenabled = false\n[notes]\npropose = false";
    set_policy(&scratch, quiet);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("hello\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    set_policy(&scratch, &format!("{quiet}\n[explore]\nenabled = true"));
    let id = scratch.session_id();
    let mut halter = OnTerminal::start_with_env(&scratch, &["--resume", &id], &[]);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let requests = server.requests();
    assert!(!has_the_tool(&requests[0].body));
    assert!(!is_told_of_three_tools(&requests[0].body));
    assert!(!has_the_tool(&requests[1].body));
    assert_eq!(requests.len(), 3);
    assert!(!scratch.record().contains("helper_started"));
}

#[test]
fn no_model_is_offered_an_explorer_without_a_person_or_without_a_sandbox() {
    let server = ModelServer::start(vec![text("Done."), text("Done.")]);
    let scratch = with_explorers(&server);
    let ran = output(scratch.run("fix the dates", &["--sandbox", "os"]));
    assert!(ran.status.success(), "{ran:?}");

    let scratch = with_explorers(&server);
    let profile = scratch.path().join("profile.toml");
    let flags = [
        "--profile",
        profile.to_str().unwrap(),
        "--sandbox",
        "outside",
    ];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[]);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert!(!has_the_tool(&request.body));
    }
}

/// Opens the settings page on the explorers and switches them.
fn switch_them(halter: &mut OnTerminal, about: &str, then: &str) {
    halter.press("/settings\r");
    halter.written.wait_for_a_row("Approvals");
    halter.press(&"\u{1b}[B".repeat(12));
    halter.written.wait_for_a_row(about);
    halter.press("\r");
    halter.written.wait_for_a_row(then);
    halter.press("\u{1b}");
}

#[test]
fn explorers_are_switched_in_an_open_session_and_their_conversations_can_be_read() {
    let question = json!({"question": "Where are two dates subtracted?"});
    let server = ModelServer::start(vec![
        text("Hello."),
        tool_call("c1", "explore", &question),
        text(ANSWER),
        text("I found it."),
        tool_call("c2", "explore", &question),
        text("I can't ask."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(
        &scratch,
        "[search]\nenabled = false\n[notes]\npropose = false",
    );
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("hello\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    let from_the_next = "gets it from the next prompt on";
    switch_them(&mut halter, from_the_next, "On from the next prompt");
    halter
        .written
        .wait_for_a_row("On in this session now: explorers.");
    halter.press("fix the dates\r");
    let prompts_ended = |scratch: &Scratch| scratch.record().matches("prompt_ended").count();
    halter
        .written
        .wait_until("the second answer", || prompts_ended(&scratch) == 2);
    halter.written.wait_for_a_row("I found it.");

    halter.press("/helpers\r");
    halter.written.wait_for_a_row("explorer");
    let before_the_pager = halter.written.seen.len();
    halter.press("\r");
    halter.written.wait_for_after(PAGER_READY, before_the_pager);
    let after_the_pager = halter.written.seen.len();
    // The terminal is back in its normal mode for the pager, so a key reaches it with Enter.
    halter.press("\r");
    halter.written.wait_for_after(CLEAR_SCREEN, after_the_pager);
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("I found it.");
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    for wanted in ["Where are two dates subtracted?", ANSWER] {
        assert!(shown.contains(wanted), "{wanted:?} in {shown:?}");
    }
    assert!(!shown.contains("I found it."), "{shown:?}");

    switch_them(
        &mut halter,
        "refuses every call",
        "can't ask explorers in this",
    );
    // Together with the next letter, the Escape would be one key and close nothing.
    halter.written.wait_for_a_row("I found it.");
    halter.press("and once more\r");
    halter
        .written
        .wait_until("the third answer", || prompts_ended(&scratch) == 3);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let requests = server.requests();
    assert!(!has_the_tool(&requests[0].body));
    assert!(has_the_tool(&requests[1].body));
    let refused = results(&requests[5].body);
    let refused = refused.last().unwrap();
    assert!(
        refused.contains("the user switched the tool explore off"),
        "{refused}"
    );
    assert_eq!(requests.len(), 6);
}

#[test]
fn explorers_that_the_policy_file_has_on_by_now_are_given_to_the_open_session_alone() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::on_disk(&server.base_url);
    let quiet = "[search]\nenabled = false\n[notes]\npropose = false\n";
    set_policy(&scratch, quiet);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    set_policy(&scratch, &format!("{quiet}[explore]\nenabled = true\n"));

    let from_the_next = "gets it from the next prompt on";
    switch_them(
        &mut halter,
        from_the_next,
        "Explorers are on in this session from",
    );

    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}
