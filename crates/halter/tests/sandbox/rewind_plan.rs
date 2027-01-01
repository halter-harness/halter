//! Plans a rewind from real snapshots and the records of two sessions.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::SystemTime;

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::sorting::SnapshotLimits;
use halter_core::checkpoint_store::store_jobs::StoreJobs;
use halter_core::event::{Entry, Line, ToolStatus};
use halter_core::job_ending::JobEnding;
use halter_core::receipt::{FilesUntouched, LeftAloneReason, NotTracked, RestoreAction};
use halter_core::record::{Record, read_lines};
use halter_core::rewind_plan::other_calls::{OtherCall, calls_of_other_sessions};
use halter_core::rewind_plan::{Include, RewindPlan, RewindRequest, plan_rewind};
use halter_core::workspace_path::WorkspacePath;
use jiff::Timestamp;

use crate::store::{both_places, halter};
use crate::support::{Scratch, clock, within_3_seconds};

/// The first line of a made-up record, with the session's id and the workspace it names.
const RECORD: &str = include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl");
const ITS_ID: &str = "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90";
const ITS_WORKSPACE: &str = "/home/dev/dates";

pub(crate) fn at(second: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + second).expect("the time is in range")
}

pub(crate) fn sessions(scratch: &Scratch) -> PathBuf {
    scratch.path("home/.halter/sessions")
}

/// A new session `id` that works in the folder `work` of the scratch folder.
pub(crate) fn session(scratch: &Scratch, id: &str, work: &str) -> Record {
    let folder = sessions(scratch).join(id);
    fs::create_dir_all(&folder).expect("the scratch folder is writable");
    let first = RECORD.lines().next().expect("the record has a line");
    let workspace = scratch.path(work).display().to_string();
    let first = first.replace(ITS_ID, id).replace(ITS_WORKSPACE, &workspace);
    fs::write(folder.join("record.jsonl"), first + "\n").expect("the scratch folder is writable");
    let opened = Record::open(&sessions(scratch), id).expect("the record reads");
    opened.record
}

pub(crate) fn begin(record: &mut Record, second: i64, before: &str) {
    let started = Entry::ToolCallStarted {
        call_id: "call".to_owned(),
        name: "shell".to_owned(),
        input: Box::new(serde_json::json!({})),
        before_sha256: None,
        after_sha256: None,
        workspace_before: Some(before.to_owned()),
        server: None,
        cannot_write_workspace: false,
        settled_by: None,
    };
    let written = record.append(at(second), started);
    written.expect("the scratch folder is writable");
}

pub(crate) fn end(record: &mut Record, second: i64, after: &str) {
    let finished = Entry::ToolCallFinished {
        page: None,
        call_id: "call".to_owned(),
        status: ToolStatus::Completed,
        output: String::new(),
        exit_code: Some(0),
        duration_ms: Some(1),
        bytes_left_out: 0,
        output_file: None,
        network: None,
        workspace_after: Some(after.to_owned()),
        closed_late: false,
        outside_text: false,
        addresses: Vec::new(),
        pictures: Vec::new(),
    };
    let written = record.append(at(second), finished);
    written.expect("the scratch folder is writable");
}

async fn snapshot(jobs: &StoreJobs, session: &str) -> String {
    let limits = SnapshotLimits {
        file_bytes: 1_000,
        ..SnapshotLimits::DEFAULT
    };
    let taken = within_3_seconds(jobs.snapshot(session, &limits, &clock(), &mut |_| ())).await;
    taken.expect("the snapshot is taken")
}

pub(crate) async fn plan(
    jobs: &StoreJobs,
    lines: &[Line],
    now: &str,
    others: &[OtherCall],
) -> Result<RewindPlan, FilesUntouched> {
    let request = RewindRequest {
        lines,
        target: 0,
        now,
        include: Include::default(),
    };
    within_3_seconds(plan_rewind(&request, others, jobs, &clock())).await
}

