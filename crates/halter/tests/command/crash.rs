//! The crash test: the dates session is aborted just before and just after each line of its
//! record in turn, then resumed. Built only with the `crash-points` feature.
//!
//! Its profile clears old tool output, so the record holds clears to stop at too.

use std::collections::BTreeMap;
use std::fs;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::process::Command;

use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use serde_json::json;

use crate::hooks;
use crate::mcp_servers;
use crate::model_server::{ModelServer, Reply, text, tool_call, with_tokens};
use crate::scratch::{Scratch, last_error_line, output};

const TASK: &str = "make days_between count days";

/// What `src/dates.py` holds once the session has done its work.
const FIXED: &str = "def days_between(start, end):\n    return (end - start).days\n";

/// The session's replies by turn. Each command adds its call id to a ledger in the
/// workspace when it really runs, so a command run twice shows.
fn by_turn() -> Vec<fn() -> Reply> {
    vec![
        || {
            tool_call(
                "call_1",
                "shell",
                &json!({"command": "echo call_1 >> ledger; cat src/dates.py"}),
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
                &json!({"command": "echo call_3 >> ledger; grep -c days src/dates.py"}),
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

/// The call ids the commands wrote to the ledger in the workspace, one per line, in the order
/// they ran.
fn ledger(scratch: &Scratch) -> String {
    fs::read_to_string(scratch.workspace().join("ledger")).unwrap_or_default()
}

/// The record's lines from a run that was not stopped.
fn uninterrupted() -> Vec<Line> {
    let server = ModelServer::start_by_turn(by_turn(), 4);
    let scratch = Scratch::new(&server.base_url);
    scratch.clear_old_output();
    let run = output(scratch.run(TASK, &[]));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    // The sandbox lets the commands write their ledger, so a command run twice would show.
    assert_eq!(ledger(&scratch), "call_1\ncall_3\n");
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
    let ledger = ledger(scratch);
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

/// A session whose first command asks first and whose second a rule refuses. Each command adds
/// its call id to the ledger in the workspace when it really runs.
fn gated_by_turn() -> Vec<fn() -> Reply> {
    vec![
        || {
            tool_call(
                "call_1",
                "shell",
                &json!({"command": "echo call_1 >> ledger"}),
            )
        },
        || {
            tool_call(
                "call_2",
                "shell",
                &json!({"command": "echo call_2 >> ledger"}),
            )
        },
        || text("Both handled."),
    ]
}

/// A folder for the gated session, under a policy that asks before `echo call_1` and refuses
/// `echo call_2`.
fn gated_scratch(server: &ModelServer) -> Scratch {
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    fs::write(
        &policy,
        "[checkpoints]\nenabled = false\n\
         [rules]\nask = [[\"echo\", \"call_1\"]]\nrefuse = [[\"echo\", \"call_2\"]]\n",
    )
    .unwrap();
    scratch
}

#[test]
fn a_gated_session_stopped_at_any_line_never_runs_a_refused_call_or_an_allowed_one_twice() {
    for (setting, call_1_runs) in [("allow", true), ("refuse", false)] {
        let server = ModelServer::start_by_turn(gated_by_turn(), 3);
        let scratch = gated_scratch(&server);
        let clean = output(scratch.run(TASK, &["--when-asked", setting]));
        assert_eq!(clean.status.code(), Some(0), "{}", last_error_line(&clean));
        let clean_runs = if call_1_runs { "call_1\n" } else { "" };
        assert_eq!(ledger(&scratch), clean_runs);
        let last = scratch.lines().last().unwrap().seq;

        for side in ["before", "after"] {
            for seq in 1..=last {
                let point = format!("{setting} {side}:{seq}");
                let server = ModelServer::start_by_turn(gated_by_turn(), 6);
                let scratch = gated_scratch(&server);
                let mut run = scratch.run(TASK, &["--when-asked", setting]);
                run.env("HALTER_CRASH_AT", format!("{side}:{seq}"));
                assert_eq!(output(run).status.code(), None, "{point}: not stopped");

                let prompt: &[&str] = if seq == 1 && side == "before" {
                    &[TASK]
                } else {
                    &[]
                };
                let mut args = prompt.to_vec();
                args.extend(["--when-asked", setting]);
                let resumed = output(scratch.resume(&args));
                let ended_already = side == "after" && seq == last;
                let expected_status = if ended_already { 2 } else { 0 };
                assert_eq!(
                    resumed.status.code(),
                    Some(expected_status),
                    "{point}: {}",
                    last_error_line(&resumed)
                );
                check_gated_end(&point, &scratch, call_1_runs);
            }
        }
    }
}

/// Checks a gated session's end: `call_2` never ran, `call_1` ran at most once and only when
/// allowed, each call has one result, and `call_1` was asked and decided once.
fn check_gated_end(point: &str, scratch: &Scratch, call_1_runs: bool) {
    let ledger = ledger(scratch);
    let runs: Vec<&str> = ledger.lines().collect();
    assert!(!runs.contains(&"call_2"), "{point}: a refused call ran");
    let call_1_count = runs.iter().filter(|run| **run == "call_1").count();
    assert!(
        call_1_count <= usize::from(call_1_runs),
        "{point}: call_1 ran {call_1_count} times"
    );
    let lines = scratch.lines();
    let results = results(&lines);
    assert_eq!(
        results.get("call_2"),
        Some(&vec![ToolStatus::RefusedByBoundary]),
        "{point}"
    );
    let call_1 = results.get("call_1").cloned().unwrap_or_default();
    let expected: &[ToolStatus] = if call_1_runs {
        &[ToolStatus::Completed, ToolStatus::Unknown]
    } else {
        &[ToolStatus::RefusedByBoundary]
    };
    assert!(
        call_1.len() == 1 && expected.contains(&call_1[0]),
        "{point}: call_1 results {call_1:?}"
    );
    let count =
        |wanted: fn(&Entry) -> bool| lines.iter().filter(|line| wanted(&line.entry)).count();
    assert_eq!(
        count(|entry| matches!(entry, Entry::ApprovalRequested { .. })),
        1,
        "{point}: questions"
    );
    assert_eq!(
        count(|entry| matches!(entry, Entry::ApprovalDecided { .. })),
        1,
        "{point}: decisions"
    );
}

/// The dates session with the finish check on: after the final reply the model is asked to
/// check, runs one more command and answers again.
fn checked_by_turn() -> Vec<fn() -> Reply> {
    let mut replies = by_turn();
    replies.extend([
        (|| {
            tool_call(
                "call_4",
                "shell",
                &json!({"command": "echo call_4 >> ledger; grep -c days src/dates.py"}),
            )
        }) as fn() -> Reply,
        || text("Checked: days_between counts days."),
    ]);
    replies
}

/// A folder for the checked session, whose profile turns the finish check on.
fn checked_scratch(server: &ModelServer) -> Scratch {
    let scratch = Scratch::new(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let text = fs::read_to_string(&profile).unwrap();
    fs::write(&profile, format!("{text}\n[guards]\nfinish_check = true\n")).unwrap();
    scratch
}

#[test]
fn a_session_with_the_finish_check_stopped_at_any_line_asks_it_once_and_ends_the_same() {
    let server = ModelServer::start_by_turn(checked_by_turn(), 6);
    let scratch = checked_scratch(&server);
    let clean = output(scratch.run(TASK, &[]));
    assert_eq!(clean.status.code(), Some(0), "{}", last_error_line(&clean));
    let last = scratch.lines().last().unwrap().seq;

    for side in ["before", "after"] {
        for seq in 1..=last {
            let point = format!("{side}:{seq}");
            let server = ModelServer::start_by_turn(checked_by_turn(), 12);
            let scratch = checked_scratch(&server);
            let mut run = scratch.run(TASK, &[]);
            run.env("HALTER_CRASH_AT", &point);
            assert_eq!(output(run).status.code(), None, "{point}: not stopped");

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
            check_checked_end(&point, &scratch);
        }
    }
}

/// Checks a checked session's end: the dates session's own end, one finish check, a result
/// for the command run after it, and a prompt that ended as completed.
fn check_checked_end(point: &str, scratch: &Scratch) {
    check_session_end(point, scratch);
    let lines = scratch.lines();
    let checks = lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::GuardMessage { .. }))
        .count();
    assert_eq!(checks, 1, "{point}: finish checks");
    let in_doubt = lines.iter().any(|line| {
        matches!(&line.entry, Entry::SessionResumed { calls_in_doubt, .. }
            if calls_in_doubt.iter().any(|call| call == "call_4"))
    });
    let expected = if in_doubt {
        ToolStatus::Unknown
    } else {
        ToolStatus::Completed
    };
    assert_eq!(
        results(&lines).get("call_4"),
        Some(&vec![expected]),
        "{point}: call_4"
    );
    let ends: Vec<&EndReason> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::PromptEnded { end, .. } => Some(end),
            _ => None,
        })
        .collect();
    assert_eq!(ends, [&EndReason::Completed], "{point}");
}

/// The replies of a session whose second prompt changes a file, makes one and deletes one.
fn a_rewound_session() -> Vec<Reply> {
    vec![
        text("Hello."),
        tool_call(
            "call_1",
            "shell",
            &json!({"command": "echo changed > src/dates.py; echo new > new.txt; rm -r tests"}),
        ),
        text("Changed them."),
        text("Carried on."),
    ]
}

/// A session with both of its prompts done, and the line before the second. The server has one
/// more reply.
fn ready_to_rewind() -> (ModelServer, Scratch, String) {
    let server = ModelServer::start(a_rewound_session());
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let ended = output(scratch.run("Hello.", &[]));
    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
    let ended = output(scratch.resume(&["Change files."]));
    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
    let target = scratch
        .lines()
        .iter()
        .rfind(|line| matches!(line.entry, Entry::PromptStarted { .. }))
        .and_then(|line| line.parent)
        .unwrap();
    (server, scratch, target.to_string())
}

/// Every file of the workspace with its text.
fn workspace(scratch: &Scratch) -> BTreeMap<PathBuf, String> {
    let mut files = BTreeMap::new();
    let mut folders = vec![scratch.workspace()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let below = path.strip_prefix(scratch.workspace()).unwrap().to_owned();
                files.insert(below, fs::read_to_string(&path).unwrap());
            }
        }
    }
    files
}

