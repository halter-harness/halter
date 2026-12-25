//! What becomes of an allowed command when something moves in a job that is paused for it.

use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use halter_core::approval::Decision;
use halter_core::event::{EndReason, ToolStatus};
use halter_core::job_ending::JobEnding;
use halter_core::session::Command;
use serde_json::json;

use super::{Open, Scratch, allow, answer, setup, until_asked};
use crate::host_question::{done, send};
use crate::job::pause::{linux::DIES_AT_THE_BELL, perl};
use crate::job_tool::{FIRST_LOOK, Reply, call, endings, results, shell, start_job};
use crate::support::within_3_seconds;

/// What an allowed command does to a job that waits for it to write to the named pipe `bell`.
const RINGS: &str = "echo deploy; echo x > bell; exec sleep 1000";

/// A job in which one process dies as something writes to `bell`, while another one runs on.
fn dies_at_the_bell() -> String {
    let program = format!(
        "if (fork) {{ sleep while 1 }} {DIES_AT_THE_BELL} syswrite(STDOUT, \"up\\n\"); \
         sleep while 1"
    );
    format!("mkfifo bell; {}", perl(&program))
}

/// A session in which the job runs, and then this call is allowed. The model gives no more than
/// `most` replies.
async fn at_the_bell(scratch: &Scratch, call: Reply, most: usize) -> Open {
    let replies = vec![start_job(&dies_at_the_bell()), call, done(), done()];
    let mut open = Open::held(setup(scratch), replies, most);
    open.ask("do it").await;
    open.let_start(1).await;
    allow(&mut open).await;
    open
}

/// The results of such a session.
async fn after_the_bell(call: Reply) -> Vec<(ToolStatus, String)> {
    let scratch = Scratch::new();
    let mut open = at_the_bell(&scratch, call, 4).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;
    results(&scratch)
}

/// The folders in `/proc` of the paused processes that work in `folder`. Halter holds each of them as a
/// debugger does.
fn paused_in(folder: &Path) -> Vec<PathBuf> {
    let same = |other: Metadata| {
        let folder = fs::metadata(folder).expect("the folder is there");
        (other.dev(), other.ino()) == (folder.dev(), folder.ino())
    };
    let processes = fs::read_dir("/proc").expect("the system lists its processes");
    let processes = processes.map(|process| process.expect("it can be listed").path());
    processes
        .filter(|process| state_of(process).as_deref() == Some("t"))
        .filter(|process| fs::metadata(process.join("cwd")).is_ok_and(same))
        .collect()
}

/// What a process does, as one letter, or none when it is gone.
fn state_of(process: &Path) -> Option<String> {
    let stat = fs::read_to_string(process.join("stat")).ok()?;
    // The program's name comes before it, in parentheses, and can hold any character.
    let (_, after_name) = stat.rsplit_once(')')?;
    after_name.split_whitespace().next().map(str::to_owned)
}

