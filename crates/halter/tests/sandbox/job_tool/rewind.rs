//! Rewinds sessions while their background jobs run, with real snapshots, and checks what becomes of
//! the jobs, of the files and of what the model knows.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry};
use halter_core::job_ending::JobEnding;
use halter_core::policy::{CheckpointSettings, Policy};
use halter_core::receipt::{FilesUntouched, LeftAloneReason, Receipt, RewindKind, StoppedJob};
use halter_core::rewind::{RewindRefused, RewindTo};
use halter_core::rewind_plan::Include;
use halter_core::session::{Command, Event, SessionSetup};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};

use super::pause::{granting_a_credential, with_the_credential};
use super::{LASTING, Open, Reply, endings, exited, shell, start_job, stop, told, with_jobs};
use crate::failed_snapshot::{failing_store, failures};
use crate::host_question::{Scratch, clock, done, send};
use crate::store::halter;
use crate::support::{while_it_goes_on, within_3_seconds, write_program};

/// A job that changes the file `log.txt`, prints `up` and runs until it is stopped.
pub(super) const CHANGES_A_FILE: &str = "echo job > log.txt; echo up; exec sleep 1000";

const ALL: RewindTo = RewindTo {
    target: 0,
    kind: RewindKind::FilesAndConversation,
    include: Include {
        interrupted: false,
        job_changes: false,
    },
};

/// A setup with jobs whose checkpoints go into a real store.
pub(super) async fn with_checkpoints(scratch: &Scratch) -> SessionSetup<ManualClock> {
    with_checkpoints_by(scratch, halter().to_owned()).await
}

/// The same, with a store that `program` keeps in the place of Halter.
async fn with_checkpoints_by(scratch: &Scratch, program: PathBuf) -> SessionSetup<ManualClock> {
    SessionSetup {
        checkpoints: checkpoints_by(scratch, program).await,
        ..with_jobs(scratch.setup(Policy::default()))
    }
}

/// Checkpoints in a real store that `program` keeps.
pub(super) async fn checkpoints_by(scratch: &Scratch, program: PathBuf) -> CheckpointSetup {
    let store = scratch.0.join("store");
    fs::create_dir_all(&store).expect("the scratch folder is writable");
    let paths = StorePaths {
        git: find_git().expect("git is installed"),
        store,
        workspace: scratch.0.join("work"),
    };
    let jobs = StoreJobs::new(StorePlace::Outside(program), paths);
    let settings = CheckpointSettings::default();
    let clock = clock();
    let store = CheckpointStore::open(
        jobs,
        "work-1".to_owned(),
        "run-1".to_owned(),
        &settings,
        &clock,
    );
    let store = within_3_seconds(store).await.expect("the store opens");
    CheckpointSetup::On(Box::new(store))
}

/// A session that takes checkpoints, whose model gives these replies.
async fn opened(scratch: &Scratch, replies: Vec<Reply>) -> Open {
    Open::with(with_checkpoints(scratch).await, replies)
}

fn write(scratch: &Scratch, name: &str, text: &str) {
    fs::write(scratch.0.join("work").join(name), text).expect("the workspace is writable");
}

/// The text of a file in the workspace, or none when it is not there.
fn read(scratch: &Scratch, name: &str) -> Option<String> {
    fs::read_to_string(scratch.0.join("work").join(name)).ok()
}

/// What the rewind `to` would do.
async fn previewed(open: &mut Open, to: RewindTo) -> Receipt {
    send(&open.session, Command::PreviewRewind(to)).await;
    while_it_goes_on(async {
        loop {
            match open.session.events.recv().await.expect("the answer comes") {
                Event::RewindPreview { receipt, .. } => return *receipt,
                Event::RewindRefused { why, .. } => panic!("{why}"),
                _ => {}
            }
        }
    })
    .await
}

/// Does the rewind `to` and returns its receipt.
async fn rewound(open: &mut Open, to: RewindTo) -> Receipt {
    send(&open.session, Command::Rewind(to)).await;
    let rewound = open
        .line(|entry| matches!(entry, Entry::Rewound { .. }))
        .await;
    let Entry::Rewound { receipt, .. } = rewound else {
        panic!("{rewound:?}");
    };
    *receipt
}

