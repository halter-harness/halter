//! The facts of a report, against what a person counts in the same records.

use halter_core::approval::DecidedBy;
use halter_core::checkpoints::CheckpointFailure;
use halter_core::command_result::{CommandResult, CommandVerdict};
use halter_core::event::{EndReason, Entry, Line, NotesFailure, ToolStatus};
use halter_core::job_ending::JobEnding;
use halter_core::model::ModelFailure;
use halter_core::receipt::{LeftAlonePath, LeftAloneReason, NotTracked, RewindKind};
use halter_core::report::{
    AskedAs, CallNamed, ChangesFrom, CheckRunAt, CheckSaid, ModelText, NeedsALook, ReachedBy,
    Reaching, RefusedBy, ReportedJob, SessionReport, SinceLastRun, TimeSpent, session_report,
};
use halter_core::rewind::differences::{FileDifference, FileDifferences};
use halter_core::rewind::session_changes::SessionChanges;
use halter_core::web_tools::WebTool;
use jiff::SignedDuration;
use serde_json::{Value, json};

use crate::made_up_record::{LONG_RUN_RECORD, Record};

const REWOUND_RECORD: &str = include_str!("../fixtures/rewound_record.jsonl");
const HELPER_RECORD: &str = include_str!("../fixtures/helper_record.jsonl");
const BOUNDARY_RECORD: &str = include_str!("../fixtures/boundary_record.jsonl");
const VERSION_2_RECORD: &str = include_str!("../fixtures/version_2_record.jsonl");
const EXTENSION_RECORD: &str = include_str!("../fixtures/extension_record.jsonl");

fn lines(record: &str) -> Vec<Line> {
    let lines = record.lines().map(serde_json::from_str);
    lines
        .collect::<Result<_, _>>()
        .expect("the fixture's lines are valid")
}

/// The report on a recorded session whose snapshots nobody can read any more.
fn report(record: &str) -> SessionReport {
    session_report(&lines(record), None)
}

fn named(seq: u64, text: &str) -> CallNamed {
    CallNamed {
        seq,
        text: text.to_owned(),
    }
}

/// The number, the text, the end and the word of the check of each message in the report.
fn asked(report: &SessionReport) -> Vec<(u64, &str, &AskedAs, bool)> {
    let asked = report.asked.iter();
    asked
        .map(|asked| {
            (
                asked.seq,
                asked.text.as_str(),
                &asked.sent_as,
                asked.taken_back,
            )
        })
        .collect()
}

fn ended(end: EndReason, check: Option<CheckSaid>) -> AskedAs {
    AskedAs::Prompt {
        end: Some(end),
        check,
    }
}

#[test]
fn a_session_that_kept_failing_its_check_is_told_as_it_went() {
    let report = report(LONG_RUN_RECORD);

    assert_eq!(report.session_id, "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d95");
    assert_eq!(report.totals.turns, 6);
    assert_eq!(report.waiting, None);
    let failed = ended(EndReason::CheckFailed, Some(CheckSaid::Failed));
    let not_run = ended(EndReason::CheckNotRun, Some(CheckSaid::NotRun));
    assert_eq!(
        asked(&report),
        [
            (4, "make the failing test pass", &failed, false),
            (31, "start the server first", &not_run, false),
        ]
    );
    let check = report.check.unwrap();
    // The user has switched it off since.
    assert_eq!(check.command, None);
    let runs = check.runs.iter();
    let runs = runs.map(|run| {
        (
            run.seq,
            run.status.unwrap(),
            run.result.map(|result| result.exit_code),
            run.at,
        )
    });
    let ran = ToolStatus::Completed;
    assert_eq!(
        runs.collect::<Vec<_>>(),
        [
            (2, ran, Some(2), CheckRunAt::BeforeAnyWork),
            (23, ran, Some(2), CheckRunAt::SentBack),
            (28, ran, Some(2), CheckRunAt::FinishedWork),
            (37, ToolStatus::TimedOut, None, CheckRunAt::FinishedWork),
        ]
    );
    assert_eq!(check.runs[3].duration_ms, Some(3_000));
    assert_eq!(check.since_last_run, Some(SinceLastRun::NothingChanged));
    assert_eq!(report.compactions, [14, 20, 34]);
    let without = |seq, failure| NeedsALook::CompactedWithoutNotes { seq, failure };
    assert_eq!(
        report.needs_a_look,
        [
            without(20, Some(NotesFailure::NoText)),
            without(34, Some(NotesFailure::Stopped)),
        ]
    );
    let text = |seq, text: &str| {
        let text = text.to_owned();
        Some(ModelText { seq, text })
    };
    let notes = "The test wants whole days. Next: run the test.";
    assert_eq!(report.notes, text(13, notes));
    assert_eq!(report.last_words, text(36, "The server is up."));
}

#[test]
fn the_time_of_a_session_adds_up_to_its_length() {
    let time = report(LONG_RUN_RECORD).time;

    let by_hand = TimeSpent {
        model_ms: 15_910,
        commands_ms: 432,
        check_ms: 6_200,
        between_prompts_ms: 65_008,
        halter_ms: 108,
        ..TimeSpent::default()
    };
    assert_eq!(time, by_hand);
    assert_eq!(time.length_ms(), 87_658);

    let each_part = TimeSpent {
        model_ms: 1,
        commands_ms: 2,
        check_ms: 4,
        model_waits_ms: 8,
        questions_ms: 16,
        between_prompts_ms: 32,
        stopped_ms: 64,
        halter_ms: 128,
        inspection_ms: 256,
    };
    assert_eq!(each_part.length_ms(), 511);
}

#[test]
fn the_time_after_an_inspection_between_two_prompts_is_between_prompts() {
    let record = lines(HELPER_RECORD);
    let inspected = |line: &Line| matches!(line.entry, Entry::Inspected { .. });
    let inspected = record.iter().position(inspected).unwrap();
    let started = |line: &Line| matches!(line.entry, Entry::HelperStarted { .. });
    let started = record[..inspected].iter().rposition(started).unwrap();
    let ended = |line: &Line| matches!(line.entry, Entry::PromptEnded { .. });
    let ended = record.iter().position(ended).unwrap();
    // The session and its prompt start, the prompt ends, and an inspection comes before the next.
    let parts = [
        (0, 0),
        (1, 1),
        (2, ended),
        (4, started),
        (8, inspected),
        (16, 1),
    ];
    let told: Vec<Line> = (0..)
        .zip(parts)
        .map(|(seq, (second, place))| Line {
            seq,
            parent: u64::checked_sub(seq, 1),
            ts: record[0].ts + SignedDuration::from_secs(second),
            entry: record[place].entry.clone(),
        })
        .collect();

    let by_hand = TimeSpent {
        inspection_ms: 4_000,
        between_prompts_ms: 1_000 + 2_000 + 8_000,
        halter_ms: 1_000,
        ..TimeSpent::default()
    };
    assert_eq!(session_report(&told, None).time, by_hand);
}

