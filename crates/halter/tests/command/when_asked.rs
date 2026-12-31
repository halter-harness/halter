//! The flags `--mode`, `--nobody-there` and `--when-asked`: who answers when the gate stops a command, as line 0 records it and
//! as a headless run answers.

use std::fs;

use halter_core::approval::DecidedBy;
use halter_core::event::{Entry, ToolStatus};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output, statuses};
use crate::screen::{Last, OnTerminal, wait_for_the_prompts_end};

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

/// What a run that sends a listed command says before it starts, and how each question of it was
/// answered.
fn run_with(flags: &[&str]) -> (String, Vec<DecidedBy>, Option<WhenAsked>) {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "terraform destroy"})),
        text("Done."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let run = output(scratch.run(TASK, flags));
    let said = String::from_utf8_lossy(&run.stderr).into_owned();
    (said, deciders(&scratch), when_asked_in_line_0(&scratch))
}

#[test]
fn the_new_names_and_the_old_flag_give_the_same_answers() {
    for (old, new) in [
        ("wait", ["--mode", "ask", "--nobody-there", "wait"]),
        ("refuse", ["--mode", "ask", "--nobody-there", "refuse"]),
    ] {
        let (said_by_old, answers, setting) = run_with(&["--when-asked", old]);
        let (said_by_new, new_answers, new_setting) = run_with(&new);
        assert_eq!((answers, setting), (new_answers, new_setting));
        let name = new.join(" ");
        assert!(
            said_by_old.contains(&format!("Its new name is {name}")),
            "{said_by_old}"
        );
        assert!(!said_by_new.contains("new name"), "{said_by_new}");
    }
}

#[test]
fn a_command_that_can_t_be_read_gets_the_no_that_the_new_flag_promises() {
    for (flags, answers, status) in [
        (
            &["--mode", "ask", "--nobody-there", "refuse"][..],
            vec![DecidedBy::RefuseSetting],
            ToolStatus::RefusedByBoundary,
        ),
        (
            &["--mode", "allow", "--nobody-there", "refuse"],
            vec![DecidedBy::RefuseSetting],
            ToolStatus::RefusedByBoundary,
        ),
        (
            &["--when-asked", "refuse"],
            Vec::new(),
            ToolStatus::Completed,
        ),
    ] {
        let server = ModelServer::start(vec![
            tool_call("call_1", "shell", &json!({"command": "eval \"$EXAMPLE\""})),
            text("Done."),
        ]);
        let scratch = Scratch::new(&server.base_url);
        let flags = [&["--sandbox", "outside"], flags].concat();
        let run = output(scratch.run(TASK, &flags));
        assert_eq!(run.status.code(), Some(0), "{run:?}");
        assert_eq!(deciders(&scratch), answers, "{flags:?}");
        assert_eq!(statuses(&scratch.lines()), [status], "{flags:?}");
    }
}

#[test]
fn the_mode_allow_without_a_reviewer_says_so_and_keeps_the_question() {
    let (said, answers, setting) = run_with(&["--mode", "allow"]);
    assert!(
        said.contains("--mode allow has no reviewer to ask"),
        "{said}"
    );
    assert_eq!((answers, setting), (Vec::new(), Some(WhenAsked::Wait)));
}

#[test]
fn bypass_asks_nothing_says_so_and_has_no_question_to_refuse() {
    let (said, answers, setting) = run_with(&["--mode", "bypass"]);
    assert!(
        said.contains("--mode bypass: Halter asks nothing"),
        "{said}"
    );
    assert_eq!(answers, [DecidedBy::BypassSetting]);
    assert_eq!(setting, Some(WhenAsked::Bypass));

    let scratch = Scratch::new("http://127.0.0.1:9");
    let run = output(scratch.run(TASK, &["--mode", "bypass", "--nobody-there", "refuse"]));
    assert_ne!(run.status.code(), Some(0));
    let said = last_error_line(&run);
    assert!(said.contains("has no question to refuse"), "{said}");
}