/// The workspace after the second prompt, and after a rewind to before it that nothing stopped.
struct Rewound {
    changed: BTreeMap<PathBuf, String>,
    back: BTreeMap<PathBuf, String>,
    /// The rewind's lines, by their numbers.
    lines: RangeInclusive<u64>,
}

fn not_stopped() -> Rewound {
    let (_server, scratch, target) = ready_to_rewind();
    let changed = workspace(&scratch);
    let first = scratch.lines().last().unwrap().seq + 1;
    let rewound = output(scratch.rewind(&["--to", &target]));
    assert_eq!(
        rewound.status.code(),
        Some(0),
        "{}",
        last_error_line(&rewound)
    );
    Rewound {
        changed,
        back: workspace(&scratch),
        lines: first..=scratch.lines().last().unwrap().seq,
    }
}

#[test]
fn a_rewind_stopped_at_any_line_ends_as_one_that_was_not_stopped() {
    let clean = not_stopped();
    for seq in clean.lines.clone() {
        for side in ["before", "after"] {
            stop_a_rewind_and_go_on(&format!("{side}:{seq}"), &clean);
        }
    }
}

#[test]
fn a_rewind_stopped_after_any_path_ends_as_one_that_was_not_stopped() {
    let clean = not_stopped();
    for count in 1..=3 {
        stop_a_rewind_and_go_on(&format!("restored:{count}"), &clean);
    }
}

