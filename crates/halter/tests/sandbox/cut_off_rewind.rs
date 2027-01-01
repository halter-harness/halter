//! Rewinds a session that was killed while a command ran, with real snapshots and real files.

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::sorting::SnapshotLimits;
use halter_core::clock::ManualClock;
use halter_core::event::{Entry, ToolStatus};
use halter_core::gate_environment::GateEnvironment;
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::person_at::PersonAt;
use halter_core::policy::CheckpointSettings;
use halter_core::policy::Policy;
use halter_core::receipt::{Receipt, RestoreAction, RewindKind};
use halter_core::record::{Record, read_lines};
use halter_core::resume::{ResumeSetup, StoppedSession, rewind};
use halter_core::rewind::RewindTo;
use halter_core::rewind_plan::Include;
use halter_core::sandbox::file_rules::{SessionPaths, WorkspaceAccess};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::failed_snapshot::{TOKEN, failing_store, failures, hidden_failure};
use crate::host_question::program;
use crate::store::{both_places, halter};
use crate::support::{Scratch, within_3_seconds};

/// A made-up record, with its session's id and the workspace it names.
const RECORD: &str = include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl");
const ID: &str = "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90";
const ITS_WORKSPACE: &str = "/home/dev/dates";

/// How long after a process takes a session on a command left running has ended for certain.
const UNTIL_GONE: Duration = Duration::from_secs(3);

/// How long a rewind may take before the test counts it as hung. It starts dozens of Gits, which take
/// about a second on their own and have taken over 3 on a busy Intel Mac.
const HUNG_AFTER: Duration = Duration::from_secs(20);

fn sessions(scratch: &Scratch) -> PathBuf {
    scratch.path("home/.halter/sessions")
}

/// Writes the record of a session whose first prompt asked for one command, up to the line that
/// says the command started, just after the snapshot `before`.
fn stop_during_the_command(scratch: &Scratch, before: String) {
    let folder = sessions(scratch).join(ID);
    fs::create_dir_all(&folder).expect("the scratch folder is writable");
    let lines: Vec<&str> = RECORD.lines().collect();
    let workspace = scratch.path("work").display().to_string();
    let mut first: Value = serde_json::from_str(&lines[0].replace(ITS_WORKSPACE, &workspace))
        .expect("the line is JSON");
    first["boundary"] = json!({
        "sandbox": "os", "sandbox_tool": null, "writable": [], "protected": [], "hidden": [],
        "allowed_hosts": [], "loopback": false, "rules": [], "policy_files": [],
        "environment": {"passed": [], "held_back": [], "granted": ["CI_TOKEN"]},
    });
    let first = first.to_string();
    // The reply of the second prompt asks for a command, and stands in for the first one's.
    let mut reply: Value = serde_json::from_str(lines[11]).expect("the line is JSON");
    reply["seq"] = json!(3);
    reply["parent"] = json!(2);
    let text = [&first, lines[1], lines[2], &reply.to_string()].map(|line| format!("{line}\n"));
    fs::write(folder.join("record.jsonl"), text.concat()).expect("the scratch folder is writable");
    let mut record = Record::open(&sessions(scratch), ID)
        .expect("the record reads")
        .record;
    let started = Entry::ToolCallStarted {
        call_id: "call_1".to_owned(),
        name: "shell".to_owned(),
        input: Box::new(reply["blocks"][0]["input"].clone()),
        before_sha256: None,
        after_sha256: None,
        workspace_before: Some(before),
        server: None,
        cannot_write_workspace: false,
        settled_by: None,
    };
    let at = "2027-01-12T09:00:56Z".parse().expect("the time is valid");
    record
        .append(at, started)
        .expect("the scratch folder is writable");
}

/// The session's sandbox in a process that was not granted again what it was at its start, `TOKEN`.
pub(crate) fn sandbox(scratch: &Scratch) -> SessionSandbox {
    let halter_home = scratch.path("home/.halter");
    let (temp, cache) = (halter_home.join("temp"), halter_home.join("cache"));
    for folder in [&temp, &cache] {
        fs::create_dir_all(folder).expect("the scratch folder is writable");
    }
    let paths = SessionPaths {
        pages: None,
        workspace: scratch.path("work"),
        temp,
        cache,
        home: scratch.path("home"),
        outputs: sessions(scratch).join(ID).join("outputs"),
        skills: None,
        sessions: sessions(scratch),
        profile: halter_home.join("profile.toml"),
        halter_home,
    };
    let environment = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
    let access = WorkspaceAccess::Writable;
    SessionSandbox::new(program(), &paths, &Policy::default(), &[], [], access)
        .expect("the sandbox sets up")
        .hiding(&["CI_TOKEN".to_owned()], environment)
}

