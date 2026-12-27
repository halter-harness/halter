//! `halter inspect`, with the hidden flags that give it the changes and the files before them.

use std::fs;
use std::process::Output;

use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use halter_core::inspection::Broken;
use halter_core::record::read_lines;
use serde_json::json;

use crate::model_server::{ModelServer, Reply, Request, text, tool_call};
use crate::scratch::{DATES, Scratch, end_of, last_error_line, output, statuses};

const TASK: &str = "Make days_between count days. It must work for one day.";

/// Runs a session that does `TASK` by saying so, and then inspects its work with an inspector that
/// answers with `replies` and gets the flags `extra`. The user's policy file holds `policy` then.
fn inspected(replies: Vec<Reply>, policy: &str, extra: &[&str]) -> (Output, Scratch, Vec<Request>) {
    let mut all = vec![text("It counts days now.")];
    let of_the_session = all.len();
    all.extend(replies);
    let server = ModelServer::start(all);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let ran = output(scratch.run(TASK, &[]));
    assert_eq!(ran.status.code(), Some(0), "{}", last_error_line(&ran));
    let earlier = scratch.path().join("earlier.jsonl");
    let record = scratch.sessions().join(scratch.session_id());
    let mut lines = fs::read(record.join("record.jsonl")).expect("it can be read");
    // A session that was killed can leave a line like this.
    lines.extend(b"{\"seq\": 9, \"ty\n");
    fs::write(&earlier, lines).expect("the scratch folder is writable");
    fs::remove_dir_all(record).expect("the session's folder goes");
    let write = |name: &str, text: &str| {
        fs::write(scratch.path().join(name), text).expect("the scratch folder is writable");
    };
    write("changes.patch", "+    return (end - start).days\n");
    write("files.txt", "src/dates.py\n./tests/test_dates.py\n");
    write("told.md", "Look twice.\n");
    fs::create_dir_all(scratch.path().join("home/.halter")).expect("the home is writable");
    write("home/.halter/policy.toml", policy);

    let at = |name: &str| scratch.path().join(name).display().to_string();
    let (changes, files, profile) = (at("changes.patch"), at("files.txt"), at("profile.toml"));
    let (earlier, sessions, told) = (at("earlier.jsonl"), at("sessions"), at("told.md"));
    let mut arguments = vec!["inspect", &earlier, "--changes", &changes];
    arguments.extend(["--files-before", &files, "--profile", &profile]);
    arguments.extend(["--session-dir", &sessions, "--instructions", &told]);
    arguments.extend(extra);
    let mut command = scratch.halter(&arguments);
    command.env("EXAMPLE_REVIEWER_KEY", "made-up");
    let shown = output(command);
    let requests = server.requests().split_off(of_the_session);
    (shown, scratch, requests)
}

fn entries(lines: Vec<Line>) -> Vec<Entry> {
    lines.into_iter().map(|line| line.entry).collect()
}

#[test]
fn finished_work_is_inspected_where_it_lies_and_stays_as_it_is() {
    let try_it = "echo spoiled > src/dates.py; echo 'got 1 day'";
    let fault = json!({
        "problem": "One day gives the wrong count.",
        "task_words": "It must work for one day.",
        "command": try_it,
        "printed": "got 1 day",
    });
    let replies = vec![
        text("- one day works\n  words: It must work for one day."),
        tool_call("h1", "shell", &json!({"command": try_it})),
        tool_call("h2", "report_finding", &fault),
        text("One fault."),
    ];

    let (shown, scratch, requests) = inspected(replies, "", &["--sandbox", "outside"]);

    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let first = requests[0].body.to_string();
    assert!(first.contains("Look twice."), "{first}");
    assert!(first.contains(TASK), "{first}");
    let second = requests[1].body.to_string();
    assert!(
        second.contains("+    return (end - start).days"),
        "{second}"
    );
    assert!(second.contains("It counts days now."), "{second}");
    let lines = read_lines(&scratch.sessions(), &scratch.session_id()).expect("it has a record");
    let entries = entries(lines);
    let Some(Entry::Inspected {
        findings, put_back, ..
    }) = entries
        .iter()
        .find(|entry| matches!(entry, Entry::Inspected { .. }))
    else {
        panic!("the inspection has a line");
    };
    let words = "It must work for one day.".to_owned();
    assert_eq!(findings[0].broken, Broken::Words(words));
    assert_eq!(put_back, &["src/dates.py"]);
    let dates = scratch.workspace().join("src/dates.py");
    assert_eq!(fs::read_to_string(dates).expect("it is there"), DATES);
    let Some(Entry::PromptEnded { end, .. }) = entries.last() else {
        panic!("the prompt has ended");
    };
    assert_eq!(*end, EndReason::Completed);
}

/// How each command of the inspector ended, by its own record.
fn commands_of_the_inspector(scratch: &Scratch) -> Vec<ToolStatus> {
    let helpers = scratch.sessions().join(scratch.session_id());
    let own = read_lines(&helpers.join("helpers"), "1").expect("the inspector has a record");
    statuses(&own)
}

/// How a command that Halter can't read ends without a sandbox, under `policy` and with `flags`.
fn unreadable_command_ends_as(policy: &str, flags: &[&str]) -> ToolStatus {
    let replies = vec![
        text("- one day works\n  words: It must work for one day."),
        tool_call("h1", "shell", &json!({"command": "eval \"$(echo true)\""})),
        text("All points hold."),
    ];
    let extra = [&["--sandbox", "outside"], flags].concat();
    let (shown, scratch, _) = inspected(replies, policy, &extra);
    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let ended = commands_of_the_inspector(&scratch);
    assert_eq!(ended.len(), 1, "{ended:?}");
    ended[0]
}