/// Asks for the rewind `to` and returns why it is refused.
async fn refused(open: &mut Open, to: RewindTo) -> RewindRefused {
    send(&open.session, Command::Rewind(to)).await;
    while_it_goes_on(async {
        loop {
            let event = open.session.events.recv().await.expect("the answer comes");
            if let Event::RewindRefused { why, .. } = event {
                return why;
            }
        }
    })
    .await
}

fn stopped(job: u32, command: &str) -> StoppedJob {
    StoppedJob {
        job,
        command: command.to_owned(),
    }
}

/// The paths a receipt leaves alone, each with its reason.
fn left_alone(receipt: &Receipt) -> Vec<(&str, LeftAloneReason)> {
    let left = receipt.left_alone.iter();
    left.map(|left| (left.path.as_str(), left.reason.clone()))
        .collect()
}

fn restored(receipt: &Receipt) -> Vec<(&str, &[u32])> {
    let restored = receipt.restored.iter();
    restored
        .map(|path| (path.path.as_str(), path.beside_jobs.as_slice()))
        .collect()
}

#[tokio::test]
async fn files_that_changed_beside_a_job_stay_until_they_are_asked_for() {
    let scratch = Scratch::new();
    write(&scratch, "log.txt", "before\n");
    write(&scratch, "notes.txt", "before\n");
    let replies = vec![
        start_job(CHANGES_A_FILE),
        shell("echo call > made"),
        done(),
        done(),
    ];
    let mut open = opened(&scratch, replies).await;
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    write(&scratch, "notes.txt", "mine\n");

    let beside = || LeftAloneReason::ChangedBesideJobs { jobs: vec![1] };
    let both = [("log.txt", beside()), ("notes.txt", beside())];
    let would = previewed(&mut open, ALL).await;
    assert_eq!(left_alone(&would), both);
    assert_eq!(would.left_beside_jobs, 2);
    assert_eq!(restored(&would), [("made", [1].as_slice())]);
    assert_eq!(would.stopped_jobs, [stopped(1, CHANGES_A_FILE)]);
    assert_eq!(endings(&scratch), [], "a preview stops nothing");

    let did = rewound(&mut open, ALL).await;
    assert_eq!(did, would);
    assert_eq!(read(&scratch, "log.txt").as_deref(), Some("job\n"));
    assert_eq!(read(&scratch, "notes.txt").as_deref(), Some("mine\n"));
    assert_eq!(read(&scratch, "made"), None);
    open.close().await;
    assert_eq!(endings(&scratch), [(1, JobEnding::Rewound)]);
}

#[tokio::test]
async fn files_that_changed_beside_a_job_go_back_when_they_are_included() {
    let scratch = Scratch::new();
    write(&scratch, "log.txt", "before\n");
    write(&scratch, "notes.txt", "before\n");
    let mut open = opened(&scratch, vec![start_job(CHANGES_A_FILE), done(), done()]).await;
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    write(&scratch, "notes.txt", "mine\n");

    let mut with_them = ALL;
    with_them.include.job_changes = true;
    let did = rewound(&mut open, with_them).await;
    assert_eq!(left_alone(&did), []);
    let beside = [1].as_slice();
    assert_eq!(restored(&did), [("log.txt", beside), ("notes.txt", beside)]);
    assert_eq!(read(&scratch, "log.txt").as_deref(), Some("before\n"));
    assert_eq!(read(&scratch, "notes.txt").as_deref(), Some("before\n"));
    open.close().await;

    // The job's end comes first, with the snapshot that the rewind starts from.
    let lines: Vec<Entry> = scratch.lines().into_iter().map(|line| line.entry).collect();
    let at = lines
        .iter()
        .position(|entry| matches!(entry, Entry::RewindStarted { .. }))
        .expect("the rewind has a line");
    let [
        Entry::JobEnded {
            job: 1,
            ending: JobEnding::Rewound,
            workspace_after: Some(after),
            ..
        },
        Entry::RewindStarted {
            workspace_before: Some(before),
            include_job_changes: true,
            ..
        },
    ] = &lines[at - 1..=at]
    else {
        panic!("{:?}", &lines[at - 1..=at]);
    };
    assert_eq!(after, before);
}