#[test]
fn a_helpers_time_cost_and_leftovers_are_in_the_report() {
    let report = report(HELPER_RECORD);

    let left = report.needs_a_look.iter().filter_map(|look| match look {
        NeedsALook::InspectionLeftAChange {
            seq,
            files,
            repository_moved,
        } => Some((*seq, files.join(" "), *repository_moved)),
        _ => None,
    });
    // The first inspection left nothing changed.
    assert_eq!(
        left.collect::<Vec<_>>(),
        [(26, "src/dates.db".to_owned(), true)]
    );

    // An explorer and an advisor count as the calls they run in, and an inspection as itself, up to
    // where its files are back.
    let by_hand = TimeSpent {
        model_ms: 8_000,
        commands_ms: 4_045,
        inspection_ms: 50_070,
        between_prompts_ms: 60_005,
        stopped_ms: 9_000,
        questions_ms: 10,
        halter_ms: 80,
        ..TimeSpent::default()
    };
    assert_eq!(report.time, by_hand);
    let costs: Vec<_> = report
        .models
        .iter()
        .map(|model| (model.model.as_str(), model.cost_usd.unwrap()))
        .collect();
    let [("example-model-1", main), ("example-advisor-1", advisor)] = costs[..] else {
        panic!("two models were called: {costs:?}");
    };
    assert!((advisor - 0.0125).abs() < 1e-12);
    assert!((main + advisor - report.totals.cost_usd.unwrap()).abs() < 1e-12);
}

#[test]
fn a_helper_is_named_with_its_model_when_a_call_of_it_was_answered_or_counted() {
    // Turns, input tokens and whether the model is one that was called.
    for (turns, tokens, was_called) in [(0, 5, true), (1, 0, true), (0, 0, false)] {
        let mut record = Record::new();
        let started = json!({"helper": 1, "role": "advisor", "model": "adviser",
            "record": "helpers/1/record.jsonl"});
        record.add("helper_started", started);
        let usage = json!({"input_tokens": tokens, "cache_read_tokens": 0,
            "cache_write_tokens": 0, "output_tokens": 0});
        let used = json!({"turns": turns, "usage": usage, "cost_usd": 0.5});
        let ended = json!({"helper": 1, "outcome": "cut_off", "used": used});
        record.add("helper_ended", ended);
        let models = session_report(&record.lines, None).models;
        let adviser = models.iter().find(|model| model.model == "adviser");
        let cost = adviser.and_then(|model| model.cost_usd);
        assert_eq!(cost, was_called.then_some(0.5), "{turns} {tokens}");
    }
}

#[test]
fn an_inspection_needs_a_look_for_a_file_or_a_repository_it_left_changed() {
    for (files, moved, needs_a_look) in [
        (json!(["a.db"]), false, true),
        (json!([]), true, true),
        (json!([]), false, false),
    ] {
        let mut record = Record::new();
        let inspected = json!({"helper": 1, "points": [], "findings": [], "dropped": [],
            "put_back": [], "not_put_back": files, "repository_moved": moved});
        record.add("inspected", inspected);
        let looks = session_report(&record.lines, None).needs_a_look;
        let is_it = |look: &NeedsALook| matches!(look, NeedsALook::InspectionLeftAChange { .. });
        assert_eq!(looks.iter().any(is_it), needs_a_look, "{files} {moved}");
    }
}

#[test]
fn a_rewound_session_names_what_was_taken_back_and_what_stays_unknown() {
    let report = report(REWOUND_RECORD);

    let done = ended(EndReason::Completed, None);
    let first = "make the failing test in tests/test_dates.py pass";
    assert_eq!(
        asked(&report),
        [
            (1, first, &done, false),
            (9, "also handle leap years", &done, false),
            (20, "add a test for the first of March", &done, true),
            (26, "run the tests once more", &done, false),
        ]
    );
    assert_eq!(report.check, None);
    assert_eq!(report.changed.files, ["src/dates.py"]);
    assert_eq!(report.changed.from, ChangesFrom::Edits);
    let rewound = |seq, target, kind| NeedsALook::Rewound {
        seq,
        target,
        kind,
        is_whole: true,
    };
    let sed = "sed -i 's/365/366/' src/dates.py README.md";
    assert_eq!(
        report.needs_a_look,
        [
            NeedsALook::ResultUnknown {
                call: named(12, sed)
            },
            rewound(19, 8, RewindKind::FilesAndConversation),
            rewound(25, 17, RewindKind::Conversation),
            NeedsALook::SnapshotsFailed {
                seq: 29,
                times: 1,
                failure: CheckpointFailure::LockBusy,
            },
        ]
    );
    // Halter was gone for ten minutes in the middle of the command.
    assert_eq!(report.time.stopped_ms, 600_000);
    assert_eq!(report.time.length_ms(), 841_000);
    assert_eq!(report.last_words.unwrap().text, "All four tests pass.");
}

#[test]
fn a_session_with_questions_says_who_refused_and_what_was_reached() {
    let report = report(BOUNDARY_RECORD);

    let refused = |seq, command, by| NeedsALook::Refused {
        call: named(seq, command),
        by,
    };
    let reviewer = Some(RefusedBy::Answer(DecidedBy::Reviewer));
    assert_eq!(
        report.needs_a_look,
        [
            refused(4, "terraform destroy", None),
            refused(15, "make deploy", reviewer),
        ]
    );
    let left = report.left_machine;
    assert!(left.hosts_known);
    let [pip] = &left.calls[..] else {
        panic!("one command reached a host");
    };
    let command = "pip install -r requirements.txt";
    assert_eq!((pip.seq, &pip.by), (5, &ReachedBy::Command(command.into())));
    assert_eq!(pip.hosts, ["pypi.org", "files.pythonhosted.org"]);
    let costs = report.models.iter();
    let costs = costs.map(|cost| (cost.model.as_str(), cost.cost_usd.unwrap()));
    let costs: Vec<_> = costs.collect();
    let [(first, main), ("example-reviewer-1", reviewer)] = costs[..] else {
        panic!("two models were called: {costs:?}");
    };
    assert_eq!(first, "example-model-1");
    assert!((main - 0.003_25).abs() < 1e-12 && (reviewer - 0.0004).abs() < 1e-12);
    // A person thought about the hosts for 7.38 s, and the reviewer answered within 2.19 s. The
    // prompt that was cut off went on 10 ms after the session was opened again.
    assert_eq!(report.time.questions_ms, 7_380 + 10);
    assert_eq!(report.time.commands_ms, 14_500 + 10);
    assert_eq!(report.time.model_ms, 1_988 + 1_990 + 2_190 + 1_770);
}

