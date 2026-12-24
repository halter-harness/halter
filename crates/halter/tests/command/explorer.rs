//! Where the policy file's `[explore]` table gives a session the tool that asks explorers.

use serde_json::{Value, json};

use crate::mcp_servers::{offered, results};
use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, output};
use crate::screen::{Last, OnTerminal, wait_for_the_prompts_end};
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