#[test]
fn a_rewind_stopped_around_any_snapshot_ends_as_one_that_was_not_stopped() {
    let clean = not_stopped();
    // The process's own first one, the one before the rewind and the one after it.
    for count in 1..=3 {
        for step in ["started", "taken"] {
            stop_a_rewind_and_go_on(&format!("snapshot-{step}:{count}"), &clean);
        }
    }
}

/// Stops a rewind at `point` and carries the session on with another prompt. A rewind that had
/// begun is finished by then. One that had not begun left the files as they were, and is given
/// again first.
fn stop_a_rewind_and_go_on(point: &str, clean: &Rewound) {
    let (server, scratch, target) = ready_to_rewind();
    let mut rewind = scratch.rewind(&["--to", &target]);
    rewind.env("HALTER_CRASH_AT", point);
    assert_eq!(output(rewind).status.code(), None, "{point}: not stopped");
    let lines = scratch.lines();
    let has = |wanted: fn(&Entry) -> bool| lines.iter().any(|line| wanted(&line.entry));
    let begun = has(|entry| matches!(entry, Entry::RewindStarted { .. }));
    let ended = has(|entry| matches!(entry, Entry::Rewound { .. }));
    if !begun {
        assert_eq!(workspace(&scratch), clean.changed, "{point}");
        let again = output(scratch.rewind(&["--to", &target]));
        assert_eq!(
            again.status.code(),
            Some(0),
            "{point}: {}",
            last_error_line(&again)
        );
    }
    let resumed = output(scratch.resume(&["Another way."]));
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "{point}: {}",
        last_error_line(&resumed)
    );

    assert_eq!(workspace(&scratch), clean.back, "{point}");
    let asked = server.finish().remove(3).body.to_string();
    assert!(!asked.contains("Change files."), "{point}: {asked}");
    let closed_late: Vec<bool> = scratch
        .lines()
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::Rewound {
                closed_late,
                receipt,
                ..
            } => {
                assert_eq!(receipt.restored.len(), 3, "{point}: {receipt:?}");
                Some(*closed_late)
            }
            _ => None,
        })
        .collect();
    assert_eq!(closed_late, [begun && !ended], "{point}");
}

