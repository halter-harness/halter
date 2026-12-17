//! The `--when-asked` flag: who answers when the gate stops a command, as line 0 records it and
//! as a headless run answers.

use halter_core::approval::DecidedBy;
use halter_core::event::{Entry, ToolStatus};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output, statuses};

const TASK: &str = "Tear the test stack down.";

fn when_asked_in_line_0(scratch: &Scratch) -> Option<WhenAsked> {
    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is not the manifest: {:?}", lines[0].entry);
    };
    manifest.boundary.as_ref()?.when_asked
}

fn deciders(scratch: &Scratch) -> Vec<DecidedBy> {
    scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::ApprovalDecided { decided_by, .. } => Some(decided_by),
            _ => None,
        })
        .collect()
}

#[test]
fn a_run_with_the_refuse_setting_refuses_a_listed_command_and_goes_on() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "terraform destroy"})),
        text("Done."),
    ]);
    let scratch = Scratch::new(&server.base_url);

    let run = output(scratch.run(TASK, &["--when-asked", "refuse"]));

    assert_eq!(run.status.code(), Some(0), "{run:?}");
    assert_eq!(when_asked_in_line_0(&scratch), Some(WhenAsked::Refuse));
    assert_eq!(deciders(&scratch), [DecidedBy::RefuseSetting]);
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::RefusedByBoundary]);
}

#[test]
fn a_run_with_the_allow_setting_warns_and_answers_yes() {
    let server = ModelServer::start(vec![
        tool_call(
            "call_1",
            "shell",
            &json!({"command": "eval \"echo $HOME\""}),
        ),
        text("Done."),
    ]);
    let scratch = Scratch::new(&server.base_url);

    let run = output(scratch.run(TASK, &["--when-asked", "allow"]));

    assert_eq!(run.status.code(), Some(0), "{run:?}");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("--when-asked allow: no command the gate stops will ask first, and the sandbox is outside, so only the refuse rules are left"),
        "{stderr}"
    );
    assert_eq!(deciders(&scratch), [DecidedBy::AllowSetting]);
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::Completed]);
}

#[test]
fn a_run_cannot_ask_at_a_terminal_it_does_not_have() {
    let scratch = Scratch::new("http://127.0.0.1:9");

    let run = output(scratch.run(TASK, &["--when-asked", "ask"]));

    assert_eq!(run.status.code(), Some(2), "{run:?}");
    assert_eq!(
        last_error_line(&run),
        "halter: --when-asked ask needs the terminal UI; a run with nobody at the terminal waits with --when-asked wait"
    );
}

#[test]
fn a_run_with_no_flag_waits_for_the_person() {
    let server = ModelServer::start(vec![text("Nothing to do.")]);
    let scratch = Scratch::new(&server.base_url);

    let run = output(scratch.run(TASK, &[]));

    assert_eq!(run.status.code(), Some(0), "{run:?}");
    assert_eq!(when_asked_in_line_0(&scratch), Some(WhenAsked::Wait));
}

#[test]
fn the_gate_reads_a_database_host_from_halters_environment() {
    let server = ModelServer::start(vec![
        tool_call(
            "call_1",
            "shell",
            &json!({"command": "psql -c 'DROP TABLE orders'"}),
        ),
        text("Done."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let mut command = scratch.run(TASK, &["--when-asked", "refuse"]);
    command.env("PGHOST", "db.example.com");

    let run = output(command);

    assert_eq!(run.status.code(), Some(0), "{run:?}");
    assert_eq!(deciders(&scratch), [DecidedBy::RefuseSetting]);
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::RefusedByBoundary]);
}