#[tokio::test]
async fn a_rewind_is_planned_from_the_store_and_every_sessions_record() {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    let write = |name: &str, contents: &str| fs::write(work.join(name), contents).unwrap();
    // Not a repository, so its ignore file counts and there is nothing to say about one.
    fs::remove_dir_all(work.join(".git")).unwrap();
    write(".gitignore", "build/\n");
    write("a.txt", "a");
    write("large.bin", &"x".repeat(2_000));
    write("\u{e9}-kept", "k");
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();

    let mut own = session(&scratch, "own", "work");
    let mut other = session(&scratch, "other", "work");
    let first = snapshot(&jobs, "own").await;
    begin(&mut own, 10, &first);
    write("a.txt", "changed");
    write("large.bin", &"x".repeat(3_000));
    fs::create_dir_all(work.join("build")).unwrap();
    fs::create_dir_all(work.join("new/deep")).unwrap();
    write("build/out", "o");
    write("new/deep/file", "n");
    write("\u{e9}-new", "n");
    write("\u{e9}-too", "n");
    let for_other = snapshot(&jobs, "other").await;
    begin(&mut other, 11, &for_other);
    write("theirs.txt", "t");
    let second = snapshot(&jobs, "own").await;
    end(&mut own, 12, &second);
    let lines = read_lines(&sessions(&scratch), "own").unwrap();

    let others = |since: i64| {
        let now = (&*second, at(20));
        calls_of_other_sessions(&sessions(&scratch), &work, "own", at(since), now).unwrap()
    };
    let planned = plan(&jobs, &lines, &second, &others(0)).await.unwrap();
    let restored: Vec<_> = planned
        .restore
        .iter()
        .map(|path| (path.path.to_string(), path.put_back().action))
        .collect();
    assert_eq!(
        restored,
        [
            ("a.txt".to_owned(), RestoreAction::ContentsPutBack),
            ("new/deep/file".to_owned(), RestoreAction::Removed),
            ("\u{e9}-new".to_owned(), RestoreAction::Removed),
            ("\u{e9}-too".to_owned(), RestoreAction::Removed),
        ]
    );
    // Halter can't tell which names with an accent a disk takes for one, so the restore looks at
    // each of them that has to stay.
    let stays: Vec<Vec<_>> = planned
        .restore
        .iter()
        .map(|path| path.stays.iter().map(ToString::to_string).collect())
        .collect();
    let kept = vec!["\u{e9}-kept".to_owned()];
    assert_eq!(stays, [vec![], vec![], kept.clone(), kept]);
    let folders: Vec<_> = planned
        .emptied_folders
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(folders, ["new/deep", "new"]);
    let [(theirs, reason)] = &planned.left_alone[..] else {
        panic!("one path is left alone: {:?}", planned.left_alone);
    };
    assert_eq!(theirs.to_string(), "theirs.txt");
    let session_id = "other".to_owned();
    assert_eq!(reason, &LeftAloneReason::OtherSession { session_id });
    assert_eq!(
        planned.not_tracked,
        NotTracked {
            ignored_folders: vec!["build".to_owned()],
            changed_large_files: vec!["large.bin".to_owned()],
            ..NotTracked::default()
        }
    );
    assert_eq!(planned.repository, None);

    // Nothing is planned from a store that lost a snapshot or can't be read.
    let gone = "0".repeat(40);
    let lost = plan(&jobs, &lines, &gone, &[]).await;
    assert_eq!(lost, Err(FilesUntouched::SnapshotGone));
    let [_, broken] = both_places(&scratch, &find_git().unwrap(), &scratch.path("no-halter"));
    let failed = plan(&broken, &lines, &second, &[]).await;
    assert!(
        matches!(failed, Err(FilesUntouched::StoreFailed { .. })),
        "{failed:?}"
    );
}

#[tokio::test]
async fn another_sessions_lost_snapshot_leaves_only_what_was_beside_it_alone() {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();
    let mut own = session(&scratch, "own", "work");
    let mut other = session(&scratch, "other", "work");
    for (second, name) in [(10, "beside"), (20, "apart")] {
        begin(&mut own, second, &snapshot(&jobs, "own").await);
        fs::write(work.join(name), "new").unwrap();
        end(&mut own, second + 5, &snapshot(&jobs, "own").await);
    }
    begin(&mut other, 11, &"0".repeat(40));
    end(&mut other, 12, &"1".repeat(40));
    let lines = read_lines(&sessions(&scratch), "own").unwrap();
    let now = snapshot(&jobs, "own").await;

    let others =
        calls_of_other_sessions(&sessions(&scratch), &work, "own", at(0), (&now, at(30))).unwrap();
    let planned = plan(&jobs, &lines, &now, &others).await.unwrap();

    let restored: Vec<_> = planned.restore.iter().map(|path| &path.path).collect();
    let left_alone: Vec<_> = planned.left_alone.iter().map(|(path, _)| path).collect();
    assert_eq!(restored, [&WorkspacePath::new("apart").unwrap()]);
    assert_eq!(left_alone, [&WorkspacePath::new("beside").unwrap()]);
}

