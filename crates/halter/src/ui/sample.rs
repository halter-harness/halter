//! Made-up record lines and events for the UI's tests.

use crate::ui::step_files::StepFiles;
use halter_core::event::Line;
use halter_core::job_ending::JobEnding;
use halter_core::profile::Profile;
use halter_core::rewind::differences::{FileContents, FileDifference, HeldFile};
use halter_core::rewind::part_changes::{ChangedFile, ChangedLines, PartDifferences};
use halter_core::session::Event;
use serde_json::{Value, json};

/// The record fixture of the core crate, whose first line is a whole manifest.
const RECORD: &str = include_str!("../../../halter-core/tests/fixtures/record.jsonl");

/// Line 0 of a session whose profile has prices and a window of 200,000 tokens.
pub(crate) fn session_started() -> Event {
    let mut first: Value =
        serde_json::from_str(RECORD.lines().next().expect("the fixture has a first line"))
            .expect("the fixture's lines are JSON");
    first["profile"]["model"]["window_tokens"] = json!(200_000);
    recorded(first)
}

/// A recorded line from its JSON, with the type, the fields and the time given.
pub(crate) fn line(seq: u64, at: &str, kind: &str, mut fields: Value) -> Event {
    fields["seq"] = json!(seq);
    fields["parent"] = json!(seq.checked_sub(1));
    fields["ts"] = json!(format!("2027-01-10T09:{at}Z"));
    fields["type"] = json!(kind);
    recorded(fields)
}

fn recorded(value: Value) -> Event {
    let line: Line = serde_json::from_value(value).expect("the made-up line is a valid line");
    Event::Recorded(line)
}

pub(crate) fn changed_to(seq: u64, at: &str, settings: &Profile) -> Event {
    let change = json!({"sha256": settings.sha256(), "settings": settings});
    line(seq, at, "session_changed", json!({"profile": change}))
}

/// Three prompts after the first two lines of a session, each with a reply of 25,000 tokens. A model
/// with a small window sees the last one whole and a digest of the others.
pub(crate) fn a_long_conversation() -> Vec<Event> {
    let prompts = [2, 6, 10].into_iter().map(|seq| {
        [
            prompt_started(seq, "00:01.000", "go"),
            turn_started(seq + 1, "00:01.000"),
            reply(seq + 2, "00:04.000", &"r".repeat(100_000), 75_000),
            prompt_ended(seq + 3, "00:04.000"),
        ]
    });
    prompts.flatten().collect()
}

/// A prompt at work on its third part. The first one looked around and ended with tests that failed, the
/// second one mended them and ended with a lint that fails, and a command of the third still runs.
pub(crate) fn a_run_of_three_parts() -> Vec<Event> {
    let edit = json!({
        "path": "src/dates.py",
        "old_text": "def days(year):\n    return 365\n",
        "new_text": "def days(year):\n    return 366 if leap(year) else 365\n",
    });
    let first = "I look at how the report counts its days first.";
    let second = "The report takes every year for one of 365 days.";
    let third = "The tests pass. I try the report on a leap year.";
    let failed = "exit code 1\n..FF.\nE   AssertionError: assert 365 == 366\n\
                  2 failed, 29 passed in 0.31s\n";
    let unused = "exit code 1\nsrc/report.py:3:8: F401 `os` imported but unused\n";
    let mut events = vec![
        session_started(),
        prompt_started(1, "00:00.000", "make the report count leap days"),
        turn_started(2, "00:00.100"),
        reply_with_calls(3, "00:02.000", first, &[]),
    ];
    run(
        &mut events,
        "00:03.000",
        "rg -n 365 src",
        "exit code 0\nsrc/dates.py:2:    return 365\n",
        0,
    );
    run(
        &mut events,
        "00:05.000",
        "cat src/report.py src/dates.py",
        "exit code 0\nimport os\n",
        0,
    );
    run(&mut events, "00:08.000", "python3 -m pytest", failed, 1);
    let seq = events.len() as u64;
    let (at, edited) = ("00:12.000", "Edited src/dates.py.");
    events.extend([
        reply_with_calls(seq, at, second, &[]),
        edit_started(seq + 1, at, "edit", &edit, (Some("0"), "1")),
        call_finished(seq + 2, at, "edit", "completed", edited, None, Some(5)),
    ]);
    run(
        &mut events,
        "00:15.000",
        "python3 -m pytest",
        "exit code 0\n31 passed in 0.29s\n",
        0,
    );
    run(&mut events, "00:18.000", "ruff check src", unused, 1);
    let seq = events.len() as u64;
    let (at, asked) = (
        "00:21.000",
        json!({"command": "curl https://example.com/years"}),
    );
    let why = "The user has not allowed example.com.";
    events.extend([
        reply_with_calls(seq, at, third, &[("refused", "shell", asked)]),
        call_finished(seq + 1, at, "refused", "refused", why, None, None),
        command_started(
            seq + 2,
            "00:22.000",
            "report",
            "python3 scripts/report.py 2028",
        ),
        Event::ToolOutput {
            call_seq: seq + 2,
            text: "January 31\nFebruary 29\nMarch 31\nApril 30\n".to_owned(),
            bytes_skipped: 0,
        },
    ]);
    events
}

