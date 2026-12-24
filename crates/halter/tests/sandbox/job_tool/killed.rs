//! Opens sessions again whose Halter was killed while their background jobs ran, and checks what the
//! record and the model say of those jobs, and that none is started again.

use std::fs;

use halter_core::event::Line;
use halter_core::receipt::RewindKind;
use halter_core::resume::{ResumeSetup, preview_rewind, reopen, rewind};
use halter_core::rewind::RewindTo;
use halter_core::rewind_plan::Include;
use halter_core::session_checkpoints::CheckpointSetup;

use super::rewind::{CHANGES_A_FILE, checkpoints_by, with_checkpoints};
use super::*;
use crate::failed_snapshot::{failing_store, failures};
use crate::store::halter;

/// How long after a resume what an earlier process left running is gone for certain.
const GONE: Duration = Duration::from_secs(3);

/// The record's lines as text.
fn record(scratch: &Scratch) -> Vec<String> {
    let text = fs::read_to_string(record_file(scratch)).expect("the record is there");
    text.lines().map(str::to_owned).collect()
}

fn record_file(scratch: &Scratch) -> PathBuf {
    scratch.sessions().join(SESSION).join("record.jsonl")
}

/// Leaves only these lines of the record, as a kill does.
fn keep(scratch: &Scratch, lines: &[String]) {
    fs::write(record_file(scratch), lines.join("\n") + "\n").expect("the record is writable");
}

/// Cuts the record as if Halter had been killed just before it wrote the first `job_ended` line.
pub(super) fn kill_before_an_end(scratch: &Scratch) {
    let lines = record(scratch);
    let ended = |line: &String| line.contains(r#""type":"job_ended""#);
    let end = lines.iter().position(ended).expect("a job ended");
    keep(scratch, &lines[..end]);
}

/// A session that takes checkpoints and was killed after a prompt in which its first job began.
async fn killed_with_a_job(scratch: &Scratch) {
    let replies = vec![start_job(CHANGES_A_FILE), done(), done()];
    let mut open = Open::with(with_checkpoints(scratch).await, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;
    kill_before_an_end(scratch);
}

/// What a resume needs that takes checkpoints into the same store.
async fn resuming_with_checkpoints(scratch: &Scratch) -> ResumeSetup<ManualClock> {
    ResumeSetup {
        checkpoints: checkpoints_by(scratch, halter().to_owned()).await,
        ..resume_setup(scratch, Policy::default(), WhenAsked::Wait)
    }
}

/// Runs `resumed` while the time passes until what an earlier process left running is gone.
async fn once_gone<T>(clock: ManualClock, resumed: impl Future<Output = T>) -> T {
    let passes = within_3_seconds(clock.advance_through_sleep(GONE));
    tokio::join!(resumed, passes).0
}

fn stopped(scratch: &Scratch) -> StoppedSession {
    StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens")
}

/// Carries the session on with one more prompt, or as it was cut off, and returns the requests.
async fn carry_on(
    scratch: &Scratch,
    setup: ResumeSetup<ManualClock>,
    prompt: Option<&str>,
) -> Vec<ModelRequest> {
    let model = ScriptedModel::new(vec![done(), done(), done()]);
    let prompt = prompt.map(str::to_owned);
    let session = resume(stopped(scratch), setup, prompt, model.clone(), None);
    let session = session.expect("the session resumes");
    let ended = within_3_seconds(session.finish()).await;
    assert_eq!(ended.expect("the prompt runs"), EndReason::Completed);
    model.requests()
}

/// The number and the ending of each job that ended, with the snapshot after it.
fn snapshots_after(scratch: &Scratch) -> Vec<(u32, JobEnding, Option<String>)> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::JobEnded {
                job,
                ending,
                workspace_after,
                ..
            } => Some((job, ending, workspace_after)),
            _ => None,
        })
        .collect()
}

/// The types of the lines after the last `session_resumed` line, this one first.
fn since_the_resume(scratch: &Scratch) -> Vec<String> {
    let lines = record(scratch);
    let kinds: Vec<String> = lines
        .iter()
        .map(|line| {
            let line: Value = serde_json::from_str(line).expect("each line is JSON");
            line["type"].as_str().expect("a type").to_owned()
        })
        .collect();
    let resumed = kinds.iter().rposition(|kind| kind == "session_resumed");
    kinds[resumed.expect("the session was resumed")..].to_vec()
}