#[test]
fn a_command_that_can_not_be_read_does_not_run_without_a_sandbox() {
    let ended = unreadable_command_ends_as("", &[]);
    assert_eq!(ended, ToolStatus::RefusedByBoundary);
}

#[test]
fn a_command_that_can_not_be_read_runs_when_the_policy_says_refuse() {
    let ended = unreadable_command_ends_as("when_asked = \"refuse\"\n", &[]);
    assert_eq!(ended, ToolStatus::Completed);
}

#[test]
fn a_command_that_can_not_be_read_runs_when_the_flag_says_refuse() {
    let ended = unreadable_command_ends_as("", &["--when-asked", "refuse"]);
    assert_eq!(ended, ToolStatus::Completed);
}

#[test]
fn no_command_sees_the_key_of_the_reviewer_the_policy_names() {
    let folder = Scratch::new("http://127.0.0.1:9");
    let reviewer = folder.path().join("reviewer.toml");
    let profile = fs::read_to_string(folder.path().join("profile.toml")).unwrap();
    let profile = profile.replace("EXAMPLE_API_KEY", "EXAMPLE_REVIEWER_KEY");
    fs::write(&reviewer, profile).unwrap();
    let policy = format!("[review]\nprofile = \"{}\"\n", reviewer.display());
    let command = "echo \"key: ${EXAMPLE_REVIEWER_KEY-not there}\"";
    let replies = vec![
        text("- one day works\n  words: It must work for one day."),
        tool_call("h1", "shell", &json!({"command": command})),
        text("All points hold."),
    ];
    let (shown, _scratch, requests) = inspected(replies, &policy, &["--sandbox", "outside"]);
    assert_eq!(shown.status.code(), Some(0), "{}", last_error_line(&shown));
    let last = requests.last().expect("the inspector's model was called");
    let sent = last.body.to_string();
    assert!(sent.contains("key: not there"), "{sent}");
}

#[test]
fn a_failing_test_counts_when_the_list_of_files_has_it_however_its_path_is_written() {
    let fails = "echo tests/test_dates.py; echo 1 failed";
    let fault = json!({
        "problem": "A test fails.",
        "test_file": "tests/test_dates.py",
        "command": fails,
        "printed": "1 failed",
    });
    let replies = vec![
        text("- one day works\n  words: It must work for one day."),
        tool_call("h1", "shell", &json!({"command": fails})),
        tool_call("h2", "report_finding", &fault),
        text("One fault."),
    ];
    let (_, scratch, _) = inspected(replies, "", &["--sandbox", "outside"]);
    let found = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::Inspected { findings, .. } => Some(findings),
            _ => None,
        });
    let file = "tests/test_dates.py".to_owned();
    assert_eq!(
        found.expect("it has a line")[0].broken,
        Broken::TestFile(file)
    );
}

#[test]
fn the_flag_for_model_calls_caps_the_inspector() {
    let replies = vec![text("- one day works\n  words: It must work for one day.")];
    let flags = ["--sandbox", "outside", "--max-turns", "1"];
    let (_, scratch, requests) = inspected(replies, "", &flags);
    assert_eq!(requests.len(), 1);
    assert_eq!(end_of(&scratch.lines()), EndReason::TurnCap);
}

#[test]
fn a_hook_in_the_policy_guards_an_inspection_or_the_user_hears_that_it_does_not() {
    let policy = "[[hooks]]\nwhen = \"before_call\"\ntools = [\"shell\"]\n\
                  command = [\"/opt/guard\"]\n";
    // Nobody has approved it, so a session that counts on it does not start.
    let (shown, _, requests) = inspected(Vec::new(), policy, &["--sandbox", "os"]);
    assert_eq!(shown.status.code(), Some(2));
    assert!(last_error_line(&shown).contains("/opt/guard"), "{shown:?}");
    assert!(requests.is_empty());

    let replies = vec![text("There is nothing to list."), text("All points hold.")];
    let (shown, _, _) = inspected(replies, policy, &["--sandbox", "outside"]);
    let said = String::from_utf8_lossy(&shown.stderr);
    let expected = "so Halter does not apply the policy's hooks";
    assert!(said.contains(expected), "{said}");
}

#[test]
fn a_file_that_is_no_record_is_refused_before_anything_is_sent() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    let empty = scratch.path().join("empty");
    fs::write(&empty, "").expect("the scratch folder is writable");
    let profile = scratch.path().join("profile.toml").display().to_string();
    let empty = empty.display().to_string();
    let inspect = |record: &str| {
        let arguments = [
            "inspect",
            record,
            "--changes",
            &empty,
            "--files-before",
            &empty,
            "--profile",
            &profile,
        ];
        let shown = output(scratch.halter(&arguments));
        assert_eq!(shown.status.code(), Some(2));
        last_error_line(&shown)
    };

    let no_record = inspect(&profile);
    assert!(
        no_record.contains("is damaged at line 0: not a valid record line"),
        "{no_record}"
    );
    let nothing = inspect(&empty);
    assert!(nothing.contains("has no complete line 0"), "{nothing}");
    assert!(server.requests().is_empty());
}
