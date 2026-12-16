//! The crash test: the dates session is aborted just before and just after each line of its
//! record in turn, then resumed. Built only with the `crash-points` feature.
//!
//! Its profile clears old tool output, so the record holds clears to stop at too.

use std::collections::BTreeMap;
use std::fs;

use halter_core::event::{Entry, Line, ToolStatus};
use serde_json::json;

use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output};

const TASK: &str = "make days_between count days";

/// What `src/dates.py` holds once the session has done its work.
const FIXED: &str = "def days_between(start, end):\n    return (end - start).days\n";

/// The session's replies by turn. Each command adds its call id to a ledger outside the
/// workspace when it really runs, so a command run twice shows.
fn by_turn() -> Vec<fn() -> Reply> {
    vec![
        || {
            tool_call(
                "call_1",
                "shell",
                &json!({"command": "echo call_1 >> ../ledger; cat src/dates.py"}),
            )
        },
        || {
            tool_call(
                "call_2",
                "edit",
                &json!({
                    "path": "src/dates.py",
                    "old_text": "return end - start",
                    "new_text": "return (end - start).days"
                }),
            )
        },
        || {
            tool_call(
                "call_3",
                "shell",
                &json!({"command": "echo call_3 >> ../ledger; grep -c days src/dates.py"}),
            )
        },
        || text("days_between counts days now."),
    ]
}

/// Each call's result lines, by call id.
fn results(lines: &[Line]) -> BTreeMap<String, Vec<ToolStatus>> {
    let mut results: BTreeMap<String, Vec<ToolStatus>> = BTreeMap::new();
    for line in lines {
        if let Entry::ToolCallFinished {
            call_id, status, ..
        } = &line.entry
        {
            results.entry(call_id.clone()).or_default().push(*status);
        }
    }
    results
}

/// The record's lines from a run that was not stopped.
fn uninterrupted() -> Vec<Line> {
    let server = ModelServer::start_by_turn(by_turn(), 4);
    let scratch = Scratch::new(&server.base_url);
    scratch.clear_old_output();
    let run = output(scratch.run(TASK, &[]));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let lines = scratch.lines();
    let clears = lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::ContextCleared { .. }))
        .count();
    assert_eq!(
        clears, 2,
        "the session clears before its third and fourth turns"
    );
    lines
}

/// The points where a shell command had started and its result was not yet written.
fn shell_in_doubt_points(lines: &[Line]) -> Vec<(String, String)> {
    let mut points = Vec::new();
    for line in lines {
        if let Entry::ToolCallStarted { call_id, name, .. } = &line.entry
            && name == "shell"
        {
            points.push((format!("after:{}", line.seq), call_id.clone()));
            points.push((format!("before:{}", line.seq + 1), call_id.clone()));
        }
    }
    points
}

#[test]
fn a_session_stopped_just_before_any_line_resumes_to_the_same_end_and_repeats_nothing() {
    stop_and_resume_at_each_line("before");
}

#[test]
fn a_session_stopped_just_after_any_line_resumes_to_the_same_end_and_repeats_nothing() {
    stop_and_resume_at_each_line("after");
}

#[test]
fn a_resume_stopped_again_at_any_line_resumes_to_the_same_end_and_repeats_nothing() {
    let clean = uninterrupted();
    let last = clean.last().unwrap().seq;
    // The first stop leaves the record ending at a command in doubt, two calls to run and a
    // model call to make, so the resume writes every kind of line before its own end.
    let (first, _) = shell_in_doubt_points(&clean).remove(0);
    let first_seq: u64 = first.trim_start_matches("after:").parse().unwrap();
    // The resume writes `session_resumed` next, and about as many lines as were left.
    for seq in first_seq + 1..=last + 1 {
        let point = format!("{first} then after:{seq}");
        let server = ModelServer::start_by_turn(by_turn(), 8);
        let scratch = Scratch::new(&server.base_url);
        scratch.clear_old_output();
        let mut run = scratch.run(TASK, &[]);
        run.env("HALTER_CRASH_AT", &first);
        assert_eq!(
            output(run).status.code(),
            None,
            "{point}: the run was not stopped"
        );
        let mut resume = scratch.resume(&[]);
        resume.env("HALTER_CRASH_AT", format!("after:{seq}"));
        let stopped = output(resume);
        if stopped.status.code().is_some() {
            // The resume ended before reaching that line, so there is nothing left to stop.
            assert_eq!(
                stopped.status.code(),
                Some(0),
                "{point}: {}",
                last_error_line(&stopped)
            );
            continue;
        }
        let ended_already = matches!(
            scratch.lines().last().map(|line| &line.entry),
            Some(Entry::PromptEnded { .. })
        );
        let resumed = output(scratch.resume(&[]));
        let expected_status = if ended_already { 2 } else { 0 };
        assert_eq!(
            resumed.status.code(),
            Some(expected_status),
            "{point}: {}",
            last_error_line(&resumed)
        );
        check_session_end(&point, &scratch);
    }
}