/// A command that starts, prints `output` and exits with `exit_code`, as the next two of the `events`.
fn run(events: &mut Vec<Event>, at: &str, command: &str, output: &str, exit_code: i32) {
    let seq = events.len() as u64;
    let id = format!("call-{seq}");
    events.push(command_started(seq, at, &id, command));
    let (status, took) = ("completed", Some(400));
    let ended = call_finished(seq + 1, at, &id, status, output, Some(exit_code), took);
    events.push(ended);
}

/// A session at work with `calls` model calls, up to 899. Each has a reply and the step that it asks
/// for: every eighth an edit, and the others a command with 60 lines of output. Every tenth reply
/// has a block of code. A new prompt starts every 25 calls, and the last one still runs.
pub(crate) fn session_of(calls: u64) -> Vec<Event> {
    let rows =
        (0..60).map(|row| format!("test month_{row:02}::has_the_right_number_of_days ... ok\n"));
    let output = format!("exit code 0\n{}", rows.collect::<String>());
    let edit = json!({
        "path": "dates.py",
        "old_text": "def valid(month, day):\n    return day <= 31\n",
        "new_text": "def valid(month, day):\n    return day <= days(month)\n",
    });
    let mut events = vec![session_started()];
    for call in 0..calls {
        let at = format!("{:02}:{:02}.000", 4 * call / 60, 4 * call % 60);
        if call % 25 == 0 {
            if call > 0 {
                events.push(prompt_ended(events.len() as u64, &at));
            }
            let text = "check the next month of the calendar";
            events.push(prompt_started(events.len() as u64, &at, text));
        }
        let code = "\n\n```rust\nfn days(month: u8) -> u8 {\n    30 + (month % 2)\n}\n```";
        let text = format!(
            "Step {call}: the month of **February** still lets day 30 through, since `valid` only \
             compares the day with 31. I look at how the other months are checked first.{}",
            if call % 10 == 0 { code } else { "" }
        );
        let (id, seq) = (format!("call-{call}"), events.len() as u64);
        events.push(turn_started(seq, &at));
        if call % 8 == 7 {
            let calls = [(id.as_str(), "edit", edit.clone())];
            events.push(reply_with_calls(seq + 1, &at, &text, &calls));
            events.push(edit_started(seq + 2, &at, &id, &edit, (Some("0"), "1")));
            let said = "Edited dates.py.";
            events.push(call_finished(
                seq + 3,
                &at,
                &id,
                "completed",
                said,
                None,
                Some(5),
            ));
        } else {
            let calls = [(
                id.as_str(),
                "shell",
                json!({"command": "cargo test calendar"}),
            )];
            events.push(reply_with_calls(seq + 1, &at, &text, &calls));
            events.push(command_started(seq + 2, &at, &id, "cargo test calendar"));
            let ended = call_finished(seq + 3, &at, &id, "completed", &output, Some(0), Some(900));
            events.push(ended);
        }
    }
    events
}

pub(crate) fn prompt_started(seq: u64, at: &str, text: &str) -> Event {
    line(
        seq,
        at,
        "prompt_started",
        json!({"prompt": 1, "text": text}),
    )
}