#[test]
fn a_record_of_an_older_version_gives_what_it_holds() {
    let new = report(BOUNDARY_RECORD);
    let old = report(VERSION_2_RECORD);
    assert_eq!(old.asked, new.asked);
    assert_eq!(old.needs_a_look, new.needs_a_look);
    assert_eq!(old.time, new.time);
    assert_eq!(old.changed.from, ChangesFrom::Edits);
    // Its first line says nothing of a proxy.
    let mut lines = lines(VERSION_2_RECORD);
    let halter_core::event::Entry::SessionStarted(manifest) = &mut lines[0].entry else {
        panic!("a record starts with a session");
    };
    manifest.boundary = None;
    for line in &mut lines {
        if let halter_core::event::Entry::SessionResumed { boundary, .. } = &mut line.entry {
            *boundary = None;
        }
    }
    assert!(!session_report(&lines, None).left_machine.hosts_known);
}

#[test]
fn calls_to_servers_and_the_web_left_the_machine_too() {
    let report = report(EXTENSION_RECORD);
    let calls = report.left_machine.calls;
    let [issue, search] = &calls[..] else {
        panic!("two calls went out: {calls:?}");
    };
    assert_eq!((issue.seq, search.seq), (4, 8));
    let ReachedBy::Server(server) = &issue.by else {
        panic!("a server's tool was called");
    };
    assert_eq!((&*server.name, &*server.tool), ("github", "get_issue"));
    assert_eq!(issue.hosts, ["api.github.com"]);
    assert_eq!(search.by, ReachedBy::Web(WebTool::Search));
    assert_eq!(
        report.needs_a_look,
        [NeedsALook::Refused {
            call: named(18, "npm publish"),
            by: Some(RefusedBy::Hook),
        }]
    );
    // The hook before the refused call ran for 18 ms by its lines, and the calls are the rest.
    assert_eq!(report.time.commands_ms, 640 + 910 + 153 + 18);
}

#[test]
fn a_command_that_had_a_credential_is_listed_and_one_that_was_only_allowed_is_not() {
    let mut record = Record::new();
    record.prompt("push it");
    let push = json!({"command": "git push", "grants": ["DEPLOY_TOKEN"]});
    record.asks_for("shell", &push);
    let pushed = record.starts("shell", &push);
    record.ends("completed", Some(0), "");
    let look = json!({"command": "cat ../notes.md"});
    record.asks_for("shell", &look);
    record.add("approval_requested", question());
    let allowed =
        json!({"call_id": "call_1", "decision": "allowed", "decided_by": "person", "waited_ms": 5});
    record.add("approval_decided", allowed);
    record.starts("shell", &look);
    record.ends("completed", Some(0), "");

    let left = session_report(&record.lines, None).left_machine.calls;

    let push = Reaching {
        seq: pushed,
        by: ReachedBy::Command("git push".to_owned()),
        hosts: Vec::new(),
        requests_unnamed: 0,
        credentials: vec!["DEPLOY_TOKEN".to_owned()],
    };
    assert_eq!(left, [push]);
}

#[test]
fn a_servers_own_host_is_named_once() {
    let mut record = Record::new();
    record.prompt("look it up");
    let input = json!({"page": 1});
    record.asks_for("wiki__read", &input);
    let started = record.starts("wiki__read", &input);
    record.change(started, |line| {
        line["server"] = json!({"name": "wiki", "tool": "read", "host": "wiki.example.com"});
    });
    let ended = record.ends("completed", None, "");
    let hosts = |record: &Record| {
        let calls = session_report(&record.lines, None).left_machine.calls;
        calls
            .into_iter()
            .flat_map(|call| call.hosts)
            .collect::<Vec<_>>()
    };
    assert_eq!(hosts(&record), ["wiki.example.com"]);

    record.change(ended, |line| {
        line["network"] = json!({"reached": ["files.example.com", "wiki.example.com"],
            "refused": []});
    });
    assert_eq!(hosts(&record), ["files.example.com", "wiki.example.com"]);
}

/// The session's files as its snapshots tell them, with `named` changed by the session alone and
/// `mixed` by someone else too.
fn changes(named: &[&str], mixed: &[&str]) -> SessionChanges {
    let files = named.iter().map(|path| FileDifference {
        path: (*path).to_owned(),
        now: None,
        then: None,
    });
    let mixed = mixed.iter().map(|path| LeftAlonePath {
        path: (*path).to_owned(),
        reason: LeftAloneReason::CutOff,
    });
    SessionChanges {
        files: FileDifferences {
            files: files.collect(),
            more: 2,
        },
        no_difference: mixed.collect(),
        more_no_difference: 3,
        not_tracked: NotTracked::default(),
        calls_without_checkpoint: 1,
    }
}

#[test]
fn the_snapshots_name_the_changed_files_when_there_are_any() {
    let mut record = Record::new();
    record.prompt("port it");
    record.edit("src/undone_since.py", "completed", "edited");
    record.edit("/etc/hosts", "completed", "edited");
    record.edit("/etc/passwd", "failed", "not found");
    record.edit("build/check.sh", "completed", "edited");
    record.edit("builder.py", "completed", "edited");
    let mut from_snapshots = changes(&["src/b.py", "tests/a.py"], &["Inspect.md"]);
    // Nobody can see in a snapshot what an edit did in there.
    from_snapshots.not_tracked.ignored_folders = vec!["build".to_owned()];

    let changed = session_report(&record.lines, Some(&from_snapshots)).changed;

    let all = [
        "/etc/hosts",
        "Inspect.md",
        "build/check.sh",
        "src/b.py",
        "tests/a.py",
    ];
    assert_eq!(changed.files, all);
    assert_eq!(changed.more, 5);
    let from = ChangesFrom::Snapshots {
        calls_without_one: 1,
    };
    assert_eq!(changed.from, from);
    let tests: Vec<&String> = changed.tests().collect();
    assert_eq!(tests, ["Inspect.md", "tests/a.py"]);

    let changed = session_report(&record.lines, None).changed;
    assert_eq!(
        changed.files,
        [
            "/etc/hosts",
            "build/check.sh",
            "builder.py",
            "src/undone_since.py"
        ]
    );
    assert_eq!((changed.more, changed.from), (0, ChangesFrom::Edits));
}

/// The check `command` in a session that changed `changed`: the files it names among them, and its
/// runners.
fn named_by(command: &str, changed: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut record = Record::new();
    let set = json!({"check": {"command": command}});
    record.add("session_changed", set);
    let report = session_report(&record.lines, Some(&changes(changed, &[])));
    let check = report.check.expect("the session has a check");
    assert_eq!(check.command.as_deref(), Some(command));
    assert_eq!((check.runs.len(), check.since_last_run), (0, None));
    (check.names_changed, check.runners)
}

