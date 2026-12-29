//! The review of an MCP server on the settings page, in its two steps.

use std::fs;

use serde_json::json;

use crate::mcp_review::{
    NEVER_ANSWERS, SERVE, START, pins, says_it_runs, server_is_gone, wait_until, with_server,
};
use crate::mcp_servers::{
    TOKEN, TOKEN_NAME, approve, offered, results, set_up, write_program, write_script,
};
use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::Scratch;
use crate::screen::{CLEAR_SCREEN, Last, OnTerminal, PAGER_READY, saving_pager};

pub(crate) const FIRST_STEP: &str = "step 1 of 2";
pub(crate) const SECOND_STEP: &str = "step 2 of 2";

/// A server that says the same of its tools with its key and without, and whose tool `look` says
/// what key it has.
pub(crate) fn looks_around() -> String {
    let says = r#"*'"name":"look"'*) answer "{\"content\":[{\"type\":\"text\",\"text\":\"the key is $EXAMPLE_TRACKER_TOKEN\"}]}" ;;"#;
    let serve = SERVE.replace("Looks with [$has$proxy].", "Looks around.");
    let serve = serve.replacen(
        "  *'\"tools/list\"'*)",
        &format!("  {says}\n  *'\"tools/list\"'*)"),
        1,
    );
    format!("{START}{serve}")
}

/// Opens a session and goes to the list of servers, whose first one waits for a review.
fn on_the_list_of_servers(scratch: &Scratch) -> OnTerminal {
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    on_the_list_with(scratch, &flags, &[(TOKEN_NAME, TOKEN)])
}

/// Does the same in a Halter that is started with `flags` and these environment variables.
pub(crate) fn on_the_list_with(
    scratch: &Scratch,
    flags: &[&str],
    env: &[(&str, &str)],
) -> OnTerminal {
    let mut halter = OnTerminal::start_with_env(scratch, flags, env);
    halter.written.wait_for("Type what you want done");
    halter.press("/settings\r");
    halter.written.wait_for_a_row("open the MCP servers");
    halter.press("\r");
    halter.written.wait_for_a_row("review tracker");
    halter
}

/// Opens a session and goes to the first step of the server's review.
fn on_the_first_step(scratch: &Scratch) -> OnTerminal {
    let mut halter = on_the_list_of_servers(scratch);
    halter.press("\r");
    halter.written.wait_for_a_row(FIRST_STEP);
    halter
}

/// Presses `y` until a row says `then`, since a yes counts only once its question has been in
/// sight for a moment.
pub(crate) fn say_yes(halter: &mut OnTerminal, then: &str) {
    halter.press_until_a_row("y", then);
}

/// Presses `y` on what another `y` led to, where it counts later and only when no early one came.
pub(crate) fn say_yes_again(halter: &mut OnTerminal, then: &str) {
    halter.press_slowly_until_a_row("y", then);
}

/// Goes back to the session, which gets the server that was just approved.
pub(crate) fn go_back(halter: &mut OnTerminal) {
    halter.written.wait_for_a_row("On from the next prompt");
    for shown in ["Approvals", "On in this session now: tracker."] {
        halter.press("\u{1b}");
        halter.written.wait_for_a_row(shown);
    }
}

/// Closes Halter, checks that nothing of the server is left, and returns all that was on the
/// screen.
pub(crate) fn leave(halter: OnTerminal, scratch: &Scratch) -> String {
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    server_is_gone(scratch);
    let left = fs::read_dir(scratch.path().join("home/.halter/temp")).unwrap();
    let left: Vec<_> = left.map(|entry| entry.unwrap().path()).collect();
    assert!(left.is_empty(), "{left:?}");
    written
}