fn start_job(record: &mut Record, second: i64, before: &str) {
    let started = Entry::JobStarted {
        job: 1,
        call_id: "call".to_owned(),
        command: "npm run dev".to_owned(),
        ports: Vec::new(),
        output_file: "outputs/job-1.txt".to_owned(),
        workspace_before: Some(before.to_owned()),
    };
    let written = record.append(at(second), started);
    written.expect("the scratch folder is writable");
}

fn end_job(record: &mut Record, second: i64, ending: JobEnding, after: &str) {
    let ended = Entry::JobEnded {
        job: 1,
        ending,
        ran_ms: None,
        output_bytes: None,
        network: None,
        workspace_after: Some(after.to_owned()),
    };
    let written = record.append(at(second), ended);
    written.expect("the scratch folder is writable");
}

#[tokio::test]
async fn what_changed_while_a_job_of_another_session_ran_is_left_alone() {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();
    let mut own = session(&scratch, "own", "work");
    // One job ended, one still runs, one died with Halter and one was found cut off later.
    let [mut ended, mut running, mut died, mut found] =
        ["ended", "running", "died", "found"].map(|id| session(&scratch, id, "work"));
    let mut snapshots = vec![snapshot(&jobs, "own").await];
    for (second, name) in [(10, "a"), (20, "b"), (30, "c"), (40, "d"), (50, "e")] {
        begin(&mut own, second, snapshots.last().unwrap());
        fs::write(work.join(name), "new").unwrap();
        snapshots.push(snapshot(&jobs, "own").await);
        end(&mut own, second + 5, snapshots.last().unwrap());
    }
    start_job(&mut ended, 11, &snapshots[0]);
    end_job(&mut ended, 13, JobEnding::StoppedByModel, &snapshots[1]);
    start_job(&mut died, 21, &snapshots[1]);
    drop(died);
    let record = sessions(&scratch).join("died/record.jsonl");
    let record = fs::File::options().append(true).open(record).unwrap();
    let last_written = SystemTime::try_from(at(23)).unwrap();
    record.set_modified(last_written).unwrap();
    start_job(&mut found, 31, &snapshots[2]);
    let resumed = serde_json::json!({
        "type": "session_resumed", "bytes_cut": 0, "calls_in_doubt": [],
        "halter": {"version": "0.0.1", "commit": "2", "dirty": false},
        "limits": {"max_turns": 1, "max_seconds": 1, "max_cost_usd": null},
    });
    let resumed = serde_json::from_value(resumed).unwrap();
    found.append(at(33), resumed).unwrap();
    end_job(&mut found, 33, JobEnding::CutOff, &snapshots[5]);
    start_job(&mut running, 41, &snapshots[3]);
    let lines = read_lines(&sessions(&scratch), "own").unwrap();
    let now = snapshots.last().unwrap();

    let others =
        calls_of_other_sessions(&sessions(&scratch), &work, "own", at(0), (now, at(60))).unwrap();
    let planned = plan(&jobs, &lines, now, &others).await.unwrap();

    let left_alone: Vec<_> = planned
        .left_alone
        .iter()
        .map(|(path, why)| (path.to_string(), why.clone()))
        .collect();
    let by = |session: &str| LeftAloneReason::OtherSession {
        session_id: session.to_owned(),
    };
    let expected = [
        ("a", by("ended")),
        ("b", LeftAloneReason::CutOff),
        ("c", LeftAloneReason::CutOff),
        ("d", by("running")),
        ("e", by("running")),
    ]
    .map(|(path, why)| (path.to_owned(), why));
    assert_eq!(left_alone, expected);
    assert_eq!(planned.restore, []);
}