/// Three lines from `seq` on, of an inspection that ended for `reason` and showed `faults`.
pub(crate) fn inspection(seq: u64, reason: &str, faults: &Value) -> [Event; 3] {
    let at = "00:45.000";
    let started = json!({
        "helper": 1,
        "role": "inspector",
        "model": "example-model-1",
        "record": "helpers/1/record.jsonl",
    });
    let ended = json!({
        "helper": 1,
        "outcome": "ended",
        "reason": reason,
        "used": {
            "turns": 9,
            "usage": {
                "input_tokens": 4000,
                "cache_read_tokens": 9000,
                "cache_write_tokens": 0,
                "output_tokens": 500
            },
            "cost_usd": 0.00345
        },
    });
    let inspected = json!({
        "helper": 1,
        "points": [],
        "findings": faults,
        "dropped": [],
        "put_back": [],
        "repository_moved": false,
    });
    [
        line(seq, at, "helper_started", started),
        line(seq + 1, at, "helper_ended", ended),
        line(seq + 2, at, "inspected", inspected),
    ]
}

/// A fault against the words of the task, and one that a test of the project shows.
pub(crate) fn two_faults() -> Value {
    json!([
        {
            "problem": "A leap day is refused in 2028.",
            "words": "fix the failing date test",
            "command": "python - <<'END'\nfrom dates import valid\nprint(valid(2028, 2, 29))\nEND",
            "printed": "False\n",
        },
        {
            "problem": "The tests of the week view fail.",
            "test_file": "tests/test_week.py",
            "command": "pytest -q tests/test_week.py",
            "printed": "1\n2\n3\n4\n5\n6\n7\n8\n1 failed\n",
        },
    ])
}

pub(crate) fn turn_started(seq: u64, at: &str) -> Event {
    line(
        seq,
        at,
        "turn_started",
        json!({"turn": 1, "request_sha256": "0".repeat(64)}),
    )
}

/// A complete reply with one text block, its tokens and its cost.
pub(crate) fn reply(seq: u64, at: &str, text: &str, cache_read: u64) -> Event {
    line(
        seq,
        at,
        "assistant_message",
        json!({
            "turn": 1,
            "stop": "end_turn",
            "blocks": [{"type": "text", "text": text}],
            "usage": {
                "input_tokens": 120,
                "cache_read_tokens": cache_read,
                "cache_write_tokens": 0,
                "output_tokens": 60
            },
            "cost_usd": 0.0041,
            "model": "example-model-1",
            "provider_content": {
                "provider": "openai-compatible",
                "message": {"role": "assistant", "content": text}
            }
        }),
    )
}

pub(crate) fn prompt_ended(seq: u64, at: &str) -> Event {
    let totals = json!({
        "turns": 1,
        "usage": {
            "input_tokens": 120,
            "cache_read_tokens": 3000,
            "cache_write_tokens": 0,
            "output_tokens": 60
        },
        "cost_usd": 0.0041
    });
    line(
        seq,
        at,
        "prompt_ended",
        json!({
            "prompt": 1,
            "reason": "completed",
            "prompt_totals": totals,
            "session_totals": totals
        }),
    )
}

pub(crate) fn delta(text: &str) -> Event {
    Event::MessageDelta {
        turn: 1,
        attempt: 1,
        text: text.to_owned(),
    }
}

/// Line 0 of a session that works in `workspace`.
pub(crate) fn session_started_in(workspace: &std::path::Path) -> Event {
    let Event::Recorded(mut line) = session_started() else {
        unreachable!("session_started gives a recorded line");
    };
    let halter_core::event::Entry::SessionStarted(manifest) = &mut line.entry else {
        unreachable!("line 0 is the manifest");
    };
    manifest.workspace = workspace.display().to_string();
    Event::Recorded(line)
}

/// A complete reply with some text and tool calls, each given as its id, name and input.
pub(crate) fn reply_with_calls(
    seq: u64,
    at: &str,
    text: &str,
    calls: &[(&str, &str, Value)],
) -> Event {
    let mut blocks = vec![json!({"type": "text", "text": text})];
    for (id, name, input) in calls {
        blocks.push(json!({"type": "tool_call", "id": id, "name": name, "input": input}));
    }
    line(
        seq,
        at,
        "assistant_message",
        json!({
            "turn": 1,
            "stop": "tool_use",
            "blocks": blocks,
            "usage": {
                "input_tokens": 120,
                "cache_read_tokens": 3000,
                "cache_write_tokens": 0,
                "output_tokens": 60
            },
            "cost_usd": 0.0041,
            "model": "example-model-1",
            "provider_content": {
                "provider": "openai-compatible",
                "message": {"role": "assistant", "content": text}
            }
        }),
    )
}

/// A shell command starting.
pub(crate) fn command_started(seq: u64, at: &str, call_id: &str, command: &str) -> Event {
    line(
        seq,
        at,
        "tool_call_started",
        json!({
            "call_id": call_id,
            "name": "shell",
            "input": {"command": command},
            "before_sha256": null,
            "after_sha256": null
        }),
    )
}

