//! Which sessions may run a failed command again outside the sandbox, and what the user is told of it.

use std::fs;

use serde_json::json;

use crate::mcp_servers::offered;
use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, output};

const TOLD: &str = "a command that failed in the sandbox can run again outside it";

#[test]
fn a_session_resumed_in_bypass_can_run_a_failed_command_again_outside() {
    let write = json!({"command": "echo made > ~/note"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "date"})),
        tool_call("call_2", "shell", &write),
        tool_call("call_3", "run_outside", &write),
        text("Done."),
    ]);
    // A home folder in memory has another one in its place in the sandbox, where every write works.
    let scratch = Scratch::on_disk(&server.base_url);
    let note = scratch.path().join("home/note");
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    fs::write(policy, "[rules]\nask = [[\"date\"]]\n").unwrap();

    let waits = output(scratch.run("Deploy it.", &["--sandbox", "os", "--mode", "ask"]));
    let resumed = output(scratch.resume(&["--mode", "bypass"]));

    let said = |run: &std::process::Output| String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(!said(&waits).contains(TOLD), "{}", said(&waits));
    assert_eq!(resumed.status.code(), Some(0), "{}", said(&resumed));
    assert!(said(&resumed).contains(TOLD), "{}", said(&resumed));
    let requests = server.requests();
    let outside = [0, 1].map(|request| offered(&requests[request].body).contains(&"run_outside"));
    assert_eq!(outside, [false, true]);
    assert_eq!(fs::read_to_string(&note).unwrap(), "made\n");
}

#[test]
fn a_session_begun_in_bypass_has_the_tool_unless_the_project_is_read_only_or_no_sandbox_is_on() {
    for (flags, has_it) in [
        (&["--sandbox", "os"][..], true),
        (&["--sandbox", "os", "--read-only"], false),
        (&["--sandbox", "outside"], false),
    ] {
        let server = ModelServer::start(vec![text("Done.")]);
        let scratch = Scratch::new(&server.base_url);
        let flags = [flags, &["--mode", "bypass"]].concat();
        let run = output(scratch.run("Deploy it.", &flags));
        assert_eq!(run.status.code(), Some(0), "{run:?}");
        let tools = server.requests();
        let is_offered = offered(&tools[0].body).contains(&"run_outside");
        assert_eq!(is_offered, has_it, "{flags:?}");
        let said = String::from_utf8_lossy(&run.stderr);
        assert_eq!(said.contains(TOLD), has_it, "{said}");
    }
}
