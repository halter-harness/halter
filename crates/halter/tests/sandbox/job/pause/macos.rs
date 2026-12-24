//! Programs that move in a pause on macOS, where nothing holds a stopped process.

use std::fs;

use halter_core::job_ending::JobEnding;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use super::Running;
use super::perl;
use crate::support::within_3_seconds;

impl Running {
    /// Kills the process whose number the job wrote to the file `number`. On macOS a process has the
    /// same number inside its sandbox and outside.
    fn kill_the_one_in(&self, number: &str) {
        let number = fs::read_to_string(self.file(number)).expect("the job wrote it");
        let process = Pid::from_raw(number.parse().expect("the job wrote a number"));
        kill(process, Signal::SIGKILL).expect("the process is there");
    }
}

#[tokio::test]
async fn halter_hears_of_a_process_that_goes_on_in_a_pause_after_another_one_was_killed() {
    // The death of its parent leaves the group of the second process without anybody to wake it, so
    // the system does.
    let program = perl(
        "if (!fork) { setsid(); if (!fork) { \
             setpgid(0, 0); $SIG{HUP} = \"IGNORE\"; note(\"woken\") while 1 \
         } note(\"parent\", $$); sleep while 1 } \
         sleep while 1",
    );
    let mut running = Running::new(&[&program], &["woken", "parent"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();
    let moved = running.jobs.moved();

    running.kill_the_one_in("parent");

    assert_eq!(within_3_seconds(moved).await, 1);
    within_3_seconds(running.jobs.stop_all(JobEnding::SessionClosed)).await;
}

#[tokio::test]
async fn nothing_runs_on_when_the_first_process_of_a_paused_job_is_killed() {
    let program = perl(
        "if (!fork) { $SIG{TERM} = \"IGNORE\"; note(\"woken\") while 1 } \
         note(\"first\", $$); sleep while 1",
    );
    let mut running = Running::new(&[&program], &["woken", "first"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();
    let moved = running.jobs.moved();
    let written = running.size("woken");

    running.kill_the_one_in("first");

    assert_eq!(within_3_seconds(moved).await, 1);
    let ended = within_3_seconds(running.jobs.next_ended()).await.unwrap();
    assert!(
        matches!(ended.ending, JobEnding::Exited { .. }),
        "{ended:?}"
    );
    assert_eq!(running.size("woken"), written);
}
