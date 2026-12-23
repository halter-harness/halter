//! Reviews on the settings page, where a yes covers what the pager has just shown.

use std::fs;

use halter_core::event::ToolStatus;

use crate::hooks::{calls_shell, run, script, table, with_guard, write_policy};
use crate::mcp_servers::write_script;
use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, statuses};
use crate::screen::{Last, OnTerminal, PAGER_READY, open_the_hooks_at, start_with_saving_pager};

/// Presses return on `name` in its list and reads on in the pager, which asks whether the user
/// approves what it showed. What it does `meanwhile` comes while the pager is open.
fn review_on_the_page(halter: &mut OnTerminal, name: &str, meanwhile: impl FnOnce()) {
    halter.written.wait_for_a_row(&format!("review {name}"));
    let before = halter.written.seen.len();
    halter.press("\r");
    halter.written.wait_for_after(PAGER_READY, before);
    meanwhile();
    halter.press("\r");
    halter.written.wait_for_a_row(&format!("Approve {name}?"));
}

/// Reviews `name` and says yes to it.
pub(crate) fn approve_on_the_page(
    halter: &mut OnTerminal,
    scratch: &Scratch,
    name: &str,
    meanwhile: impl FnOnce(),
) {
    review_on_the_page(halter, name, meanwhile);
    let before = pins(scratch);
    // A yes counts only once the question has been in sight for a moment.
    halter.press_until_a_row("y", &format!("{name} is approved."));
    assert_ne!(pins(scratch), before);
}

/// The file with what the user approved, if there is one.
fn pins(scratch: &Scratch) -> Option<Vec<u8>> {
    fs::read(scratch.path().join("home/.halter/pins.json")).ok()
}

fn policy(scratch: &Scratch) -> String {
    fs::read_to_string(scratch.path().join("home/.halter/policy.toml")).unwrap()
}

/// The folder of a policy that has the guard off, which nobody has approved yet, with a session
/// open on its list of hooks.
fn on_the_list_of_hooks(server: &ModelServer) -> (Scratch, OnTerminal) {
    let scratch = with_guard(&server.base_url);
    let guard = table(&script(&scratch), &["shell"]);
    write_policy(&scratch, &format!("{guard}enabled = false\n"));
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_hooks_at(&mut halter, "review guard.sh");
    (scratch, halter)
}

#[test]
fn a_hook_that_is_approved_on_the_page_guards_new_sessions() {
    let server = ModelServer::start(vec![calls_shell("c1", "echo deploy"), text("Refused.")]);
    let (scratch, mut halter) = on_the_list_of_hooks(&server);

    approve_on_the_page(&mut halter, &scratch, "guard.sh", || ());
    halter
        .written
        .wait_for_a_row("guard.sh is on. This session started without");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    for wanted in [
        "Tools         shell",
        "  read -r call",
        "Network       none",
    ] {
        assert!(shown.contains(wanted), "{shown}");
    }
    let policy = policy(&scratch);
    assert!(policy.ends_with("enabled = true\n"), "{policy}");
    fs::remove_dir_all(scratch.sessions()).unwrap();
    let ended = run(&scratch);
    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::RefusedByBoundary]);
}

#[test]
fn a_yes_to_a_hook_does_not_count_once_its_script_was_changed() {
    let server = ModelServer::start(Vec::new());
    let (scratch, mut halter) = on_the_list_of_hooks(&server);
    let policy = policy(&scratch);

    review_on_the_page(&mut halter, "guard.sh", || {
        write_script(&script(&scratch), "#!/bin/bash\nexit 0\n");
    });
    halter.press_until_a_row("y", "it has changed since you were shown it.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(pins(&scratch), None);
    assert_eq!(self::policy(&scratch), policy);
}

#[test]
fn a_yes_turns_a_hook_on_in_this_project_where_only_another_one_has_it_on() {
    let server = ModelServer::start(Vec::new());
    let scratch = with_guard(&server.base_url);
    let guard = table(&script(&scratch), &["shell"]).replace("[[hooks]]", "[[project.hooks]]");
    let shop = scratch.path().join("home/shop");
    fs::create_dir_all(&shop).unwrap();
    let [elsewhere, here] =
        [&shop, &scratch.workspace()].map(|path| format!("[[project]]\npath = {path:?}\n"));
    let tables = format!("{elsewhere}{guard}{here}{guard}enabled = false\n");
    write_policy(&scratch, &tables);
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_hooks_at(&mut halter, "review guard.sh");

    review_on_the_page(&mut halter, "guard.sh", || ());
    halter.written.wait_for_a_row("approve it and turn it on");
    halter.press_until_a_row("y", "guard.sh is approved.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let policy = policy(&scratch);
    assert!(policy.ends_with("enabled = true\n"), "{policy}");
}

#[test]
fn a_hook_that_commands_of_the_open_session_could_change_is_not_approved() {
    let server = ModelServer::start(Vec::new());
    let scratch = with_guard(&server.base_url);
    let inside = scratch.workspace().join("guard.sh");
    write_script(&inside, "#!/bin/bash\nexit 0\n");
    let guard = table(&inside, &["shell"]);
    write_policy(&scratch, &format!("{guard}enabled = false\n"));
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    open_the_hooks_at(&mut halter, "review guard.sh");

    halter.press("\r");
    halter.written.wait_for_a_row("guard.sh can't be shown: ");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(pins(&scratch), None);
}

#[test]
fn a_yes_while_the_policy_file_is_broken_says_that_the_hook_is_not_on() {
    let server = ModelServer::start(Vec::new());
    let (scratch, mut halter) = on_the_list_of_hooks(&server);
    review_on_the_page(&mut halter, "guard.sh", || ());

    let good = policy(&scratch);
    let path = scratch.path().join("home/.halter/policy.toml");
    fs::write(path, format!("{good}enabled = maybe\n")).unwrap();
    halter.press_until_a_row("y", "policy.toml");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!written.contains("New sessions run it"), "{written:?}");
}

#[test]
fn a_review_that_the_pager_failed_to_show_asks_for_no_yes() {
    let server = ModelServer::start(Vec::new());
    let scratch = with_guard(&server.base_url);
    let guard = table(&script(&scratch), &["shell"]);
    write_policy(&scratch, &format!("{guard}enabled = false\n"));
    let profile = scratch.path().join("profile.toml");
    let mut halter = OnTerminal::start_with_env(
        &scratch,
        &["--profile", profile.to_str().unwrap()],
        &[("PAGER", "sh -c 'exit 2'")],
    );
    halter.written.wait_for("Type what you want done");
    open_the_hooks_at(&mut halter, "review guard.sh");

    halter.press("\r");
    halter
        .written
        .wait_for_a_row("Your pager ended with an error");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!written.contains("Approve guard.sh?"), "{written:?}");
    assert_eq!(pins(&scratch), None);
}
