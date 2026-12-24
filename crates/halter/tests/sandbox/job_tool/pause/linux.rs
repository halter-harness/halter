//! What becomes of an allowed command when something moves in a job that is paused for it.

use halter_core::event::{EndReason, ToolStatus};

use super::{Open, Scratch, allow, setup};
use crate::host_question::done;
use crate::job::pause::linux::{DIES_AT_THE_BELL, perl};
use crate::job_tool::{Reply, results, shell, start_job};

/// What an allowed command does to a job that waits for it to write to the named pipe `bell`.
const RINGS: &str = "echo deploy; echo x > bell; exec sleep 1000";

/// A job in which one process dies as something writes to `bell`, while another one runs on.
fn dies_at_the_bell() -> String {
    let program = format!(
        "if (fork) {{ sleep while 1 }} {DIES_AT_THE_BELL} syswrite(STDOUT, \"up\\n\"); sleep while 1"
    );
    format!("mkfifo bell; {}", perl(&program))
}

/// The results of a session in which the job runs, and then this call is allowed.
async fn after_the_bell(call: Reply) -> Vec<(ToolStatus, String)> {
    let scratch = Scratch::new();
    let replies = vec![start_job(&dies_at_the_bell()), call, done(), done()];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    allow(&mut open).await;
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
    let (_, text) = &after_the_bell(start_job(RINGS)).await[1];

    assert!(
        text.starts_with(&format!(
            "Job 2 ({RINGS}) could not start: job 1 (mkfifo bell; "
        )),
        "{text}"
    );
    assert!(text.contains("moved all the same"), "{text}");
}