#[tokio::test]
async fn a_rewind_of_the_conversation_alone_stops_the_jobs_and_tells_the_model() {
    let scratch = Scratch::new();
    let replies = std::iter::once(start_job(CHANGES_A_FILE));
    let replies = replies.chain((0..5).map(|_| done())).collect();
    let mut open = opened(&scratch, replies).await;
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let target = scratch.lines().last().expect("the prompt has lines").seq;
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let to = RewindTo {
        target,
        kind: RewindKind::Conversation,
        ..ALL
    };
    let did = rewound(&mut open, to).await;
    assert_eq!(did.stopped_jobs, [stopped(1, CHANGES_A_FILE)]);
    let before = open.model.requests().len();
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let requests = open.model.requests();
    open.close().await;

    let message = told(&requests[before]).join("\n");
    assert!(
        message.contains(
            "These background jobs were running at this point, and Halter has stopped them or \
             they have ended since: \"job 1 (echo job > log.txt; echo up; exec sleep 1000)\""
        ),
        "{message}"
    );
    assert_eq!(endings(&scratch), [(1, JobEnding::Rewound)]);
    assert_eq!(read(&scratch, "log.txt").as_deref(), Some("job\n"));
}

/// What a store says of a copy that is whole at once, and never again after that.
const WHOLE_ONCE: &str = r#"
is_whole=true
[ -f again ] && is_whole=false
touch again
echo '{"progress":{"copied":{"files":1,"read":1,"has_begun":true,"is_whole":'$is_whole'}}}'
$is_whole || exec sleep 100
echo '{"answer":{"Ok":null}}'"#;