#[tokio::test]
async fn the_model_is_told_once_which_jobs_were_cut_off() {
    let scratch = Scratch::new();
    let replies = vec![start_job("echo hi"), start_job(LASTING), done(), done()];
    let mut open = Open::new(&scratch, replies);
    open.started = 1;
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;
    let lines = record(&scratch);
    let ended = |line: &String| line.contains(r#""type":"job_ended","job":2"#);
    keep(&scratch, &lines[..lines.iter().position(ended).unwrap()]);

    let setup = || resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
    carry_on(&scratch, setup(), Some("go on")).await;
    let requests = carry_on(&scratch, setup(), Some("and on")).await;
    assert_eq!(endings(&scratch), [(1, exited(0)), (2, JobEnding::CutOff)]);
    let line = format!(
        "Halter: job 2 ({LASTING}) was cut off when Halter stopped. It may have done only part of \
         its work, or none of it, and Halter does not start it again."
    );
    let last = requests.last().expect("the model was asked");
    let found: Vec<&str> = told(last)
        .into_iter()
        .filter(|text| text.contains("cut off"))
        .collect();
    assert_eq!(found, [line]);
}

#[tokio::test]
async fn a_session_opened_again_tells_of_a_lost_job_before_the_user_says_anything() {
    let scratch = Scratch::new();
    let mut open = Open::new(&scratch, vec![start_job(LASTING), done(), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;
    kill_before_an_end(&scratch);

    let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
    let mut session = reopen(stopped(&scratch), setup, ScriptedModel::new(vec![]), None)
        .expect("the session opens");
    let mut lines = Vec::new();
    within_3_seconds(async {
        while lines.len() < 2 {
            if let Event::Recorded(line) = session.events.recv().await.expect("the line comes") {
                lines.push(line.entry);
            }
        }
    })
    .await;
    assert!(matches!(lines[0], Entry::SessionResumed { .. }));
    assert!(matches!(
        lines[1],
        Entry::JobEnded {
            job: 1,
            ending: JobEnding::CutOff,
            ran_ms: None,
            output_bytes: None,
            workspace_after: None,
            ..
        }
    ));
    send(&session, Command::Close).await;
    within_3_seconds(session.finish())
        .await
        .expect("the session closes");
}

/// Each cut is a kill just after that line was written. The jobs of the first process are gone then.
#[tokio::test]
async fn a_session_cut_after_any_line_starts_no_job_again_and_accounts_for_each() {
    let scratch = Scratch::new();
    let runs = "echo ran >> ran.txt; echo up; exec sleep 1000";
    let replies = vec![start_job(runs), start_job("echo hi"), stop(1), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let output = open.output_file(1);
    open.close().await;
    let whole = record(&scratch);
    let begins = |line: &String| line.contains(r#""type":"job_started""#);
    let first_start = whole.iter().position(begins).expect("a job started");
    let ran = scratch.0.join("work").join("ran.txt");

    // Line 1 is the prompt, and the last one ends it.
    let mut cut_off = 0;
    for cut in 1..whole.len() - 1 {
        keep(&scratch, &whole[..=cut]);
        fs::remove_file(&ran).ok();
        fs::remove_file(&output).ok();
        let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
        let clock = setup.clock.clone();
        // A start that the first process never got to comes now, and waits for its job a while.
        let lets_start = async {
            until_up(&output).await;
            clock.advance_through_sleep(FIRST_LOOK).await;
            std::future::pending().await
        };
        let requests = tokio::select! {
            requests = carry_on(&scratch, setup, None) => requests,
            never = lets_start => never,
        };
        assert!(cut < first_start || !ran.exists(), "cut after line {cut}");

        let lines = scratch.lines();
        let started = lines.iter().filter_map(|line| match line.entry {
            Entry::JobStarted { job, .. } => Some(job),
            _ => None,
        });
        let mut ended: Vec<u32> = endings(&scratch).iter().map(|(job, _)| *job).collect();
        ended.sort_unstable();
        assert_eq!(started.collect::<Vec<_>>(), ended, "cut after line {cut}");
        for (job, ending) in endings(&scratch) {
            if ending != JobEnding::CutOff {
                continue;
            }
            cut_off += 1;
            let request = requests
                .last()
                .expect("the model is asked after a job was lost");
            let named = format!("Halter: job {job} (");
            let about = told(request).into_iter();
            let about = about.filter(|text| text.contains(&named) && text.contains("was cut off"));
            assert_eq!(about.count(), 1, "cut after line {cut}: job {job}");
        }
    }
    assert!(cut_off > 5, "{cut_off}");
}

#[tokio::test]
async fn one_snapshot_follows_the_jobs_that_were_cut_off_once_they_are_gone() {
    let scratch = Scratch::new();
    let replies = vec![start_job(LASTING), start_job(LASTING), done(), done()];
    let mut open = Open::with(with_checkpoints(&scratch).await, replies);
    assert_eq!(open.prompt(2).await, EndReason::Completed);
    open.close().await;
    kill_before_an_end(&scratch);

    let setup = resuming_with_checkpoints(&scratch).await;
    let clock = setup.clock.clone();
    let requests = once_gone(clock, carry_on(&scratch, setup, Some("go on"))).await;
    assert_eq!(requests.len(), 1);
    let after = snapshots_after(&scratch);
    let snapshot = after[0].2.clone();
    assert!(snapshot.is_some());
    assert_eq!(
        after,
        [
            (1, JobEnding::CutOff, snapshot.clone()),
            (2, JobEnding::CutOff, snapshot)
        ]
    );
    assert_eq!(
        since_the_resume(&scratch)[..4],
        [
            "session_resumed",
            "job_ended",
            "job_ended",
            "prompt_started"
        ]
    );
}

#[tokio::test]
async fn a_command_that_was_cut_off_beside_a_job_has_the_snapshot_for_both() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(LASTING),
        shell("echo hi > hi.txt"),
        done(),
        done(),
    ];
    let mut open = Open::with(with_checkpoints(&scratch).await, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;
    let lines = scratch.lines();
    let finished = |line: &Line| matches!(line.entry, Entry::ToolCallFinished { .. });
    let of_the_command = lines.iter().rposition(finished).unwrap();
    keep(&scratch, &record(&scratch)[..of_the_command]);

    let setup = resuming_with_checkpoints(&scratch).await;
    let clock = setup.clock.clone();
    once_gone(clock, carry_on(&scratch, setup, None)).await;
    assert_eq!(snapshots_after(&scratch), [(1, JobEnding::CutOff, None)]);
    let lines = scratch.lines();
    let command = lines.iter().rfind(|line| finished(line)).unwrap();
    assert!(matches!(
        command.entry,
        Entry::ToolCallFinished {
            status: ToolStatus::Unknown,
            workspace_after: Some(_),
            ..
        }
    ));
}

#[tokio::test]
async fn a_failed_snapshot_after_a_job_that_was_cut_off_has_its_line() {
    let scratch = Scratch::new();
    killed_with_a_job(&scratch).await;
    let store = failing_store(&scratch.0, scratch.0.join("work")).await;
    let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
    setup.checkpoints = CheckpointSetup::On(Box::new(store));
    let clock = setup.clock.clone();
    once_gone(clock, carry_on(&scratch, setup, Some("go on"))).await;
    assert_eq!(snapshots_after(&scratch), [(1, JobEnding::CutOff, None)]);
    // The first one is this process's own first snapshot.
    let failures = failures(scratch.lines());
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert_eq!(
        since_the_resume(&scratch)[..4],
        [
            "session_resumed",
            "job_ended",
            "checkpoint_failed",
            "checkpoint_failed"
        ]
    );
}

#[tokio::test]
async fn a_rewind_after_a_kill_leaves_alone_what_changed_beside_the_job() {
    let to = RewindTo {
        target: 0,
        kind: RewindKind::FilesAndConversation,
        include: Include {
            interrupted: true,
            job_changes: false,
        },
    };
    let scratch = Scratch::new();
    killed_with_a_job(&scratch).await;
    let log = scratch.0.join("work").join("log.txt");
    let before: Vec<Line> = scratch.lines();
    let setup = resuming_with_checkpoints(&scratch).await;
    let sessions = scratch.sessions();
    let previewed = preview_rewind(
        &before,
        &sessions,
        &setup.checkpoints,
        None,
        to,
        &setup.clock,
    );
    let previewed = within_3_seconds(previewed).await.unwrap().unwrap();

    let clock = setup.clock.clone();
    let rewound = once_gone(clock, Box::pin(rewind(stopped(&scratch), setup, to))).await;
    let Entry::Rewound { receipt, .. } = rewound.unwrap().unwrap().entry else {
        panic!("the last line is that of the rewind");
    };
    assert_eq!(*receipt, previewed);
    assert_eq!(receipt.stopped_jobs, []);
    assert_eq!(fs::read_to_string(log).unwrap(), "job\n");
    assert_eq!(
        since_the_resume(&scratch),
        ["session_resumed", "job_ended", "rewind_started", "rewound"]
    );
}
