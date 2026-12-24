//! Programs that move in a pause on macOS, where an alarm kills a stopped process.

use halter_core::job_ending::JobEnding;

use super::Running;
use crate::support::within_3_seconds;

/// A command that runs `program` in Perl. `note` there adds a letter to the file it names, and
/// `live_on` keeps the process alive only for as long as it runs.
fn perl(program: &str) -> String {
    format!(
        "exec perl -MPOSIX -MTime::HiRes=ualarm -e '\
         sub note {{ open(F, \">>\", $_[0]) or die; syswrite(F, \"x\"); close(F) }} \
         sub live_on {{ while (1) {{ ualarm(300000); note(\"alive\") }} }} {program}'"
    )
}

#[tokio::test]
async fn halter_hears_of_a_process_that_goes_on_in_a_pause_after_another_one_was_killed() {
    // The death of its parent leaves the group of the second process without anybody to wake it, so
    // the system does.
    let program = perl(
        "if (!fork) { setsid(); if (!fork) { \
             setpgid(0, 0); $SIG{HUP} = \"IGNORE\"; note(\"woken\") while 1 \
         } live_on() } \
         sleep while 1",
    );
    let mut running = Running::new(&[&program], &["woken", "alive"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();

    assert_eq!(within_3_seconds(running.jobs.moved()).await, 1);
    within_3_seconds(running.jobs.stop_all(JobEnding::SessionClosed)).await;
}

#[tokio::test]
async fn nothing_runs_on_when_the_first_process_of_a_paused_job_is_killed() {
    let program = perl("if (!fork) { $SIG{TERM} = \"IGNORE\"; note(\"woken\") while 1 } live_on()");
    let mut running = Running::new(&[&program], &["woken", "alive"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();
    let written = running.size("woken");

    assert_eq!(within_3_seconds(running.jobs.moved()).await, 1);
    let ended = within_3_seconds(running.jobs.next_ended()).await.unwrap();
    assert!(
        matches!(ended.ending, JobEnding::Exited { .. }),
        "{ended:?}"
    );
    assert_eq!(running.size("woken"), written);
}