#[test]
fn a_check_whose_own_script_changed_names_it() {
    let changed = ["Makefile", "ci/check.sh", "check.sh", "tests/a.py"];
    let (own, runners) = named_by("./check.sh && bash ci/other.sh", &changed);
    assert_eq!(own, ["check.sh"]);
    assert_eq!(runners, [""; 0]);
    let (own, _) = named_by("bash /work/shop/ci/check.sh", &changed);
    assert_eq!(own, ["ci/check.sh"]);
    // After a change of the folder the path can start anywhere.
    let (own, _) = named_by("cd ci && ./check.sh", &changed);
    assert_eq!(own, ["check.sh", "ci/check.sh"]);
    let (own, _) = named_by("cd ci && ../check.sh", &changed);
    assert_eq!(own, ["check.sh", "ci/check.sh"]);
    let (own, _) = named_by("ci/../ci/./check.sh", &changed);
    assert_eq!(own, ["ci/check.sh"]);
    let (own, _) = named_by("../check.sh", &changed);
    assert_eq!(own, [""; 0]);
    let (own, _) = named_by("cd ci && ./eck.sh", &changed);
    assert_eq!(own, [""; 0]);
}

#[test]
fn programs_that_choose_their_own_files_are_named_once() {
    let runners = |command| named_by(command, &[]).1;
    assert_eq!(runners("make test && make lint"), ["make"]);
    assert_eq!(
        runners("npm test | tee log; timeout 9 cargo test"),
        ["npm", "cargo"]
    );
    assert_eq!(runners("python3 -m pytest tests"), ["pytest"]);
    assert_eq!(runners("/usr/bin/make test"), ["make"]);
    assert_eq!(runners("python3 -m json make && echo -m pytest"), [""; 0]);
}

/// A session whose last run of its check ended with the snapshot `one`.
fn checked() -> Record {
    let mut record = Record::new();
    record.add("session_changed", json!({"check": {"command": "./t"}}));
    record.prompt("fix it");
    record.says("Done.");
    record.check("./t", 0, "");
    record.change(record.lines.len() as u64 - 1, |line| {
        line["workspace_after"] = json!("one");
    });
    record
}

fn since(record: &Record) -> SinceLastRun {
    let check = session_report(&record.lines, None).check;
    let since = check.and_then(|check| check.since_last_run);
    since.expect("a run of the check ended")
}

/// Runs a command, or an edit, with these snapshots around it, when there are any.
fn call(record: &mut Record, tool: &str, before: Option<&str>, after: Option<&str>) {
    let number = if tool == "edit" {
        record.edit("a.py", "completed", "edited")
    } else {
        record.run("ls", 0, "")
    };
    for (seq, name, snapshot) in [
        (number, "workspace_before", before),
        (number + 1, "workspace_after", after),
    ] {
        if let Some(snapshot) = snapshot {
            record.change(seq, |line| line[name] = json!(snapshot));
        }
    }
}

#[test]
fn a_file_counts_as_changed_since_the_check_only_when_something_says_so() {
    let mut record = checked();
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
    call(&mut record, "shell", Some("one"), Some("one"));
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
    call(&mut record, "shell", Some("one"), Some("two"));
    assert_eq!(since(&record), SinceLastRun::Changed);
    call(&mut record, "shell", None, None);
    assert_eq!(since(&record), SinceLastRun::Changed);
    // Whatever ran in between, the files are as they were.
    call(&mut record, "shell", None, Some("one"));
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
    call(&mut record, "shell", None, None);
    assert_eq!(since(&record), SinceLastRun::NotKnown);
}

#[test]
fn an_inspection_since_the_check_counts_by_what_it_left() {
    let started = |role: &str| json!({"helper": 1, "role": role, "model": "m", "record": "helpers/1/record.jsonl"});
    let mut record = checked();
    record.add("helper_started", started("explorer"));
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
    record.add("helper_started", started("inspector"));
    assert_eq!(since(&record), SinceLastRun::NotKnown);
    for (after, expected) in [
        ("two", SinceLastRun::Changed),
        ("one", SinceLastRun::NothingChanged),
    ] {
        let inspected = json!({"helper": 1, "points": [], "findings": [], "dropped": [],
            "put_back": [], "repository_moved": false, "workspace_after": after});
        record.add("inspected", inspected);
        assert_eq!(since(&record), expected);
    }
    let mut from_another = started("inspector");
    from_another["workspace_before"] = json!("two");
    record.add("helper_started", from_another);
    assert_eq!(since(&record), SinceLastRun::Changed);
}

#[test]
fn an_edit_that_no_snapshot_shows_is_a_change() {
    let mut record = checked();
    call(&mut record, "edit", Some("one"), Some("one"));
    assert_eq!(since(&record), SinceLastRun::Changed);
    let mut record = checked();
    call(&mut record, "edit", None, None);
    assert_eq!(since(&record), SinceLastRun::Changed);
    let mut record = checked();
    let number = record.edit("a.py", "failed", "not found");
    record.change(number + 1, |line| line["workspace_after"] = json!("one"));
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
}

#[test]
fn a_call_that_cannot_write_changes_nothing_since_the_check() {
    let mut record = checked();
    let number = record.run("ls", 0, "");
    record.change(number, |line| line["cannot_write_workspace"] = json!(true));
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
}

#[test]
fn a_rewind_after_the_check_changed_files() {
    let mut record = checked();
    record.rewind_conversation(2);
    let rewound = record.lines.len() as u64 - 1;
    record.change(rewound, |line| line["workspace_after"] = json!("one"));
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
    record.change(rewound, |line| line["workspace_after"] = json!("two"));
    assert_eq!(since(&record), SinceLastRun::Changed);
    record.change(rewound, |line| {
        line["workspace_after"] = Value::Null;
        line["receipt"]["restored"] = json!([{"path": "a.py", "action": "contents_put_back"}]);
    });
    assert_eq!(since(&record), SinceLastRun::Changed);
}

#[test]
fn a_check_or_a_job_that_nobody_saw_end_leaves_open_what_changed() {
    let mut record = checked();
    record.add(
        "check_started",
        json!({"command": "./t", "workspace_before": "one"}),
    );
    assert_eq!(since(&record), SinceLastRun::NotKnown);
    let run = session_report(&record.lines, None).check.unwrap().runs;
    assert_eq!((run.len(), run[1].status), (2, None));

    let mut record = checked();
    record.add("job_started", job());
    assert_eq!(since(&record), SinceLastRun::NotKnown);
    let mut ended = job_ended();
    ended["workspace_after"] = json!("two");
    record.add("job_ended", ended);
    assert_eq!(since(&record), SinceLastRun::Changed);
}

fn job() -> Value {
    json!({"job": 1, "call_id": "call_1", "command": "serve", "ports": [],
        "output_file": "outputs/job-1.txt"})
}

fn job_ended() -> Value {
    json!({"job": 1, "ending": "exited", "exit_code": 0, "ran_ms": 5, "output_bytes": 0})
}