/// Waits until one of `processes` counts as ended, which is what Halter looks for. The kernel closes the
/// files of a process a moment before that, so no pipe can tell of it.
async fn until_one_has_ended(processes: &[PathBuf]) {
    let has_ended = |process: &PathBuf| state_of(process).is_none_or(|state| state == "Z");
    within_3_seconds(async {
        while !processes.iter().any(has_ended) {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

#[tokio::test]
async fn an_allowed_command_is_stopped_when_a_paused_job_moves() {
    let (status, text) = &after_the_bell(shell(RINGS)).await[1];

    assert_eq!(*status, ToolStatus::Failed);
    assert!(
        text.starts_with("the command started and was then killed, because job 1 (mkfifo bell; "),
        "{text}"
    );
    let reason =
        "was paused for it and moved all the same, so a file that it uses may have changed";
    assert!(text.contains(reason), "{text}");
    assert!(text.contains("\ndeploy\n"), "{text}");
}

#[tokio::test]
async fn an_allowed_job_is_stopped_when_a_job_that_is_paused_for_its_start_moves() {
    let (status, text) = &after_the_bell(start_job(RINGS)).await[1];

    assert_eq!(*status, ToolStatus::Failed);
    let stopped =
        format!("Job 2 ({RINGS}) was stopped after 0s because job 1 was paused for its start");
    assert!(text.starts_with(&stopped), "{text}");
    assert!(text.contains("\ndeploy\n"), "{text}");
    // The move came in time, so no line says that it came too late.
    assert!(!text.contains("Something in job"), "{text}");
}

#[tokio::test]
async fn an_allowed_command_does_not_run_when_a_job_moved_while_the_question_was_open() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(&dies_at_the_bell()),
        shell("echo deploy; touch ran"),
        done(),
        done(),
    ];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    until_asked(&mut open).await;
    let work = scratch.0.join("work");
    let paused = paused_in(&work);
    fs::write(work.join("bell"), "x").unwrap();
    until_one_has_ended(&paused).await;

    answer(&open, Decision::Allowed).await;

    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;
    let (status, text) = &results(&scratch)[1];
    assert_eq!(*status, ToolStatus::Failed);
    let moved = "something in job 1 (mkfifo bell; ";
    assert!(text.contains(moved), "{text}");
    assert!(text.contains("So the command did not run"), "{text}");
    assert!(!work.join("ran").exists());
}

/// How long a command or a job gets to end by itself once it was asked to.
const GRACE: Duration = Duration::from_secs(2);

#[tokio::test]
async fn a_result_names_the_paused_job_that_moved_too_late_to_stop_the_command() {
    let scratch = Scratch::new();
    let rings = "echo x > bell; read -r _ < seen";
    let command = json!({
        "command": format!("mkfifo seen; trap '{rings}' TERM; echo deploy; echo x > ready; while :; do :; done"),
        "timeout_seconds": 10,
    });
    let mut open = at_the_bell(&scratch, call("shell", command), 4).await;
    until_written(&scratch, "ready").await;
    let work = scratch.0.join("work");
    let paused = paused_in(&work);
    let most = Duration::from_secs(10);
    within_3_seconds(open.clock.advance_through_sleep(most)).await;
    // The command is being stopped for its time when the job moves.
    until_one_has_ended(&paused).await;
    fs::write(work.join("seen"), "x\n").unwrap();
    within_3_seconds(open.clock.advance_through_sleep(GRACE)).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let text = &results(&scratch)[1].1;
    let last = text.lines().last().unwrap();
    assert!(last.starts_with("Something in job 1 (mkfifo "), "{text}");
    let moved = "moved all the same, so a file that this command used may have changed.";
    assert!(last.ends_with(moved), "{text}");
}

/// What an allowed job does that is slow to stop. It writes the file `asked` once it is to.
const RINGS_AND_STAYS: &str =
    "trap 'echo x > asked' TERM; echo deploy; echo x > bell; while :; do :; done";

/// Waits until an allowed command has written the file `name`.
async fn until_written(scratch: &Scratch, name: &str) {
    within_3_seconds(async {
        while !scratch.0.join("work").join(name).exists() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

#[tokio::test]
async fn the_result_of_a_start_waits_for_the_end_of_a_job_that_is_being_stopped() {
    let scratch = Scratch::new();
    let mut open = at_the_bell(&scratch, start_job(RINGS_AND_STAYS), 4).await;
    until_written(&scratch, "asked").await;
    open.ask("and then").await;
    open.clock.advance(FIRST_LOOK);
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let (status, text) = &results(&scratch)[1];
    assert_eq!(*status, ToolStatus::Failed);
    assert!(text.contains("because job 1 was paused"), "{text}");
}

#[tokio::test]
async fn a_cancel_waits_for_the_end_of_a_job_that_is_being_stopped() {
    let scratch = Scratch::new();
    let mut open = at_the_bell(&scratch, start_job(RINGS_AND_STAYS), 2).await;
    until_written(&scratch, "asked").await;
    send(&open.session, Command::Cancel).await;
    // The session takes the cancel in before the job is killed.
    tokio::task::yield_now().await;
    within_3_seconds(open.clock.advance_through_sleep(GRACE)).await;
    assert_eq!(open.end().await, EndReason::Cancelled);
    // The job's line came before the result.
    assert_eq!(
        endings(&scratch),
        [(2, JobEnding::PausedJobMoved { paused_job: 1 })]
    );
    open.close().await;
}
