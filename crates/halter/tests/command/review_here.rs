//! Reviews on the settings page, where a yes covers what the pager has just shown.

use std::fs;

use halter_core::event::ToolStatus;

use crate::hooks::{
    calls_shell, run, script, table, why_no_session_starts, with_guard, write_policy,
};
use crate::mcp_servers::write_script;
use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, statuses};
use crate::screen::{Last, OnTerminal, PAGER_READY, open_the_hooks_at, start_with_saving_pager};

/// Presses return on the skill `name`, reads on in the pager, and says yes to what it showed.
/// What it does `meanwhile` comes while the pager is open.
pub(crate) fn approve_on_the_page(
    halter: &mut OnTerminal,
    scratch: &Scratch,
    name: &str,
    meanwhile: impl FnOnce(),
) {
    halter.written.wait_for_a_row(&format!("review {name}"));
    let before = halter.written.seen.len();
    halter.press("\r");
    halter.written.wait_for_after(PAGER_READY, before);
    meanwhile();
    halter.press("\r");
    halter.written.wait_for_a_row(&format!("Approve {name}?"));
    let approved = || fs::read(scratch.path().join("home/.halter/pins.json")).ok();
    let before = approved();
    // A yes counts only once the question has been in sight for a moment.
    halter.press_until("y", || approved() != before);
    halter
        .written
        .wait_for_a_row(&format!("{name} is approved."));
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
        "you have not approved",
        "  read -r call",
        "Network       none",
    ] {
        assert!(shown.contains(wanted), "{shown}");
    }
    let policy = fs::read_to_string(scratch.path().join("home/.halter/policy.toml")).unwrap();
    assert!(policy.ends_with("enabled = true\n"), "{policy}");
    fs::remove_dir_all(scratch.sessions()).unwrap();
    let ended = run(&scratch);
    assert_eq!(ended.status.code(), Some(0), "{ended:?}");
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::RefusedByBoundary]);
}

#[test]
fn a_yes_to_a_hook_does_not_cover_a_script_that_was_changed_meanwhile() {
    let server = ModelServer::start(Vec::new());
    let (scratch, mut halter) = on_the_list_of_hooks(&server);
    let guard = table(&script(&scratch), &["shell"]);
    write_policy(&scratch, &guard);

    approve_on_the_page(&mut halter, &scratch, "guard.sh", || {
        write_script(&script(&scratch), "#!/bin/bash\nexit 0\n");
    });
    halter.written.wait_for_a_row("New sessions run it");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    fs::remove_dir_all(scratch.sessions()).unwrap();
    let why = why_no_session_starts(&scratch);
    assert!(
        why.contains("guard.sh has changed since you approved it"),
        "{why}"
    );
}