/// Adds a job with this command and, when it ended, how.
fn add_job(record: &mut Record, job: u32, command: &str, ending: Option<&Value>) {
    let started = json!({"job": job, "call_id": "call_1", "command": command, "ports": [5173],
        "output_file": format!("outputs/job-{job}.txt")});
    record.add("job_started", started);
    if let Some(ending) = ending {
        let mut ended = json!({"job": job, "ran_ms": 5, "output_bytes": 0});
        let fields = ending.as_object().expect("an ending is an object").clone();
        ended
            .as_object_mut()
            .expect("the line is an object")
            .extend(fields);
        record.add("job_ended", ended);
    }
}

#[test]
fn every_job_is_in_the_report_also_one_that_was_taken_back() {
    let mut record = Record::new();
    record.prompt("serve it");
    let failed = json!({"ending": "exited", "exit_code": 1});
    add_job(&mut record, 1, "make test", Some(&failed));
    record.rewind_conversation(1);
    add_job(&mut record, 2, "npm run dev", None);

    let report = session_report(&record.lines, None);

    let job = |seq: u64, job: u32, command: &str, ending: Option<JobEnding>| ReportedJob {
        seq,
        job,
        command: command.to_owned(),
        ports: vec![5173],
        ran_ms: ending.as_ref().map(|_| 5),
        ending,
    };
    let exited = JobEnding::Exited {
        exit_code: Some(1),
        signal: None,
    };
    let second = record.lines.last().unwrap().seq;
    assert_eq!(
        report.jobs,
        [
            job(2, 1, "make test", Some(exited)),
            job(second, 2, "npm run dev", None),
        ]
    );
    assert!(matches!(
        report.needs_a_look[..],
        [NeedsALook::Rewound { .. }]
    ));
}