/// A session with jobs whose fourth snapshot comes to nothing in time and whose fifth finds the copy
/// gone for that, so that it waits for the next copy, which is never whole.
async fn losing_track(scratch: &Scratch, replies: Vec<Reply>) -> Open {
    let stand_in = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../halter-core/tests/fixtures/store_stand_in.sh");
    let answers = scratch.0.join("store/answers");
    fs::create_dir_all(&answers).expect("the scratch folder is writable");
    // It counts its snapshots by the lines it reads here.
    fs::create_dir(scratch.0.join("workspace")).expect("the scratch folder is writable");
    fs::write(scratch.0.join("workspace/state.txt"), "start\n")
        .expect("the scratch folder is writable");
    fs::write(answers.join("copy"), WHOLE_ONCE).expect("the scratch folder is writable");
    let timed_out = r#"echo '{"answer":{"Err":{"kind":"timed_out"}}}'"#;
    fs::write(answers.join("4"), timed_out).expect("the scratch folder is writable");
    fs::write(answers.join("5"), r#"echo '{"answer":{"Ok":null}}'"#)
        .expect("the scratch folder is writable");
    Open::with(with_checkpoints_by(scratch, stand_in).await, replies)
}

/// How long the snapshot after a job waits for the copy.
const SHORT_WAIT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn the_end_of_a_job_does_not_wait_long_for_its_snapshot() {
    let scratch = Scratch::new();
    let replies = vec![start_job(LASTING), shell("true"), stop(1), done(), done()];
    let mut open = losing_track(&scratch, replies).await;
    let clock = open.clock.clone();
    open.ask("do it").await;
    open.let_start(1).await;

    let (end, ()) = tokio::join!(
        open.end(),
        while_it_goes_on(clock.advance_through_sleep(SHORT_WAIT))
    );

    assert_eq!(end, EndReason::Completed);
    open.close().await;
    assert_eq!(endings(&scratch), [(1, JobEnding::StoppedByModel)]);
}

#[tokio::test]
async fn a_rewind_does_not_wait_long_for_the_snapshot_after_its_jobs() {
    let scratch = Scratch::new();
    let replies = vec![start_job(LASTING), shell("true"), done(), done()];
    let mut open = losing_track(&scratch, replies).await;
    let clock = open.clock.clone();
    assert_eq!(open.prompt(1).await, EndReason::Completed);

    let to = RewindTo {
        kind: RewindKind::Conversation,
        ..ALL
    };
    let (did, ()) = tokio::join!(
        rewound(&mut open, to),
        while_it_goes_on(clock.advance_through_sleep(SHORT_WAIT))
    );

    assert_eq!(did.stopped_jobs, [stopped(1, LASTING)]);
    open.close().await;
}

#[tokio::test]
async fn a_rewind_of_the_conversation_alone_names_the_files_that_stay_changed() {
    let scratch = Scratch::new();
    let replies = vec![shell("echo pears > list.txt"), done(), done(), done()];
    let mut open = opened(&scratch, replies).await;
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let to = RewindTo {
        kind: RewindKind::Conversation,
        ..ALL
    };
    rewound(&mut open, to).await;
    let before = open.model.requests().len();
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let requests = open.model.requests();
    open.close().await;

    let message = told(&requests[before]).join("\n");
    assert!(message.contains("\"list.txt\""), "{message}");
    assert_eq!(read(&scratch, "list.txt").as_deref(), Some("pears\n"));
}

#[tokio::test]
async fn a_rewind_of_the_files_alone_lets_the_line_about_the_end_tell_the_model() {
    let scratch = Scratch::new();
    let replies = vec![start_job(CHANGES_A_FILE), done(), done(), done()];
    let mut open = opened(&scratch, replies).await;
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let to = RewindTo {
        kind: RewindKind::Files,
        ..ALL
    };
    rewound(&mut open, to).await;
    let before = open.model.requests().len();
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let requests = open.model.requests();
    open.close().await;

    let message = told(&requests[before]).join("\n");
    let line = format!("Halter: job 1 ({CHANGES_A_FILE}) was stopped by a rewind after 5s.");
    assert!(message.contains(&line), "{message}");
    assert!(!message.contains("These background jobs"), "{message}");
}

#[tokio::test]
async fn a_rewind_that_is_refused_leaves_the_jobs_running() {
    let scratch = Scratch::new();
    let setup = with_jobs(scratch.setup(Policy::default()));
    let mut open = Open::with(setup, vec![start_job(LASTING), done(), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let files = RewindTo {
        kind: RewindKind::Files,
        ..ALL
    };
    let why = refused(&mut open, files).await;
    assert_eq!(why, RewindRefused::Files(FilesUntouched::CheckpointsOff));
    let nowhere = RewindTo { target: 99, ..ALL };
    let why = refused(&mut open, nowhere).await;
    assert_eq!(why, RewindRefused::NotATarget(99));
    assert_eq!(endings(&scratch), []);

    // Without checkpoints the conversation still goes back, and the job stops.
    let did = rewound(&mut open, ALL).await;
    assert_eq!(did.files_untouched, Some(FilesUntouched::CheckpointsOff));
    assert_eq!(did.stopped_jobs, [stopped(1, LASTING)]);
    open.close().await;
    assert_eq!(endings(&scratch), [(1, JobEnding::Rewound)]);
}

/// The snapshots around each job in the record's order: before its start and after its end.
fn around_jobs(scratch: &Scratch) -> (Vec<Option<String>>, Vec<Option<String>>) {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for line in scratch.lines() {
        match line.entry {
            Entry::JobStarted {
                workspace_before, ..
            } => before.push(workspace_before),
            Entry::JobEnded {
                workspace_after, ..
            } => after.push(workspace_after),
            _ => {}
        }
    }
    (before, after)
}

#[tokio::test]
async fn no_snapshot_is_taken_after_a_job_that_never_started() {
    let scratch = Scratch::new();
    let mut open = opened(&scratch, vec![start_job(LASTING), done()]).await;
    // Halter starts nothing in a folder that git takes for a repository of its own.
    write(&scratch, "HEAD", "ref: refs/heads/main\n");
    for folder in ["objects", "refs"] {
        fs::create_dir(scratch.0.join("work").join(folder)).unwrap();
    }
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    let ended = endings(&scratch);
    assert!(
        matches!(ended[..], [(1, JobEnding::FailedToStart { .. })]),
        "{ended:?}"
    );
    let (before, after) = around_jobs(&scratch);
    assert!(before[0].is_some());
    assert_eq!(after, [None]);
}

#[tokio::test]
async fn a_snapshot_is_taken_after_a_job_that_ends_and_after_one_that_the_model_stops() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job("echo one > one.txt; exit 3"),
        start_job("echo two > two.txt; echo up; exec sleep 1000"),
        stop(2),
        done(),
    ];
    let mut open = opened(&scratch, replies).await;
    open.ask("do it").await;
    open.result().await;
    open.started = 1;
    open.let_start(1).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    assert_eq!(
        endings(&scratch),
        [(1, exited(3)), (2, JobEnding::StoppedByModel)]
    );
    let (before, after) = around_jobs(&scratch);
    let all: Vec<String> = [before, after].concat().into_iter().flatten().collect();
    let [first, second, after_first, after_second] = all.as_slice() else {
        panic!("a snapshot is missing: {all:?}");
    };
    assert_eq!(after_first, second, "nothing changed between the two jobs");
    assert_ne!(first, after_first);
    assert_ne!(second, after_second);
}

#[tokio::test]
async fn closing_the_session_takes_one_snapshot_after_all_its_jobs() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(CHANGES_A_FILE),
        start_job(LASTING),
        done(),
        done(),
    ];
    let mut open = opened(&scratch, replies).await;
    assert_eq!(open.prompt(2).await, EndReason::Completed);
    open.close().await;

    let (before, after) = around_jobs(&scratch);
    let [Some(first), Some(second)] = after.as_slice() else {
        panic!("a snapshot is missing: {after:?}");
    };
    assert_eq!(first, second);
    assert_ne!(before[0], after[0]);
}

