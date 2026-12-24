//! What becomes of an allowed command when something moves in a job that is paused for it.

use halter_core::event::{EndReason, ToolStatus};
use halter_core::job_ending::JobEnding;
use halter_core::session::Command;

use super::{Open, Scratch, allow, setup};
use crate::host_question::{done, send};
use crate::job::pause::linux::{DIES_AT_THE_BELL, perl};
use crate::job_tool::{FIRST_LOOK, Reply, endings, results, shell, start_job};
use crate::support::within_3_seconds;

/// What an allowed command does to a job that waits for it to write to the named pipe `bell`.
const RINGS: &str = "echo deploy; echo x > bell; exec sleep 1000";

/// A job in which one process dies as something writes to `bell`, while another one runs on.
fn dies_at_the_bell() -> String {
    let program = format!(
        "if (fork) {{ sleep while 1 }} {DIES_AT_THE_BELL} syswrite(STDOUT, \"up\\n\"); sleep while 1"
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
}

/// What an allowed job does that is slow to stop. It prints `asked` once it is to.
const RINGS_AND_STAYS: &str =
    "trap 'echo asked' TERM; echo deploy; echo x > bell; while :; do :; done";

/// Waits until that job has printed `asked`.
async fn until_asked_to_stop(open: &Open) {
    let printed = || std::fs::read_to_string(open.output_file(2)).unwrap_or_default();
    within_3_seconds(async {
        while !printed().contains("asked") {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

#[tokio::test]
async fn the_result_of_a_start_waits_for_the_end_of_a_job_that_is_being_stopped() {
    let scratch = Scratch::new();
    let mut open = at_the_bell(&scratch, start_job(RINGS_AND_STAYS), 4).await;
    until_asked_to_stop(&open).await;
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
    until_asked_to_stop(&open).await;
    send(&open.session, Command::Cancel).await;
    assert_eq!(open.end().await, EndReason::Cancelled);
    // The job's line came before the result.
    assert_eq!(
        endings(&scratch),
        [(2, JobEnding::PausedJobMoved { paused_job: 1 })]
    );
    open.close().await;
}