/// Stops the session at `side` of each line in turn, resumes it, and checks the five things
/// that must hold: the workspace ends as after a run that was not stopped, the edit is made
/// once, an interrupted command is unknown, no command runs twice, and every line reads back.
fn stop_and_resume_at_each_line(side: &str) {
    let clean = uninterrupted();
    let last = clean.last().unwrap().seq;
    let in_doubt = shell_in_doubt_points(&clean);
    for point in (1..=last).map(|seq| format!("{side}:{seq}")) {
        let server = ModelServer::start_by_turn(by_turn(), 8);
        let scratch = Scratch::new(&server.base_url);
        scratch.clear_old_output();
        let mut run = scratch.run(TASK, &[]);
        run.env("HALTER_CRASH_AT", &point);
        let crashed = output(run);
        assert_eq!(
            crashed.status.code(),
            None,
            "{point}: the run was not stopped"
        );

        // Before line 1 the prompt is not in the record yet, so it is given again.
        let prompt: &[&str] = if point == "before:1" { &[TASK] } else { &[] };
        let resumed = output(scratch.resume(prompt));

        let ended_already = point == format!("after:{last}");
        let expected_status = if ended_already { 2 } else { 0 };
        assert_eq!(
            resumed.status.code(),
            Some(expected_status),
            "{point}: {}",
            last_error_line(&resumed)
        );
        check_session_end(&point, &scratch);
        let expected: Vec<&str> = in_doubt
            .iter()
            .filter(|(at, _)| *at == point)
            .map(|(_, call)| call.as_str())
            .collect();
        let doubted: Vec<String> = scratch
            .lines()
            .into_iter()
            .filter_map(|line| match line.entry {
                Entry::SessionResumed { calls_in_doubt, .. } => Some(calls_in_doubt),
                _ => None,
            })
            .flatten()
            .filter(|call| call != "call_2")
            .collect();
        assert_eq!(doubted, expected, "{point}: commands in doubt");
    }
}

/// Checks what must hold however often the session was stopped: the workspace ends as after a
/// run that was not stopped, no command runs twice, every call has one result line, and only a
/// command named in doubt by a resume is unknown.
fn check_session_end(point: &str, scratch: &Scratch) {
    let lines = scratch.lines();
    assert_eq!(
        fs::read_to_string(scratch.workspace().join("src/dates.py")).unwrap(),
        FIXED,
        "{point}"
    );
    let ledger = fs::read_to_string(scratch.path().join("ledger")).unwrap_or_default();
    let mut runs: Vec<&str> = ledger.lines().collect();
    let count = runs.len();
    runs.dedup();
    assert_eq!(
        runs.len(),
        count,
        "{point}: a command ran twice: {ledger:?}"
    );
    let in_doubt: Vec<&String> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::SessionResumed { calls_in_doubt, .. } => Some(calls_in_doubt),
            _ => None,
        })
        .flatten()
        .collect();
    let results = results(&lines);
    for call in ["call_1", "call_2", "call_3"] {
        let shell = call != "call_2";
        let expected = if shell && in_doubt.iter().any(|doubted| *doubted == call) {
            ToolStatus::Unknown
        } else {
            ToolStatus::Completed
        };
        assert_eq!(results.get(call), Some(&vec![expected]), "{point}: {call}");
    }
}