/// Rewinds the session to before its prompt and returns the receipt.
async fn rewound(
    scratch: &Scratch,
    store: CheckpointStore,
    clock: &ManualClock,
    kind: RewindKind,
) -> Receipt {
    let setup = ResumeSetup {
        refuses_unreadable: false,
        limits: Limits {
            max_turns: 0,
            max_seconds: 0,
            max_cost_usd: None,
            wait_for_model_minutes: 0,
        },
        halter: BuildInfo {
            version: "0.1.0".to_owned(),
            commit: "2".repeat(40),
            dirty: false,
        },
        clock: clock.clone(),
        policy: Policy::default(),
        when_asked: WhenAsked::Refuse,
        environment_names: Vec::new(),
        gate_environment: GateEnvironment::default(),
        os_sandbox: Some(sandbox(scratch)),
        checkpoints: CheckpointSetup::On(Box::new(store)),
        skills: None,
        person: PersonAt::Terminal,
        decision: None,
        check: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
    };
    let to = RewindTo {
        target: 0,
        kind,
        include: Include {
            interrupted: true,
            job_changes: false,
        },
    };
    let stopped = StoppedSession::open(&sessions(scratch), ID).expect("the session opens");
    let wait = clock.advance_through_sleep(UNTIL_GONE);
    let both = async { tokio::join!(Box::pin(rewind(stopped, setup, to)), wait).0 };
    let line = tokio::time::timeout(HUNG_AFTER, both)
        .await
        .expect("the rewind should not hang")
        .expect("the record is writable")
        .expect("the line before the prompt is a place to go back to");
    let Entry::Rewound { receipt, .. } = line.entry else {
        panic!("a rewind returns its line: {:?}", line.entry);
    };
    *receipt
}

#[tokio::test]
async fn a_rewind_puts_back_what_a_cut_off_command_changed_when_it_is_asked_to() {
    let scratch = Scratch::new();
    let write = |name: &str, contents: &str| {
        fs::write(scratch.path("work").join(name), contents).expect("the workspace is writable");
    };
    write("kept.txt", "one");
    let [jobs, _] = both_places(&scratch, &find_git().expect("git is installed"), halter());
    let clock = ManualClock::new("2027-01-12T10:00:00Z".parse().expect("the time is valid"));
    let settings = CheckpointSettings::default();
    let store = CheckpointStore::open(
        jobs.clone(),
        "work-1".to_owned(),
        "program-1".to_owned(),
        &settings,
        &clock,
    );
    let store = within_3_seconds(store).await.expect("the store opens");
    let limits = SnapshotLimits::DEFAULT;
    let mut progress = |_| ();
    let before = jobs.snapshot(ID, &limits, &clock, &mut progress);
    let before = within_3_seconds(before)
        .await
        .expect("the snapshot is taken");
    stop_during_the_command(&scratch, before);
    write("kept.txt", "two");
    write("made.txt", "new");
    write(&format!("token {TOKEN}"), "held");

    let receipt = rewound(&scratch, store, &clock, RewindKind::FilesAndConversation).await;

    let restored: Vec<_> = receipt
        .restored
        .iter()
        .map(|path| (path.path.as_str(), path.action))
        .collect();
    assert_eq!(
        restored,
        [
            ("kept.txt", RestoreAction::ContentsPutBack),
            ("made.txt", RestoreAction::Removed),
            ("token [CI_TOKEN]", RestoreAction::Removed),
        ]
    );
    assert_eq!(receipt.left_alone, []);
    let kept = fs::read_to_string(scratch.path("work/kept.txt")).expect("the file is there");
    assert_eq!(kept, "one");
    assert!(!scratch.path("work/made.txt").exists());
    let named = scratch.path("work").join(format!("token {TOKEN}"));
    assert!(!named.exists());
    let lines = read_lines(&sessions(&scratch), ID).expect("the record reads");
    let closed = lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallFinished {
            status,
            output,
            closed_late,
            ..
        } => Some((*status, output.clone(), *closed_late)),
        _ => None,
    });
    let (status, output, closed_late) = closed.expect("the command that was cut off is closed");
    assert!(closed_late && status == ToolStatus::Unknown);
    let changed = "between its start and now: \"kept.txt\" (changed), \"made.txt\" (created), \
                   \"token [CI_TOKEN]\" (created).";
    assert!(output.contains(changed), "{output}");
}

#[tokio::test]
async fn a_credential_in_what_git_says_when_a_cut_off_command_is_closed_is_hidden() {
    let scratch = Scratch::new();
    let store = failing_store(&scratch.path("home"), scratch.path("work")).await;
    let clock = ManualClock::new("2027-01-12T10:00:00Z".parse().expect("the time is valid"));
    stop_during_the_command(&scratch, "1".repeat(40));

    rewound(&scratch, store, &clock, RewindKind::Conversation).await;

    let lines = read_lines(&sessions(&scratch), ID).expect("the record reads");
    assert_eq!(failures(lines), [hidden_failure(), hidden_failure()]);
}