/// A session with a command, a call to an MCP server and an edit.
fn extended_by_turn() -> Vec<fn() -> Reply> {
    vec![
        || {
            let input = json!({"command": "echo call_1 >> ledger"});
            tool_call("call_1", "shell", &input)
        },
        || tool_call("call_2", "tracker__look", &json!({})),
        || {
            let input = json!({"path": "new.txt", "old_text": "", "new_text": "new\n"});
            tool_call("call_3", "edit", &input)
        },
        || text("All done."),
    ]
}

/// A folder for that session, whose user approved the server, a hook that lets each of its calls
/// through and one that notes each call that was made.
fn extended_scratch(server: &ModelServer) -> Scratch {
    let scratch = Scratch::on_disk(&server.base_url);
    mcp_servers::set_up(&scratch, "");
    mcp_servers::approve(&scratch, &["look"]);
    let script = scratch.path().join("home/guard.sh");
    mcp_servers::write_script(&script, "#!/bin/bash\nread -r call\n");
    let after = scratch.path().join("home/after.sh");
    let noted = scratch.workspace().join("noted").display().to_string();
    let note = format!("#!/bin/bash\nread -r call\necho \"$call\" >> {noted:?}\necho Noted.\n");
    mcp_servers::write_script(&after, &note);
    let policy = scratch.path().join("home/.halter/policy.toml");
    let tools = ["shell", "tracker__look", "edit"];
    let text = fs::read_to_string(&policy).unwrap()
        + &hooks::table(&script, &tools)
        + &hooks::table_after(&after, &tools);
    fs::write(&policy, text).unwrap();
    hooks::approve_all(&scratch, 2);
    scratch
}

