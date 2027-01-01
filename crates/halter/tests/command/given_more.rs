//! What a session on the screen is given on the settings page though it started without it.

use std::fs::{self, File};
use std::thread;

use halter_core::event::{Entry, Line};
use serde_json::json;

use crate::mcp_servers::{ALL_TOOLS, TOKEN, TOKEN_NAME, approve, offered, results, set_up};
use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::Scratch;
use crate::screen::{Last, OnTerminal, wait_for_the_prompts_end};
use crate::web_search::set_policy;

const DOWN: &str = "\u{1b}[B";

/// What the terminal gets when Halter gives it back.
const LEFT_THE_SCREEN: &str = "\u{1b}[?1049l";

/// Opens the settings page and goes `rows` down in it, to the row that says `about`.
fn open_the_settings(halter: &mut OnTerminal, rows: usize, about: &str) {
    halter.press("/settings\r");
    halter.written.wait_for_a_row("Approvals");
    halter.press(&DOWN.repeat(rows));
    halter.written.wait_for_a_row(about);
}

/// Turns proposed notes on, where the open session gets them with its next prompt, and closes the
/// page.
fn turn_the_notes_on(halter: &mut OnTerminal) {
    open_the_settings(halter, 5, "gets it from the next prompt on");
    halter.press("\r");
    halter.written.wait_for_a_row("On from the next prompt");
    halter.press("\u{1b}");
}

fn lines_that(lines: &[Line], is_it: impl Fn(&Entry) -> bool) -> usize {
    lines.iter().filter(|line| is_it(&line.entry)).count()
}