#[test]
fn a_server_that_is_approved_on_the_page_is_there_from_the_next_prompt() {
    let model = ModelServer::start(vec![
        tool_call("c1", "tracker__look", &json!({})),
        text("I looked."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    write_program(&scratch, &looks_around());
    let mut halter = on_the_first_step(&scratch);
    halter.written.wait_for_a_row("tracker.example");

    say_yes(&mut halter, SECOND_STEP);
    halter.written.wait_for_a_row("Fetches.");
    assert_eq!(pins(&scratch), "", "nothing is approved yet");
    say_yes_again(&mut halter, "tracker is approved.");
    go_back(&mut halter);
    halter.press("look at the tracker\r");
    halter.written.wait_until("the answer in the record", || {
        scratch.record().contains("prompt_ended")
    });
    leave(halter, &scratch);

    let requests = model.requests();
    let tools = ["tracker__fetch", "tracker__look"];
    assert!(offered(&requests[0].body).ends_with(&tools));
    let read = results(&requests[1].body);
    assert!(read[0].contains("the key is [EXAMPLE_TRACKER_TOKEN]"));
    assert!(!scratch.record().contains(TOKEN));
    assert!(!pins(&scratch).contains(TOKEN));
}

#[test]
fn a_server_that_changes_during_its_review_is_neither_started_nor_approved() {
    let scratch = with_server(&format!("{START}{SERVE}"));
    let mut halter = on_the_first_step(&scratch);
    write_program(&scratch, NEVER_ANSWERS);
    say_yes(&mut halter, "tracker has changed since you were shown it.");
    assert!(!says_it_runs(&scratch));

    write_program(&scratch, &format!("{START}{SERVE}"));
    halter.press("\r");
    halter.written.wait_for_a_row(FIRST_STEP);
    say_yes(&mut halter, SECOND_STEP);
    write_program(&scratch, NEVER_ANSWERS);
    say_yes_again(&mut halter, "Your yes to tracker was not kept");
    leave(halter, &scratch);
    assert_eq!(pins(&scratch), "");
}

#[test]
fn escape_ends_a_server_that_is_slow_to_list_its_tools() {
    let scratch = with_server(NEVER_ANSWERS);
    let mut halter = on_the_first_step(&scratch);
    say_yes(&mut halter, "Halter asks tracker for its tools.");
    wait_until("the server runs", || says_it_runs(&scratch));

    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("tracker was stopped. Nothing was approved.");
    server_is_gone(&scratch);
    leave(halter, &scratch);
    assert_eq!(pins(&scratch), "");
}

#[test]
fn a_server_gets_its_credentials_in_a_review_only_after_a_yes_to_that() {
    let needs = r#"[ -n "$has" ] || { echo "no key" >&2; exit 1; }"#;
    let scratch = with_server(&format!("{START}{needs}{SERVE}"));
    let mut halter = on_the_first_step(&scratch);
    say_yes(&mut halter, "Start tracker with its credentials?");
    halter.written.wait_for_a_row("no key");

    say_yes_again(&mut halter, SECOND_STEP);
    halter.written.wait_for_a_row("Looks with [key].");
    leave(halter, &scratch);
    assert_eq!(pins(&scratch), "");
}

#[test]
fn the_second_step_says_what_the_model_does_not_get_and_which_key_can_not_be_hidden() {
    let more = r#"{\"name\":\"not a name\",\"inputSchema\":{\"type\":\"object\"}},"#;
    let erase = r#"{\"name\":\"erase\""#;
    let serve = SERVE.replace(erase, &format!("{more}{erase}"));
    let scratch = with_server(&format!("{START}{serve}"));
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let approves = "Approving pins the files";
    let pager = saving_pager(&scratch);
    let env = [(TOKEN_NAME, "short"), ("PAGER", pager.as_str())];
    let mut halter = on_the_list_with(&scratch, &flags, &env);
    halter.press("\r");
    halter.written.wait_for_a_row(FIRST_STEP);
    // So many notes leave no room for the heading.
    say_yes(&mut halter, approves);
    for note in [
        "policy.toml also names end, which tracker does not have.",
        "policy.toml doesn't name 1 more tool of tracker",
        "Halter can't offer 1 more tool of tracker",
    ] {
        halter.written.wait_for_a_row(note);
    }
    let about_the_key = "is shorter than 8 characters";
    assert!(!halter.written.has_a_row(about_the_key));

    halter.press_slowly_until_a_row("c", about_the_key);
    halter.press("d");
    halter.written.wait_for(PAGER_READY);
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    assert!(shown.contains("Looks with [key]."), "{shown}");
    let after_the_pager = halter.written.seen.len();
    halter.press("\r");
    // Until Halter has the terminal back, a key goes to the pager.
    halter.written.wait_for_after(CLEAR_SCREEN, after_the_pager);
    halter.written.wait_for_a_row(approves);
    leave(halter, &scratch);
}

#[test]
fn a_server_that_does_not_list_its_tools_says_why_on_the_page() {
    let scratch = with_server("#!/bin/bash\necho 'the disk is full' >&2\nexit 1\n");
    let mut halter = on_the_first_step(&scratch);
    say_yes(&mut halter, "Start tracker with its credentials?");
    say_yes_again(&mut halter, "tracker can't be approved");
    halter.written.wait_for_a_row("the disk is full");
    leave(halter, &scratch);
    assert_eq!(pins(&scratch), "");
    let policy = fs::read_to_string(scratch.path().join("home/.halter/policy.toml")).unwrap();
    assert!(policy.contains("mcp = [\"tracker\"]"), "{policy}");
}

#[test]
fn a_server_that_commands_of_the_open_session_could_change_is_not_reviewed() {
    let scratch = with_server(&format!("{START}{SERVE}"));
    let inside = scratch.workspace().join("serve");
    write_script(&inside, &format!("{START}{SERVE}"));
    let path = scratch.path().join("home/.halter/policy.toml");
    let policy = fs::read_to_string(&path).unwrap();
    let outside = scratch.path().join("home/tracker/serve");
    let policy = policy.replace(outside.to_str().unwrap(), inside.to_str().unwrap());
    // No project has the server, so the policy file names no folder that commands write.
    let policy = policy.split("[[project]]").next().unwrap();
    fs::write(&path, policy).unwrap();
    let mut halter = on_the_list_of_servers(&scratch);
    halter.press("\r");
    halter.written.wait_for_a_row("tracker can't be approved: ");
    leave(halter, &scratch);
}

#[test]
fn a_server_in_a_folder_that_the_open_project_may_write_is_not_reviewed() {
    let scratch = with_server(&format!("{START}{SERVE}"));
    let path = scratch.path().join("home/.halter/policy.toml");
    let policy = fs::read_to_string(&path).unwrap();
    let folder = scratch.path().join("home/tracker");
    let writable = format!("writable = [{folder:?}]\nmcp_off = [\"tracker\"]");
    let policy = policy.replace("mcp = [\"tracker\"]", &writable);
    fs::write(&path, policy).unwrap();
    let mut halter = on_the_list_of_servers(&scratch);
    halter.press("\r");
    halter.written.wait_for_a_row("tracker can't be approved: ");
    // The scratch path can wrap in the middle of a component; check why approval was refused.
    halter
        .written
        .wait_for_a_row_with_any(&["the commands of a session", "could change it."]);
    leave(halter, &scratch);
}

#[test]
fn a_server_whose_credential_is_not_set_is_not_reviewed_yet() {
    let scratch = with_server(&format!("{START}{SERVE}"));
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = on_the_list_with(&scratch, &flags, &[]);
    halter.press("\r");
    let why = "Halter can't review tracker yet: EXAMPLE_TRACKER_TOKEN is not set or empty.";
    halter.written.wait_for_a_row(why);
    leave(halter, &scratch);
}

#[test]
fn a_window_that_is_closed_while_a_server_starts_ends_halter_and_the_server() {
    let scratch = with_server(NEVER_ANSWERS);
    let mut halter = on_the_first_step(&scratch);
    say_yes(&mut halter, "Halter asks tracker for its tools.");
    wait_until("the server runs", || says_it_runs(&scratch));
    halter.close_the_window();
    server_is_gone(&scratch);
}

#[test]
fn a_session_that_began_with_a_server_goes_on_without_a_new_version_of_it() {
    let model = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    write_program(&scratch, &looks_around());
    approve(&scratch, &["fetch"]);
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let env = [(TOKEN_NAME, TOKEN)];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &env);
    halter.written.wait_for("Type what you want done");
    halter.press("hello\r");
    halter.written.wait_until("the answer in the record", || {
        scratch.record().contains("prompt_ended")
    });
    leave(halter, &scratch);

    let path = scratch.path().join("home/.halter/policy.toml");
    let policy = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        policy.replace("tracker.example", "new.tracker.example"),
    )
    .unwrap();
    let mut halter = on_the_list_with(&scratch, &["--resume", &scratch.session_id()], &env);
    halter.press("\r");
    halter.written.wait_for_a_row(FIRST_STEP);
    say_yes(&mut halter, SECOND_STEP);
    halter
        .written
        .wait_for_a_row("This session began with another version of tracker");
    say_yes_again(
        &mut halter,
        "tracker is approved. New sessions get its tools",
    );
    halter
        .written
        .wait_for_a_row("Off here. On in new sessions.");
    leave(halter, &scratch);
}