#[test]
fn a_session_with_hooks_stopped_before_any_line_repeats_no_call_and_tells_of_each_hook() {
    stop_the_extended_session_at_each_line("before");
}

#[test]
fn a_session_with_hooks_stopped_after_any_line_repeats_no_call_and_tells_of_each_hook() {
    stop_the_extended_session_at_each_line("after");
}

/// Two tests share this, so that the two sides run at the same time.
fn stop_the_extended_session_at_each_line(side: &str) {
    let server = ModelServer::start_by_turn(extended_by_turn(), 200);
    let scratch = extended_scratch(&server);
    let with_credential = |mut command: Command| {
        command.env(mcp_servers::TOKEN_NAME, mcp_servers::TOKEN);
        command
    };
    let run = || with_credential(scratch.run(TASK, &["--sandbox", "os"]));
    let clean = output(run());
    assert_eq!(clean.status.code(), Some(0), "{}", last_error_line(&clean));
    let last = scratch.lines().last().unwrap().seq;
    for seq in 1..=last {
        let point = format!("{side}:{seq}");
        fs::remove_dir_all(scratch.sessions()).unwrap();
        for file in ["ledger", "noted", "new.txt"] {
            fs::remove_file(scratch.workspace().join(file)).unwrap_or_default();
        }
        let mut stopped = run();
        stopped.env("HALTER_CRASH_AT", &point);
        assert_eq!(output(stopped).status.code(), None, "{point}: not stopped");

        let prompt: &[&str] = if point == "before:1" { &[TASK] } else { &[] };
        let resumed = output(with_credential(scratch.resume(prompt)));

        let expected = if point == format!("after:{last}") {
            2
        } else {
            0
        };
        assert_eq!(
            resumed.status.code(),
            Some(expected),
            "{point}: {}",
            last_error_line(&resumed)
        );
        check_extended_end(&point, &scratch);
    }
}

/// Checks that the command ran once at most, that each call has one result which never says that a
/// call failed that may have been made, that a hook let each call through that was started, and
/// that the hook after it ran once at most and the result tells of it.
fn check_extended_end(point: &str, scratch: &Scratch) {
    let lines = scratch.lines();
    assert!(ledger(scratch).lines().count() <= 1, "{point}");
    let results = results(&lines);
    let noted = fs::read_to_string(scratch.workspace().join("noted")).unwrap_or_default();
    for (call, tool) in [
        ("call_1", "shell"),
        ("call_2", "tracker__look"),
        ("call_3", "edit"),
    ] {
        let started = lines.iter().position(
            |line| matches!(&line.entry, Entry::ToolCallStarted { call_id, .. } if call_id == call),
        );
        let hook = lines.iter().position(
            |line| matches!(&line.entry, Entry::HookFinished { call_id, .. } if call_id == call),
        );
        assert!(hook.unwrap() < started.unwrap(), "{point}: {call}");
        let result = results.get(call).map(Vec::as_slice);
        assert!(
            matches!(result, Some([ToolStatus::Completed | ToolStatus::Unknown])),
            "{point}: {call}: {result:?}"
        );
        let runs = noted.matches(&format!("\"tool\":{tool:?}")).count();
        let told = lines.iter().find_map(|line| match &line.entry {
            Entry::ToolCallFinished {
                call_id, output, ..
            } if call_id == call => Some(output),
            _ => None,
        });
        let told = told.unwrap();
        if told.contains("may not have run") {
            assert!(runs <= 1, "{point}: {call}: {noted}");
        } else {
            assert!(
                told.ends_with("It says:\nNoted."),
                "{point}: {call}: {told}"
            );
            assert_eq!(runs, 1, "{point}: {call}: {noted}");
        }
    }
    let new = fs::read_to_string(scratch.workspace().join("new.txt")).unwrap();
    assert_eq!(new, "new\n", "{point}");
}