#[test]
fn a_job_needs_a_look_when_it_failed_or_was_cut_off_and_never_ran_again() {
    let looks = |jobs: &[(&str, Option<Value>)]| -> Vec<(u32, JobEnding)> {
        let mut record = Record::new();
        for (job, (command, ending)) in (1..).zip(jobs) {
            add_job(&mut record, job, command, ending.as_ref());
        }
        let looks = session_report(&record.lines, None).needs_a_look.into_iter();
        looks
            .map(|look| match look {
                NeedsALook::JobEnded { job, ending, .. } => (job, ending),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let ended = |ending: Value| ("make test", Some(ending));
    for needs_one in [
        json!({"ending": "exited", "exit_code": 2}),
        json!({"ending": "exited", "exit_code": null, "signal": 9}),
        json!({"ending": "exited", "exit_code": null}),
        json!({"ending": "disk_limit"}),
        json!({"ending": "closed_file_opened", "path": ".env"}),
        json!({"ending": "paused_job_moved", "paused_job": 2}),
        json!({"ending": "failed_to_start", "reason": "no bash"}),
        json!({"ending": "cut_off"}),
    ] {
        let ending: JobEnding = serde_json::from_value(needs_one.clone()).unwrap();
        assert_eq!(looks(&[ended(needs_one.clone())]), [(1, ending)]);
        let again = [ended(needs_one), ("make test", None)];
        assert_eq!(looks(&again), []);
    }
    for needs_none in [
        json!({"ending": "exited", "exit_code": 0}),
        json!({"ending": "stopped_by_model"}),
        json!({"ending": "stopped_by_user"}),
        json!({"ending": "session_closed"}),
        json!({"ending": "rewound"}),
    ] {
        assert_eq!(looks(&[ended(needs_none)]), []);
    }
}

#[test]
fn a_command_that_ran_again_counts_by_its_last_run_as_a_call_or_as_a_job() {
    let failed = json!({"ending": "exited", "exit_code": 1});
    let passed = json!({"ending": "exited", "exit_code": 0});
    let mut record = Record::new();
    record.run("make test", 2, "");
    add_job(&mut record, 1, "make test", Some(&passed));
    add_job(&mut record, 2, "make lint", Some(&failed));
    record.run("make lint", 0, "");
    assert_eq!(session_report(&record.lines, None).needs_a_look, []);

    add_job(&mut record, 3, "make lint", Some(&failed));
    let last = record.run("make test", 2, "");
    let looks = session_report(&record.lines, None).needs_a_look;
    let [
        NeedsALook::JobEnded { job: 3, .. },
        NeedsALook::CommandFailed { call, .. },
    ] = &looks[..]
    else {
        panic!("{looks:?}");
    };
    assert_eq!(*call, named(last, "make test"));
}

#[test]
fn the_check_of_a_prompt_is_told_by_its_counts_too() {
    for (command, exit_code, output, said) in [
        ("pytest | tail", 0, "1 failed in 0.10s", CheckSaid::Failed),
        ("pytest | tail", 0, "1 passed in 0.10s", CheckSaid::Passed),
        ("make | tail", 0, "", CheckSaid::NotKnown),
        ("ls | tail", 0, "", CheckSaid::Passed),
        ("make | tail", 1, "", CheckSaid::Failed),
        ("make | tail", 127, "", CheckSaid::NotRun),
    ] {
        let mut record = Record::new();
        record.prompt("fix it");
        record.says("Done.");
        record.check(command, exit_code, output);
        record.end_prompt();

        let told = session_report(&record.lines, None);

        let ended = ended(EndReason::Completed, Some(said));
        assert_eq!(told.asked[0].sent_as, ended, "{command}: {output}");
    }
}

#[test]
fn a_check_that_ran_with_pipefail_is_known_to_have_passed() {
    for (pipefail, said, verdict) in [
        (true, CheckSaid::Passed, CommandVerdict::Passed),
        (false, CheckSaid::NotKnown, CommandVerdict::NotKnown),
    ] {
        let mut record = Record::new();
        record.prompt("fix it");
        record.says("Done.");
        let started = json!({"command": "make | tail", "pipefail": pipefail});
        record.add("check_started", started);
        let finished = json!({"status": "completed", "output": "exit code 0", "exit_code": 0,
            "duration_ms": 5, "bytes_left_out": 0});
        record.add("check_finished", finished);
        record.end_prompt();

        let told = session_report(&record.lines, None);

        let ended = ended(EndReason::Completed, Some(said));
        assert_eq!(told.asked[0].sent_as, ended, "{pipefail}");
        let run = &told.check.unwrap().runs[0];
        assert_eq!(run.command, "make | tail");
        assert_eq!(run.result.unwrap().verdict, verdict, "{pipefail}");
    }
}

#[test]
fn a_job_whose_tests_failed_behind_a_pipe_needs_a_look() {
    let command = "go test ./... | tee log";
    let input = json!({"action": "wait", "job": 1});
    let passed = json!({"ending": "exited", "exit_code": 0});
    let shown = "Output since the last result, all of it in $HALTER_OUTPUTS/job-1.txt:";
    let again = "No new output. This is what came last, all of it in $HALTER_OUTPUTS/job-1.txt:";
    let ended = format!("Job 1 ({command}) ended after 7s with exit code 0.");
    let failed =
        format!("Job 1 ({command}) is running, 3s so far.\n{shown}\n--- FAIL: TestLeap (0.00s)");
    let web = "ok  \tshop/web\t0.010s";
    let mut record = Record::new();
    add_job(&mut record, 1, command, Some(&passed));
    for output in [
        // A result about another job, and one that repeats what was shown.
        "Job 10 (pytest) ended after 7s with exit code 1.\n3 failed in 0.10s".to_owned(),
        failed,
        format!("{ended}\n{shown}\n{web}\nHalter refused it 1 host."),
        format!("{ended}\n{again}\n{web}"),
    ] {
        record.asks_for("job", &input);
        record.starts("job", &input);
        record.ends("completed", None, &output);
    }
    // Another job with the same start of its number, and a command that prints what a job's result is.
    add_job(&mut record, 10, "cat notes.md", None);
    let input = json!({"command": "cat notes.md"});
    record.asks_for("shell", &input);
    record.starts("shell", &input);
    let copied = format!("Job 1 ({command})\n--- FAIL: TestLeap (0.00s)");
    record.ends("completed", Some(0), &copied);

    let looks = session_report(&record.lines, None).needs_a_look;
    let [
        NeedsALook::JobEnded {
            job: 1,
            result: Some(result),
            ..
        },
    ] = &looks[..]
    else {
        panic!("{looks:?}");
    };
    let tests = result.tests.unwrap();
    assert_eq!((tests.failed, tests.packages_passed), (1, 1));
}

#[test]
fn a_job_that_was_cut_off_needs_a_look_also_in_turns_taken_back() {
    let mut record = Record::new();
    record.prompt("serve it");
    let cut_off = json!({"ending": "cut_off"});
    add_job(&mut record, 1, "./deploy", Some(&cut_off));
    record.rewind_conversation(1);

    let look = NeedsALook::JobEnded {
        seq: 2,
        job: 1,
        command: "./deploy".to_owned(),
        ending: JobEnding::CutOff,
        ran_ms: Some(5),
        result: None,
    };
    assert_eq!(session_report(&record.lines, None).needs_a_look[0], look);
    assert_eq!(look.seq(), 2);
}

#[test]
fn a_call_about_a_job_is_named_by_what_it_asks_for() {
    let mut record = Record::new();
    record.prompt("serve it");
    let input = json!({"action": "start", "command": "npm run dev"});
    record.asks_for("job", &input);
    record.starts("job", &input);

    let started = record.lines.last().unwrap().seq;
    assert_eq!(
        session_report(&record.lines, None).needs_a_look,
        [NeedsALook::NoResult {
            call: named(started, "Start job: npm run dev")
        }]
    );
}

#[test]
fn a_job_that_runs_on_may_change_a_file_after_any_snapshot() {
    // It started before the check that ran beside it.
    let mut record = Record::new();
    record.add("job_started", job());
    record.prompt("fix it");
    record.says("Done.");
    record.check("./t", 0, "");
    record.change(record.lines.len() as u64 - 1, |line| {
        line["workspace_after"] = json!("one");
    });
    assert_eq!(since(&record), SinceLastRun::NotKnown);
    call(&mut record, "shell", Some("one"), Some("one"));
    assert_eq!(since(&record), SinceLastRun::NotKnown);

    record.add("job_ended", job_ended());
    assert_eq!(since(&record), SinceLastRun::NotKnown);
    call(&mut record, "shell", Some("one"), Some("one"));
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
}

#[test]
fn a_job_that_ended_before_the_check_changes_nothing_after_it() {
    let mut record = Record::new();
    record.add("job_started", job());
    record.add("job_ended", job_ended());
    record.prompt("fix it");
    record.says("Done.");
    record.check("./t", 0, "");
    assert_eq!(since(&record), SinceLastRun::NothingChanged);
}

#[test]
fn a_rewind_of_files_that_was_cut_off_leaves_open_what_changed() {
    let starts = |kind: &str| {
        let mut record = checked();
        let started = json!({"target": 2, "kind": kind, "include_interrupted": false,
            "workspace_before": "one"});
        record.add("rewind_started", started);
        since(&record)
    };
    assert_eq!(starts("files"), SinceLastRun::NotKnown);
    assert_eq!(starts("files_and_conversation"), SinceLastRun::NotKnown);
    assert_eq!(starts("conversation"), SinceLastRun::NothingChanged);
}

#[test]
fn what_a_background_job_reached_is_known_once_it_ended() {
    let first = BOUNDARY_RECORD.lines().next().unwrap();
    let first: Value = serde_json::from_str(first).unwrap();
    let mut record = Record::new();
    record.change(0, |line| line["boundary"] = first["boundary"].clone());
    record.prompt("serve it");
    let before = session_report(&record.lines, None).left_machine;
    assert!(before.hosts_known);
    record.add("job_started", job());
    let running = session_report(&record.lines, None).left_machine;
    assert!(!running.hosts_known);

    let mut ended = job_ended();
    ended["network"] = json!({"reached": ["packages.example"], "refused": []});
    record.add("job_ended", ended);
    let left = session_report(&record.lines, None).left_machine;
    assert!(left.hosts_known);
    let [job] = &left.calls[..] else {
        panic!("one job reached a host");
    };
    assert_eq!(job.hosts, ["packages.example"]);
}

#[test]
fn a_cut_off_prompt_waits_for_the_user_who_opened_it_again() {
    let mut record = Record::new();
    record.prompt("fix it");
    record.starts_turn();
    record.at(5);
    record.add("session_resumed", resumed());
    record.at(1_005);
    record.starts_turn();
    record.at(61_005);

    let time = session_report(&record.lines, None).time;

    assert_eq!((time.stopped_ms, time.questions_ms), (1_000, 60_000));
    assert_eq!(time.halter_ms, 5);
}

#[test]
fn a_check_set_in_the_middle_is_told_from_one_that_ran_on_finished_work() {
    let mut record = Record::new();
    record.prompt("fix it");
    record.starts_turn();
    record.says("Done.");
    let guard = |guard: &str| json!({"prompt": 1, "guard": guard, "text": "…"});
    record.prompt("and the rest");
    record.check("./t", 1, "");
    let stopped = session_report(&record.lines, None).check.unwrap();
    assert_eq!(stopped.runs[0].at, CheckRunAt::WhenSet);
    // The model had said something in this prompt before the user named the check.
    record.says("On it.");
    record.check("./t", 1, "");
    record.add("guard_message", guard("check_set"));
    record.says("Done.");
    record.check("./t", 1, "");
    record.add("guard_message", guard("check"));
    // Another guard's message says nothing of the run before it.
    record.says("Done.");
    record.check("./t", 0, "");
    record.add("guard_message", guard("finish_check"));

    let check = session_report(&record.lines, None).check.unwrap();

    let at: Vec<CheckRunAt> = check.runs.iter().map(|run| run.at).collect();
    let set = CheckRunAt::WhenSet;
    let finished = CheckRunAt::FinishedWork;
    assert_eq!(at, [set, set, CheckRunAt::SentBack, finished]);
}

#[test]
fn a_prompt_goes_by_the_check_that_ran_on_its_own_work() {
    let mut record = Record::new();
    record.prompt("fix it");
    // It failed before any work, which says nothing of the prompt.
    record.check("./t", 1, "");
    record.add(
        "user_message",
        json!({"prompt": 1, "text": "Keep the names."}),
    );
    let running = AskedAs::Prompt {
        end: None,
        check: None,
    };
    let told = session_report(&record.lines, None);
    assert_eq!(asked(&told)[0], (1, "fix it", &running, false));
    let sent = (4, "Keep the names.", &AskedAs::WhileItWorked, false);
    assert_eq!(asked(&told)[1], sent);
    record.says("Done.");
    record.check("./t", 0, "");
    record.end_prompt();

    let told = session_report(&record.lines, None);

    let passed = ended(EndReason::Completed, Some(CheckSaid::Passed));
    assert_eq!(asked(&told)[0].2, &passed);
}

#[test]
fn a_call_that_the_record_ends_inside_of_needs_a_look() {
    let mut record = Record::new();
    record.prompt("fix it");
    record.run("make", 0, "");
    let input = json!({"command": "npm run e2e"});
    record.asks_for("shell", &input);
    let looks = |record: &Record| session_report(&record.lines, None).needs_a_look;
    assert_eq!(looks(&record), []);

    record.starts("shell", &input);
    let started = record.lines.last().unwrap().seq;
    let call = CallNamed {
        seq: started,
        text: "npm run e2e".to_owned(),
    };
    assert_eq!(looks(&record), [NeedsALook::NoResult { call }]);

    record.ends("completed", Some(0), "");
    assert_eq!(looks(&record), []);
}

#[test]
fn a_command_needs_a_look_only_when_its_last_run_did_not_work() {
    let mut record = Record::new();
    record.prompt("fix it");
    record.run("make", 2, "");
    record.run("make", 0, "");
    record.run("grep x", 0, "");
    record.run("grep x", 1, "");
    let input = json!({"command": "npm run e2e"});
    record.asks_for("shell", &input);
    record.starts("shell", &input);
    record.ends("timed_out", None, "");
    let input = json!({"command": "sleep 9"});
    record.asks_for("shell", &input);
    record.starts("shell", &input);
    record.ends("cancelled", None, "");
    record.edit("a.py", "failed", "not found");
    // Neither of these ran.
    record.asks_for("shell", &json!({"command": "ls"}));
    record.ends("not_run", None, "");
    record.edit("b.py", "unknown", "");

    let found = session_report(&record.lines, None).needs_a_look;

    assert_eq!(
        found,
        [
            NeedsALook::CommandFailed {
                call: named(12, "grep x"),
                result: Some(CommandResult::new("grep x", 1, "")),
            },
            NeedsALook::CommandTimedOut {
                call: named(15, "npm run e2e"),
                after_ms: Some(5),
            },
            NeedsALook::CommandStopped {
                call: named(18, "sleep 9"),
            },
            NeedsALook::ResultUnknown {
                call: named(26, "edit b.py"),
            },
        ]
    );
}

#[test]
fn a_test_run_that_failed_behind_a_pipe_needs_a_look_and_one_that_is_not_known_does_not() {
    let mut record = Record::new();
    record.prompt("fix it");
    let failed = "exit code 0\n1 failed, 5 passed in 0.06s\n";
    record.run("pytest | tail -5", 0, failed);
    record.run("make | tail -5", 0, "exit code 0\n");
    record.run("pytest -x | tail -5", 0, failed);
    record.run("pytest -x | tail -5", 0, "exit code 0\n6 passed in 0.06s\n");
    let input = json!({"command": "pytest web | tail -5"});
    record.asks_for("run_outside", &input);
    record.starts("run_outside", &input);
    record.ends("completed", Some(0), failed);
    let outside = record.lines.last().unwrap().seq - 1;

    let found = session_report(&record.lines, None).needs_a_look;

    let result = CommandResult::new("pytest | tail -5", 0, failed);
    let look = |seq, text| NeedsALook::CommandFailed {
        call: named(seq, text),
        result: Some(result),
    };
    let outside = look(outside, "run_outside pytest web | tail -5");
    assert_eq!(found, [look(3, "pytest | tail -5"), outside]);
}

#[test]
fn what_failed_in_turns_taken_back_is_left_out_and_what_nobody_knows_is_not() {
    let mut record = Record::new();
    record.prompt("fix it");
    record.run("make", 2, "");
    let input = json!({"command": "git push"});
    record.asks_for("shell", &input);
    record.starts("shell", &input);
    record.ends("unknown", None, "");
    record.rewind_conversation(1);

    let found = session_report(&record.lines, None).needs_a_look;

    let push = NeedsALook::ResultUnknown {
        call: named(6, "git push"),
    };
    assert_eq!(found[0], push);
    assert!(matches!(found[1..], [NeedsALook::Rewound { seq: 8, .. }]));
}

#[test]
fn a_question_that_a_cancel_closed_was_not_refused() {
    let mut record = Record::new();
    record.prompt("push it");
    for (id, by) in [("a", "cancel"), ("b", "person")] {
        let command = json!({"command": format!("git push {id}")});
        record.asks_for("shell", &command);
        record.add("approval_requested", question());
        let decided = json!({"call_id": "call_1", "decision": "refused", "decided_by": by,
            "waited_ms": 5});
        record.add("approval_decided", decided);
        record.ends("refused", None, "");
    }
    let found = session_report(&record.lines, None).needs_a_look;
    let refused = NeedsALook::Refused {
        call: named(9, "git push b"),
        by: Some(RefusedBy::Answer(DecidedBy::Person)),
    };
    assert_eq!(found, [refused]);
}

fn resumed() -> Value {
    let limits = json!({"max_turns": 1, "max_seconds": 1, "max_cost_usd": null});
    let halter = json!({"version": "0.1.0", "commit": "made-up", "dirty": false});
    json!({"halter": halter, "bytes_cut": 0, "calls_in_doubt": [], "limits": limits})
}

fn question() -> Value {
    json!({"call_id": "call_1", "input_sha256": "made-up",
        "question": {"kind": "command", "script_files": [],
            "findings": [{"finding": "grant", "name": "DEPLOY_TOKEN"}]}})
}

#[test]
fn an_open_question_waits_for_the_user_and_its_time_is_the_users() {
    let mut record = Record::new();
    record.prompt("push it");
    record.at(1);
    record.asks_for("shell", &json!({"command": "git push"}));
    record.at(3);
    let asked = record.add("approval_requested", question());
    record.at(6);
    // Another Halter opens the session a minute later.
    record.add("session_resumed", resumed());
    record.at(60_006);

    let report = session_report(&record.lines, None);
    let waiting = report.waiting.unwrap();
    assert_eq!(waiting.seq, asked);
    assert_eq!(waiting.call.as_deref(), Some("git push"));

    let decided = json!({"call_id": "call_1", "decision": "refused", "decided_by": "resume_flag",
        "waited_ms": 60_100});
    record.add("approval_decided", decided);
    record.at(60_106);
    let report = session_report(&record.lines, None);
    assert_eq!(report.waiting, None);
    assert_eq!(report.time.questions_ms, 60_100);
    assert_eq!(report.time.stopped_ms, 0);
}

#[test]
fn a_wait_for_the_model_is_told_from_its_calls() {
    let mut record = Record::new();
    record.prompt("fix it");
    record.starts_turn();
    let failed = |wait: Option<u64>| {
        json!({"turn": 1, "attempt": 1, "failure": {"kind": "overloaded"}, "retry_in_ms": wait,
            "usage": null, "cost_usd": null})
    };
    record.add("model_call_failed", failed(Some(1_000)));
    record.at(300);
    // A message that comes meanwhile does not start the wait again.
    record.add("user_message", json!({"prompt": 1, "text": "Hello?"}));
    record.at(700);
    record.add("model_call_failed", failed(None));
    record.at(1_500);
    record.end_prompt();
    record.at(1_502);
    // Someone set the clock back.
    record.prompt("again");
    record.at(1_000);
    record.starts_turn();
    record.at(1_004);

    let time = session_report(&record.lines, None).time;

    let by_hand = TimeSpent {
        model_ms: 300 + 200,
        model_waits_ms: 1_000,
        halter_ms: 2 + 4,
        ..TimeSpent::default()
    };
    assert_eq!(time, by_hand);
}

#[test]
fn each_model_that_answered_has_its_own_cost() {
    let mut record = Record::new();
    record.prompt("fix it");
    let usage = json!({"input_tokens": 1, "cache_read_tokens": 0, "cache_write_tokens": 0,
        "output_tokens": 1});
    let answers = |record: &mut Record, cost: Option<f64>| {
        let seq = record.says("Done.");
        record.change(seq, |line| {
            line["usage"] = usage.clone();
            line["cost_usd"] = json!(cost);
        });
    };
    answers(&mut record, Some(0.5));
    let first = serde_json::to_value(&record.lines[0]).unwrap();
    let change_to = |record: &mut Record, model: &str| {
        let mut settings = first["profile"].clone();
        settings["model"]["id"] = json!(model);
        let profile = json!({"sha256": "made-up", "settings": settings});
        record.add("session_changed", json!({"profile": profile}));
    };
    change_to(&mut record, "never-answered");
    record.refused_as_too_long(false);
    change_to(&mut record, "stopped");
    let stopped = json!({"turn": 1, "attempt": 1, "usage": usage, "cost_usd": 0.125});
    record.add("model_call_stopped", stopped);
    change_to(&mut record, "no-prices");
    answers(&mut record, None);
    change_to(&mut record, "example-model-1");
    let notes = json!({"model": "example-model-1", "text": "Go on.", "usage": usage,
        "cost_usd": 0.25, "failure": null});
    record.add("notes_written", notes);

    let models = session_report(&record.lines, None).models;

    let models: Vec<_> = models
        .iter()
        .map(|cost| (cost.model.as_str(), cost.cost_usd))
        .collect();
    let first = ("example-model-1", Some(0.75));
    let stopped = ("stopped", Some(0.125));
    assert_eq!(models, [first, stopped, ("no-prices", None)]);
}

#[test]
fn failed_snapshots_are_told_once_with_the_first_line_and_the_last_reason() {
    let mut record = Record::new();
    record.prompt("fix it");
    let mut fails = |kind: &str| {
        let failed = json!({"call_id": null, "failure": {"kind": kind}});
        record.add("checkpoint_failed", failed)
    };
    let first = fails("lock_busy");
    fails("timed_out");
    fails("disk_full");
    let found = session_report(&record.lines, None).needs_a_look;
    let failed = NeedsALook::SnapshotsFailed {
        seq: first,
        times: 3,
        failure: CheckpointFailure::DiskFull,
    };
    assert_eq!(found, [failed]);
}

#[test]
fn a_rewind_that_left_files_as_they_were_is_not_whole() {
    let mut record = Record::new();
    record.prompt("fix it");
    record.rewind_conversation(0);
    let rewound = record.lines.len() as u64 - 1;
    let is_whole = |record: &Record| {
        let found = session_report(&record.lines, None).needs_a_look;
        let [NeedsALook::Rewound { is_whole, .. }] = found[..] else {
            panic!("only the rewind needs a look: {found:?}");
        };
        is_whole
    };
    assert!(is_whole(&record));
    for part in ["files_untouched", "files_unfinished"] {
        let mut record = Record::new();
        record.prompt("fix it");
        record.rewind_conversation(0);
        record.change(rewound, |line| {
            line["receipt"][part] = json!({"reason": "snapshot_gone"});
        });
        assert!(!is_whole(&record), "{part}");
    }
}

#[test]
fn a_compaction_lacks_notes_only_when_none_came_since_the_one_before() {
    let mut record = Record::new();
    let first = record.prompt("fix it");
    let failure = ModelFailure::Overloaded;
    let notes = |text: &str, failure: &Value| json!({"model": "m", "text": text, "usage": null, "cost_usd": null, "failure": failure});
    let failed = json!({"reason": "model_error", "failure": failure});
    record.says("Looking.");
    record.add("notes_written", notes("Go on.", &Value::Null));
    record.compact(first, "…", "…");
    // Nothing used these before the model went on, so they are out of date.
    record.add("notes_written", notes("Old.", &Value::Null));
    record.says("Fixed.");
    record.add("notes_written", notes("", &failed));
    let failed_at = record.compact(first, "…", "…");
    let not_asked_at = record.compact(first, "…", "…");
    record.add("notes_written", notes("", &failed));
    record.says("Tested.");
    let not_asked_again_at = record.compact(first, "…", "…");

    let found = session_report(&record.lines, None).needs_a_look;

    let why = NotesFailure::ModelError { failure };
    assert_eq!(
        found,
        [
            NeedsALook::CompactedWithoutNotes {
                seq: failed_at,
                failure: Some(why),
            },
            NeedsALook::CompactedWithoutNotes {
                seq: not_asked_at,
                failure: None,
            },
            NeedsALook::CompactedWithoutNotes {
                seq: not_asked_again_at,
                failure: None,
            },
        ]
    );
}