#[test]
fn a_policy_file_can_not_turn_bypass_on() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    fs::write(&policy, "when_asked = \"bypass\"\n").unwrap();
    let run = output(scratch.run(TASK, &[]));
    assert_ne!(run.status.code(), Some(0));
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(said.contains("only the command line may set it"), "{said}");
}

#[test]
fn flags_that_contradict_each_other_or_mean_nothing_alone_are_refused() {
    for flags in [
        &["--mode", "ask", "--when-asked", "ask"][..],
        &["--nobody-there", "refuse"],
    ] {
        let scratch = Scratch::new("http://127.0.0.1:9");
        let run = output(scratch.run(TASK, flags));
        assert_eq!(run.status.code(), Some(2), "{run:?}");
    }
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
fn a_resume_says_what_to_know_about_who_answers_from_then_on() {
    for has_reviewer in [false, true] {
        let server = deploy_then_done();
        let scratch = waiting_run(&server);
        if has_reviewer {
            let reviewer = scratch.path().join("profile.toml");
            fs::write(
                scratch.path().join("home/.halter/policy.toml"),
                format!("[review]\nprofile = \"{}\"\n", reviewer.display()),
            )
            .unwrap();
        }

        let resumed = output(scratch.resume(&["--allow", "call_1", "--mode", "allow"]));

        let said = String::from_utf8_lossy(&resumed.stderr);
        for (words, are_said) in [
            ("--mode allow has no reviewer to ask", !has_reviewer),
            (
                "the reviewer is the model the session runs on",
                has_reviewer,
            ),
        ] {
            assert_eq!(said.contains(words), are_said, "{said}");
        }
    }
}

#[test]
fn a_resume_at_the_terminal_says_that_the_mode_allow_has_no_reviewer() {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::new(&server.base_url);
    assert_eq!(output(scratch.run(TASK, &[])).status.code(), Some(0));
    let id = scratch.session_id();
    let flags = ["--resume", &id, "--mode", "allow"];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[]);
    halter
        .written
        .wait_for_a_row("--mode allow has no reviewer to ask");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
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

/// Names the session's own model as the reviewer in the policy file.
fn name_a_reviewer(scratch: &Scratch) {
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let reviewer = scratch.path().join("profile.toml");
    let text = format!("[review]\nprofile = \"{}\"\n", reviewer.display());
    fs::write(&policy, text).unwrap();
}

const SHIFT_TAB: &str = "\u{1b}[Z";

#[test]
fn shift_and_tab_let_the_reviewer_answer_and_the_record_notes_each_switch() {
    let destroy = |call: &str| tool_call(call, "shell", &json!({"command": "terraform destroy"}));
    let server = ModelServer::start(vec![destroy("call_1"), text("deny"), text("Done.")]);
    let scratch = Scratch::new(&server.base_url);
    name_a_reviewer(&scratch);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press(SHIFT_TAB);
    halter
        .written
        .wait_for_a_row("Allow mode. The reviewer model answers");
    halter
        .written
        .wait_for_a_row("the reviewer is the model the session runs on");
    halter.press(&format!("{TASK}\r"));
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.press(SHIFT_TAB);
    halter
        .written
        .wait_for_a_row("Ask mode. You answer every question.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(when_asked_in_line_0(&scratch), Some(WhenAsked::Ask));
    assert_eq!(deciders(&scratch), [DecidedBy::Reviewer]);
    let switches = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::SessionChanged(change) => change.when_asked,
            _ => None,
        });
    let switches: Vec<WhenAsked> = switches.collect();
    assert_eq!(switches, [WhenAsked::Review, WhenAsked::Ask]);
}

#[test]
fn shift_and_tab_without_a_reviewer_say_how_to_name_one() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press(SHIFT_TAB);
    halter
        .written
        .wait_for_a_row("Allow mode can't start: your policy file names");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}