#[tokio::test]
async fn what_changed_while_another_session_was_inspected_is_left_alone() {
    let scratch = Scratch::new();
    let work = scratch.path("work");
    let [jobs, _] = both_places(&scratch, &find_git().unwrap(), halter());
    within_3_seconds(jobs.open(&clock())).await.unwrap();
    let mut own = session(&scratch, "own", "work");
    let mut inspected = session(&scratch, "inspected", "work");
    let same = snapshot(&jobs, "own").await;
    for (second, line) in [
        (
            11,
            serde_json::json!({"type": "helper_started", "helper": 1, "role": "inspector",
                "model": "m", "record": "helpers/1/record.jsonl", "workspace_before": same}),
        ),
        (
            13,
            serde_json::json!({"type": "inspected", "helper": 1, "points": [], "findings": [],
                "dropped": [], "put_back": ["beside"], "repository_moved": false,
                "workspace_after": same}),
        ),
    ] {
        let entry = serde_json::from_value(line).unwrap();
        inspected.append(at(second), entry).unwrap();
    }
    for (second, name) in [(10, "beside"), (20, "apart")] {
        begin(&mut own, second, &snapshot(&jobs, "own").await);
        fs::write(work.join(name), "new").unwrap();
        end(&mut own, second + 5, &snapshot(&jobs, "own").await);
    }
    let lines = read_lines(&sessions(&scratch), "own").unwrap();
    let now = snapshot(&jobs, "own").await;

    let others =
        calls_of_other_sessions(&sessions(&scratch), &work, "own", at(0), (&now, at(30))).unwrap();
    let planned = plan(&jobs, &lines, &now, &others).await.unwrap();

    let restored: Vec<_> = planned.restore.iter().map(|path| &path.path).collect();
    let left_alone: Vec<_> = planned.left_alone.iter().map(|(path, _)| path).collect();
    assert_eq!(restored, [&WorkspacePath::new("apart").unwrap()]);
    assert_eq!(left_alone, [&WorkspacePath::new("beside").unwrap()]);
}

#[test]
fn a_call_of_another_session_counts_while_it_may_have_run() {
    let scratch = Scratch::new();
    let calls = |since: i64| -> Vec<String> {
        let found = calls_of_other_sessions(
            &sessions(&scratch),
            &scratch.path("work"),
            "own",
            at(since),
            ("now", at(5_000)),
        );
        let mut ids: Vec<_> = found
            .unwrap()
            .into_iter()
            .map(|call| call.session_id)
            .collect();
        ids.sort();
        ids
    };
    fs::create_dir_all(scratch.path("work/inside")).unwrap();
    let mut own = session(&scratch, "own", "work");
    let mut elsewhere = session(&scratch, "elsewhere", "outside");
    let mut beside = session(&scratch, "beside", "work-old");
    let mut ended = session(&scratch, "ended", "work");
    let mut inside = session(&scratch, "inside", "work/inside");
    let mut around = session(&scratch, "around", "");
    let mut running = session(&scratch, "running", "work");
    let mut stopped = session(&scratch, "stopped", "work");
    let damaged = sessions(&scratch).join("damaged");
    for record in [
        &mut own,
        &mut elsewhere,
        &mut beside,
        &mut ended,
        &mut inside,
        &mut around,
    ] {
        begin(record, 1, "a");
        end(record, 5, "b");
    }
    begin(&mut running, 1, "a");
    begin(&mut stopped, 1, "a");
    drop(stopped);
    let first = fs::read_to_string(sessions(&scratch).join("ended/record.jsonl")).unwrap();
    fs::create_dir(&damaged).unwrap();
    let mut damaged = fs::File::create(damaged.join("record.jsonl")).unwrap();
    damaged.write_all((first + "{}\n").as_bytes()).unwrap();
    let changed = SystemTime::try_from(at(7)).unwrap();
    damaged.set_modified(changed).unwrap();

    assert_eq!(
        calls(5),
        ["around", "damaged", "ended", "inside", "running", "stopped"]
    );
    assert_eq!(calls(6), ["damaged", "running", "stopped"]);
    // The stopped session's command can have run for an hour, and no longer.
    assert_eq!(calls(8), ["running", "stopped"]);
    assert_eq!(calls(3_602), ["running"]);
}