/// Halter stops as the check runs on the finished work. A run of the check cut off is run again,
/// and no command of the model's is.
#[test]
fn a_session_stopped_while_its_check_runs_runs_it_again() {
    let server = ModelServer::start_by_turn(by_turn(), 4);
    let scratch = Scratch::new(&server.base_url);
    let check = ["--check", "grep days src/dates.py | grep -q .days"];
    let starts_check = |line: &&Line| matches!(line.entry, Entry::CheckStarted { .. });
    let whole = {
        let server = ModelServer::start_by_turn(by_turn(), 4);
        let scratch = Scratch::new(&server.base_url);
        let run = output(scratch.run(TASK, &check));
        assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
        scratch.lines()
    };
    let last_check = whole.iter().rfind(starts_check).unwrap().seq;
    let mut run = scratch.run(TASK, &check);
    run.env("HALTER_CRASH_AT", format!("after:{last_check}"));
    assert_eq!(output(run).status.code(), None);

    let resumed = output(scratch.resume(&[]));

    let last = last_error_line(&resumed);
    assert_eq!(resumed.status.code(), Some(0), "{last}");
    check_session_end("during the check", &scratch);
    let lines = scratch.lines();
    let started = whole.iter().filter(starts_check).count();
    assert_eq!(lines.iter().filter(starts_check).count(), started + 1);
}

/// What the model writes down before the dates session's older turns leave its view.
const NOTES: &str = "days_between returned a timedelta.";

/// A server for the dates session whose third call takes it over the size it is kept under.
fn compacting_server(most: usize) -> ModelServer {
    let replies = by_turn();
    ModelServer::start_answering(most, move |request| {
        let body = request.body.to_string();
        if body.contains("its older turns are about to leave your view") {
            return text(NOTES);
        }
        if body.contains("echo call_3") {
            return replies[3]();
        }
        let messages = request.body["messages"].as_array().unwrap().iter();
        let turn = messages.filter(|message| message["role"] == "assistant");
        match turn.count() {
            2 => with_tokens(replies[2](), 60_000, 11_000),
            turn => replies[turn](),
        }
    })
}

#[test]
fn a_session_stopped_at_any_line_of_a_compaction_is_compacted_once_and_ends_the_same() {
    let server = compacting_server(5);
    let scratch = Scratch::new(&server.base_url);
    scratch.compact_early();
    let clean = output(scratch.run(TASK, &[]));
    assert_eq!(clean.status.code(), Some(0), "{}", last_error_line(&clean));
    check_compacted_end("not stopped", &scratch);
    let last_call = scratch
        .lines()
        .iter()
        .position(|line| matches!(&line.entry, Entry::ToolCallStarted { call_id, .. } if call_id == "call_3"))
        .unwrap();
    let last = scratch.lines().last().unwrap().seq;

    for side in ["before", "after"] {
        for seq in scratch.lines()[last_call].seq..last {
            let point = format!("{side}:{seq}");
            let server = compacting_server(10);
            let scratch = Scratch::new(&server.base_url);
            scratch.compact_early();
            let mut run = scratch.run(TASK, &[]);
            run.env("HALTER_CRASH_AT", &point);
            assert_eq!(output(run).status.code(), None, "{point}: not stopped");

            let resumed = output(scratch.resume(&[]));
            let error = last_error_line(&resumed);
            assert_eq!(resumed.status.code(), Some(0), "{point}: {error}");
            check_compacted_end(&point, &scratch);
        }
    }
}

/// Checks a compacted session's end: the dates session's own end, one set of notes, and one
/// compaction, whose digest holds them.
fn check_compacted_end(point: &str, scratch: &Scratch) {
    check_session_end(point, scratch);
    let lines = scratch.lines();
    let notes = lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::NotesWritten { .. }))
        .count();
    assert_eq!(notes, 1, "{point}: notes");
    let digests: Vec<&String> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::Compacted { digest, .. } => Some(digest),
            _ => None,
        })
        .collect();
    let [digest] = digests[..] else {
        panic!("{point}: {} compactions", digests.len());
    };
    assert!(digest.contains(NOTES), "{point}: {digest}");
}