/// A call to the tool `look` of the MCP server `tracker` starting.
pub(crate) fn server_call_started(seq: u64, at: &str, call_id: &str, input: &Value) -> Event {
    line(
        seq,
        at,
        "tool_call_started",
        json!({
            "call_id": call_id,
            "name": "tracker__look",
            "input": input,
            "before_sha256": null,
            "after_sha256": null,
            "server": {"name": "tracker", "tool": "look"}
        }),
    )
}

/// A search of the web starting.
pub(crate) fn search_started(seq: u64, at: &str, call_id: &str, query: &str) -> Event {
    own_call_started(seq, at, call_id, ("web_search", &json!({"query": query})))
}

/// A call starting to the tool of Halter's own `name`, with `input`.
pub(crate) fn own_call_started(
    seq: u64,
    at: &str,
    call_id: &str,
    (name, input): (&str, &Value),
) -> Event {
    line(
        seq,
        at,
        "tool_call_started",
        json!({
            "call_id": call_id,
            "name": name,
            "input": input,
            "before_sha256": null,
            "after_sha256": null
        }),
    )
}

/// An edit starting, with the file's hashes before and after it.
pub(crate) fn edit_started(
    seq: u64,
    at: &str,
    call_id: &str,
    input: &Value,
    hashes: (Option<&str>, &str),
) -> Event {
    line(
        seq,
        at,
        "tool_call_started",
        json!({
            "call_id": call_id,
            "name": "edit",
            "input": input,
            "before_sha256": hashes.0,
            "after_sha256": hashes.1
        }),
    )
}

/// A tool call ending with its status, what the model is shown, its exit code and its time.
pub(crate) fn call_finished(
    seq: u64,
    at: &str,
    call_id: &str,
    status: &str,
    output: &str,
    exit_code: Option<i32>,
    duration_ms: Option<u64>,
) -> Event {
    line(
        seq,
        at,
        "tool_call_finished",
        json!({
            "call_id": call_id,
            "status": status,
            "output": output,
            "exit_code": exit_code,
            "duration_ms": duration_ms,
            "bytes_left_out": 0
        }),
    )
}

/// A background job starting, on these ports.
pub(crate) fn job_started(seq: u64, at: &str, job: u32, command: &str, ports: &[u16]) -> Event {
    line(
        seq,
        at,
        "job_started",
        json!({
            "job": job,
            "call_id": format!("call-{job}"),
            "command": command,
            "ports": ports,
            "output_file": format!("outputs/job-{job}.txt"),
        }),
    )
}

/// A background job ending this way after `ran_ms`, with this much output.
pub(crate) fn job_ended(
    seq: u64,
    at: &str,
    job: u32,
    ending: &JobEnding,
    ran_ms: u64,
    output_bytes: u64,
) -> Event {
    let mut fields = serde_json::to_value(ending).expect("an ending is JSON");
    fields["job"] = json!(job);
    fields["ran_ms"] = json!(ran_ms);
    fields["output_bytes"] = json!(output_bytes);
    line(seq, at, "job_ended", fields)
}

/// The ending of a job whose command ended by itself with this exit code.
pub(crate) fn job_exit(exit_code: i32) -> JobEnding {
    JobEnding::Exited {
        exit_code: Some(exit_code),
        signal: None,
    }
}

/// What a command changed that made each of `files` from the first text to the second one. A file that
/// was not there before has none.
pub(crate) fn changed_files(files: &[(&str, Option<&str>, Option<&str>)]) -> StepFiles {
    let held = |text: &str| HeldFile::File {
        mode: 0o644,
        contents: FileContents::Text(text.to_owned()),
    };
    let mut read = PartDifferences::default();
    for (path, then, now) in files {
        let count = |text: Option<&str>, other: Option<&str>| {
            let other: Vec<&str> = other.unwrap_or_default().lines().collect();
            let lines = text.unwrap_or_default().lines();
            lines.filter(|line| !other.contains(line)).count()
        };
        read.changes.files.push(ChangedFile {
            path: (*path).to_owned(),
            lines: Some(ChangedLines {
                added: count(*now, *then),
                removed: count(*then, *now),
            }),
        });
        read.held.push(FileDifference {
            path: (*path).to_owned(),
            now: now.map(held),
            then: then.map(held),
        });
    }
    StepFiles::of(read).expect("at least one file changed")
}
