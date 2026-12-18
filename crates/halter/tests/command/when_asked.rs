//! The `--when-asked` flag: who answers when the gate stops a command, as line 0 records it and
//! as a headless run answers.

use std::fs;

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

    let run = output(scratch.run(TASK, &["--sandbox", "outside", "--when-asked", "allow"]));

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
    let mut command = scratch.run(TASK, &["--sandbox", "outside", "--when-asked", "refuse"]);
    command.env("PGHOST", "db.example.com");

    let run = output(command);

    assert_eq!(run.status.code(), Some(0), "{run:?}");
    assert_eq!(deciders(&scratch), [DecidedBy::RefuseSetting]);
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::RefusedByBoundary]);
}

/// A run with no flag, under a policy that asks before `echo deploy`, that stops on the
/// question about it.
fn waiting_run(server: &ModelServer) -> Scratch {
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    fs::write(&policy, "[rules]\nask = [[\"echo\", \"deploy\"]]\n").unwrap();
    let run = output(scratch.run(TASK, &[]));
    assert_eq!(run.status.code(), Some(5), "{run:?}");
    assert_eq!(
        last_error_line(&run),
        "halter: call call_1 waits for a decision: it matches the user's rule to ask first \
         (`echo deploy`); resume the session with --allow call_1 or --refuse call_1"
    );
    scratch
}

fn deploy_then_done() -> ModelServer {
    ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "echo deploy"})),
        text("Done."),
    ])
}

#[test]
fn a_waiting_run_exits_5_with_the_question_as_its_last_line() {
    let server = deploy_then_done();
    let scratch = waiting_run(&server);
    let lines = scratch.lines();
    assert!(
        matches!(&lines.last().unwrap().entry, Entry::ApprovalRequested { call_id, .. } if call_id == "call_1"),
        "{:?}",
        lines.last()
    );
    assert_eq!(statuses(&lines), []);
}

#[test]
fn a_resume_with_allow_runs_the_waiting_call_once() {
    let server = deploy_then_done();
    let scratch = waiting_run(&server);

    let resumed = output(scratch.resume(&["--allow", "call_1"]));

    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    assert_eq!(deciders(&scratch), [DecidedBy::ResumeFlag]);
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::Completed]);
}

#[test]
fn a_resume_with_refuse_refuses_the_waiting_call() {
    let server = deploy_then_done();
    let scratch = waiting_run(&server);

    let resumed = output(scratch.resume(&["--refuse", "call_1"]));

    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    assert_eq!(deciders(&scratch), [DecidedBy::ResumeFlag]);
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::RefusedByBoundary]);
}

#[test]
fn a_resume_that_names_another_call_or_none_changes_nothing() {
    let server = deploy_then_done();
    let scratch = waiting_run(&server);
    let before = scratch.record();

    let wrong = output(scratch.resume(&["--allow", "call_2"]));
    assert_eq!(wrong.status.code(), Some(2), "{wrong:?}");
    assert_eq!(
        last_error_line(&wrong),
        "halter: the decision does not fit the session: the question waits on call call_1, not call_2"
    );
    let unanswered = output(scratch.resume(&[]));
    assert_eq!(unanswered.status.code(), Some(5), "{unanswered:?}");
    assert_eq!(scratch.record(), before);
}

#[test]
fn a_resume_cannot_both_allow_and_refuse() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let run = output(scratch.halter(&[
        "resume",
        "any-session",
        "--allow",
        "call_1",
        "--refuse",
        "call_1",
    ]));
    assert_eq!(run.status.code(), Some(2), "{run:?}");
}

#[test]
fn a_run_set_to_review_asks_the_reviewer_the_policy_names_and_warns_of_the_same_model() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "terraform destroy"})),
        text("deny"),
        text("Done."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let reviewer = scratch.path().join("profile.toml");
    fs::write(
        &policy,
        format!("[review]\nprofile = \"{}\"\n", reviewer.display()),
    )
    .unwrap();

    let run = output(scratch.run(TASK, &["--when-asked", "review"]));

    assert_eq!(run.status.code(), Some(0), "{run:?}");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("the reviewer is the model the session runs on"),
        "{stderr}"
    );
    assert_eq!(when_asked_in_line_0(&scratch), Some(WhenAsked::Review));
    assert_eq!(deciders(&scratch), [DecidedBy::Reviewer]);
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::RefusedByBoundary]);
}