#[test]
fn what_is_turned_on_in_an_open_session_is_there_from_its_next_prompt() {
    let server = ModelServer::start(vec![
        text("The dates are fixed."),
        tool_call("c1", "tracker__look", &json!({})),
        text("I looked."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);
    let policy = scratch.path().join("home/.halter/policy.toml");
    let on = fs::read_to_string(&policy).unwrap();
    let off = "mcp_off = [\"tracker\"]\n[search]\nenabled = false\n[notes]\npropose = false\n";
    fs::write(&policy, format!("{on}{off}")).unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[(TOKEN_NAME, TOKEN)]);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    open_the_settings(&mut halter, 4, "Gives the model web_search");
    halter.press("\r");
    halter.written.wait_for_a_row("Turn the web search on?");
    // A yes counts only once the question has been in sight for a moment.
    halter.press_until("y", || {
        !fs::read_to_string(&policy)
            .unwrap()
            .contains("[search]\nenabled = false")
    });
    halter.written.wait_for_a_row("On from the next prompt");
    halter.press(DOWN);
    halter
        .written
        .wait_for_a_row("reads the whole conversation without the cache");
    halter.press(&format!("\r{}", "\u{1b}[A".repeat(5)));
    halter.written.wait_for_a_row("open the MCP servers");
    halter.press("\r");
    halter.written.wait_for_a_row("Tool definitions");
    halter.press("\r");
    halter.written.wait_for_a_row("turn tracker on");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("tracker is on in new sessions");
    for shown in ["Tool definitions", "Approvals", "On in this session now:"] {
        halter.press("\u{1b}");
        halter.written.wait_for_a_row(shown);
    }
    halter.written.wait_for_a_row("fix the dates");
    halter.press("look at the tracker\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = server.requests();
    assert_eq!(
        offered(&requests[0].body),
        ["shell", "edit", "job", "view", "show", "copy_out"]
    );
    let now = [
        "shell",
        "edit",
        "job",
        "view",
        "show",
        "copy_out",
        "web_search",
        "web_fetch",
        "propose_note",
        "tracker__end",
        "tracker__fetch",
        "tracker__look",
    ];
    assert_eq!(offered(&requests[1].body), now);
    assert_eq!(offered(&requests[2].body), now);
    let [before, after] = [0, 1].map(|request| &requests[request].body["messages"]);
    assert_eq!(after[1], before[1], "the conversation goes on");
    let read = results(&requests[2].body);
    assert!(
        read[0].contains("the key is [EXAMPLE_TRACKER_TOKEN]"),
        "{}",
        read[0]
    );
    let lines = scratch.lines();
    let opened_again = lines_that(&lines, |entry| {
        matches!(entry, Entry::SessionResumed { .. })
    });
    assert_eq!(opened_again, 1);
    assert!(!scratch.record().contains(TOKEN));
}

#[test]
fn what_was_switched_off_in_the_session_alone_stays_off_when_it_is_given_more() {
    let server = ModelServer::start(vec![
        tool_call(
            "c1",
            "propose_note",
            &json!({ "text": "Dates are in UTC." }),
        ),
        text("It is off."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "[search]\nenabled = false");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_settings(&mut halter, 5, "Lets the model propose notes");
    halter.press("\r");
    halter.written.wait_for_a_row("can't propose notes in this");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    // Another Halter turns them on again in the file, which changes nothing here.
    set_policy(&scratch, "[search]\nenabled = false");
    let policy = scratch.path().join("home/.halter/policy.toml");

    open_the_settings(&mut halter, 4, "gets it from the next prompt on");
    halter.press("\r");
    halter.written.wait_for_a_row("Turn the web search on?");
    halter.press_until("y", || {
        !fs::read_to_string(&policy)
            .unwrap()
            .contains("[search]\nenabled = false")
    });
    halter.written.wait_for_a_row("On from the next prompt");
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("On in this session now: the web search.");
    halter.press("note the time zone\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = server.requests();
    let with_the_search = [
        "shell",
        "edit",
        "job",
        "view",
        "show",
        "copy_out",
        "propose_note",
        "web_search",
        "web_fetch",
    ];
    assert_eq!(offered(&requests[0].body), with_the_search);
    let read = results(&requests[1].body);
    let refused = "the user switched the tool propose_note off";
    assert!(read[0].contains(refused), "{}", read[0]);
}

#[test]
fn a_session_that_cannot_be_given_more_says_why_and_goes_on_as_it_was() {
    // Commands that can write Halter's own folder get no sandbox.
    for policy in ["sandbox = \"none\"\n", "writable = [\"~/.halter\"]\n"] {
        goes_on_without_more_under(policy);
    }
}

/// Turns proposed notes on, and has another Halter write `now` to the policy file before the
/// session gets them.
fn goes_on_without_more_under(now: &str) {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(
        &scratch,
        "[search]\nenabled = false\n[notes]\npropose = false",
    );
    let policy = scratch.path().join("home/.halter/policy.toml");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_settings(&mut halter, 5, "gets it from the next prompt on");
    halter.press("\r");
    halter.written.wait_for_a_row("On from the next prompt");
    fs::write(&policy, now).unwrap();
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("This session goes on without what you turned on");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(
        offered(&server.requests()[0].body),
        ["shell", "edit", "job", "view", "show", "copy_out"]
    );
    let changed = |entry: &Entry| {
        matches!(
            entry,
            Entry::SessionResumed { .. } | Entry::SessionChanged(_)
        )
    };
    assert_eq!(lines_that(&scratch.lines(), changed), 0);
}

#[test]
fn what_was_off_when_the_session_was_given_more_can_be_given_to_it_later() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "[search]\nenabled = false");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_settings(&mut halter, 5, "Lets the model propose notes");
    halter.press("\r");
    halter.written.wait_for_a_row("can't propose notes in this");
    halter.press("\u{1b}[A");
    halter.written.wait_for_a_row("Gives the model web_search");
    halter.press("\r");
    halter.written.wait_for_a_row("Turn the web search on?");
    let policy = scratch.path().join("home/.halter/policy.toml");
    halter.press_until("y", || {
        !fs::read_to_string(&policy)
            .unwrap()
            .contains("[search]\nenabled = false")
    });
    halter.written.wait_for_a_row("On from the next prompt");
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("On in this session now: the web search.");

    open_the_settings(&mut halter, 5, "its tools are still in the prompt");
    halter.press("\r");
    halter.written.wait_for_a_row("On from the next prompt");
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("On in this session now: proposed notes.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_session_that_another_halter_takes_as_it_is_given_more_ends_with_its_conversation_printed() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(
        &scratch,
        "[search]\nenabled = false\n[notes]\npropose = false",
    );
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let lock = File::open(scratch.sessions().join(scratch.session_id()).join("lock")).unwrap();
    // It waits for the lock, so it has it the moment that the session closes to be opened again.
    let taken = thread::spawn(move || lock.lock().map(|()| lock));
    turn_the_notes_on(&mut halter);
    halter.written.wait_for(LEFT_THE_SCREEN);
    let lock = taken.join().unwrap().unwrap();
    let (ended, written) = halter.end_with(Last::Keys(""));
    drop(lock);

    assert_ne!(ended.status.code(), Some(0), "{written:?}");
    let printed = String::from_utf8_lossy(&ended.stderr).into_owned() + &written;
    assert!(printed.contains("The dates are fixed."), "{printed}");
    assert!(printed.contains("in use"), "{printed}");
}

#[test]
fn a_quit_while_a_session_is_given_more_leaves_no_folder_behind() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    set_policy(&scratch, "[notes]\npropose = false\n");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    turn_the_notes_on(&mut halter);

    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(scratch.temporary_folders(), Vec::<String>::new());
}