#[tokio::test]
async fn a_failed_snapshot_after_a_job_has_a_line_after_the_jobs() {
    let scratch = Scratch::new();
    let store = failing_store(&scratch.0, scratch.0.join("work")).await;
    let mut setup = with_jobs(scratch.setup(Policy::default()));
    setup.checkpoints = CheckpointSetup::On(Box::new(store));
    let replies = vec![start_job("exit 3"), start_job(LASTING), done(), done()];
    let mut open = Open::with(setup, replies);
    open.ask("do it").await;
    open.result().await;
    open.started = 1;
    open.let_start(1).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let lines = scratch.lines();
    let about: Vec<&str> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::JobEnded {
                workspace_after: None,
                ..
            } => Some("ended"),
            Entry::CheckpointFailed { call_id: None, .. } => Some("failed"),
            _ => None,
        })
        .collect();
    // The first one is the session's own.
    assert_eq!(about, ["failed", "ended", "failed", "ended", "failed"]);
    let failures = failures(lines);
    assert!(
        failures
            .iter()
            .all(|failure| matches!(failure, CheckpointFailure::GitFailed { .. })),
        "{failures:?}"
    );
}

#[tokio::test]
async fn the_diff_page_keeps_what_changed_beside_a_job_apart() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(CHANGES_A_FILE),
        shell("echo call > made"),
        done(),
        done(),
    ];
    let mut open = opened(&scratch, replies).await;
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    send(&open.session, Command::ReadChanges).await;
    let changes = while_it_goes_on(async {
        loop {
            let event = open.session.events.recv().await.expect("the answer comes");
            if let Event::Changes(changes) = event {
                return changes.expect("the snapshots are there");
            }
        }
    })
    .await;
    let left: Vec<&str> = changes
        .no_difference
        .iter()
        .map(|left| left.path.as_str())
        .collect();
    assert_eq!(left, ["log.txt"]);
    assert_eq!(endings(&scratch), []);
    open.close().await;
}

#[tokio::test]
async fn a_command_with_a_credential_does_not_wait_for_the_snapshot_after_a_job() {
    let scratch = Scratch::new();
    let program = scratch.0.join("snapshots");
    // The job goes on until the third snapshot, the one before the command. The one after the job
    // is ready only once the command has begun.
    write_program(
        &program,
        r#"#!/bin/sh
case $(cat) in
*'"job":"open"'*) echo '{"answer":{"Ok":"2.43.0"}}' ;;
*'"job":"copy"'*)
    echo '{"progress":{"copied":{"files":1,"read":1,"has_begun":true,"is_whole":true}}}'
    echo '{"answer":{"Ok":null}}'
    ;;
*'"job":"snapshot'*)
    echo taken >> count
    number=$(($(wc -l < count)))
    if [ "$number" = 3 ]; then
        : > ../work/go
        until [ -e ../work/gone ]; do :; done
    elif [ "$number" -gt 3 ]; then
        until [ -e ../work/begun ]; do :; done
    fi
    echo "{\"answer\":{\"Ok\":\"snapshot $number\"}}"
    ;;
*) echo '{"answer":{"Err":{"kind":"stopped"}}}' ;;
esac
"#,
    );
    let setup = granting_a_credential(with_checkpoints_by(&scratch, program).await);
    let replies = vec![
        start_job("echo up; until [ -e go ]; do :; done; echo > gone"),
        with_the_credential("echo deploy"),
        done(),
        done(),
    ];
    let mut open = Open::with(setup, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    open.line(|entry| matches!(entry, Entry::ToolCallStarted { name, .. } if name == "shell"))
        .await;
    write(&scratch, "begun", "");
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;
    assert_eq!(endings(&scratch), [(1, exited(0))]);
}
