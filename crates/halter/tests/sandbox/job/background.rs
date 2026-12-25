//! What becomes of the processes of background jobs in their sandboxes when they are stopped, when
//! their session closes or is dropped and when Halter is killed.
//!
//! Each process holds a named pipe open, whose reader sees its end once the last one is gone.

use std::io::{BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use halter_core::clock::SystemClock;
use halter_core::job_ending::JobEnding;
use halter_core::jobs::Jobs;

use super::{ENDLESS_STARTS, numbered_job_shell};
use crate::server::Place;
use crate::support::{Scratch, within_3_seconds};

#[cfg(target_os = "macos")]
mod macos;

/// Tells this program that it stands in for a Halter that is to be killed.
const STAND_IN: &str = "HALTER_TEST_STANDS_IN";

/// Starts a process that leaves the job's session, so no signal to its group reaches it.
const LEAVES_THE_SESSION: &str = "exec 3> held; \
    perl -MPOSIX -e 'fork and exit; setsid(); print STDERR \"left\\n\"; \
        sleep 600' 2>&3; \
    sleep 600";

/// Starts a process that is stopped, which takes no signal but SIGKILL and SIGCONT.
const HOLDS_A_STOPPED_PROCESS: &str = "exec 3> held; \
    sleep 600 & kill -STOP $!; echo stopped >&3; sleep 600";

/// Starts a program that leaves the job's session too, takes no SIGTERM, and starts its successor and
/// ends, again and again. It ends by itself once the test's folder is gone.
const STARTS_SUCCESSORS: &str = "exec 3> held; \
    perl -MPOSIX -e '$SIG{TERM} = \"IGNORE\"; fork and exit; setsid(); print STDERR \"left\\n\"; \
        while (-e \"held\") { _exit(0) if fork }' 2>&3";

/// Starts a process that leaves the job's session, and says so with the file `left`.
const HAS_A_CHILD_THAT_LEFT: &str = "exec 3> held; \
    exec perl -MPOSIX -e 'if (!fork) { setsid(); open(F, \">\", \"left\") } sleep 600'";

/// Makes the named pipe at `path`, and passes on each line that is written to it. The channel
/// closes once every process that held the pipe open is gone.
fn lines_of_pipe(path: &Path) -> Receiver<String> {
    let made = Command::new("mkfifo").arg(path).status();
    assert!(made.expect("mkfifo is installed").success());
    let (send, lines) = channel();
    let path = path.to_owned();
    // It ends with the pipe's last writer.
    thread::spawn(move || {
        let pipe = std::fs::File::open(path).expect("the named pipe is there");
        for line in BufReader::new(pipe).lines() {
            if send.send(line.expect("the line is text")).is_err() {
                return;
            }
        }
    });
    lines
}

/// Waits until both jobs hold the pipe with the process they are named after.
fn both_hold_it(lines: &Receiver<String>) {
    let mut said = [(); 2].map(|()| {
        lines
            .recv_timeout(Duration::from_secs(3))
            .expect("both jobs come up within 3 seconds")
    });
    said.sort();
    assert_eq!(said, ["left", "stopped"]);
}

/// Waits until no process holds the pipe any more.
fn nothing_holds_it(lines: &Receiver<String>) {
    let next = lines.recv_timeout(Duration::from_secs(3));
    assert_eq!(
        next,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected),
        "a process of a job is left"
    );
}

fn jobs_in(place: &Place) -> Jobs<SystemClock> {
    let mut jobs = Jobs::new(place.scratch.outputs(), SystemClock);
    for (job, command) in [(1, LEAVES_THE_SESSION), (2, HOLDS_A_STOPPED_PROCESS)] {
        jobs.start(job, command.to_owned(), numbered_job_shell(place, job))
            .expect("there is room for two jobs");
    }
    jobs
}

/// A program that the test started, which is killed when the test ends early.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        // It fails when the process is gone already.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs the jobs in the folder that the test made, until it is killed.
#[tokio::main(flavor = "current_thread")]
async fn stand_in_for_halter(root: PathBuf) {
    let place = Place::in_scratch(Scratch::of_another_process(root));
    let mut jobs = jobs_in(&place);
    let ended = jobs.next_ended().await;
    panic!("a job ended by itself: {ended:?}");
}

/// Pauses a job in the folder that the test made, says so in the named pipe `paused`, and then does
/// nothing until it is killed.
#[tokio::main(flavor = "current_thread")]
async fn stand_in_for_halter_in_a_pause(root: PathBuf) {
    let place = Place::in_scratch(Scratch::of_another_process(root));
    let mut jobs = Jobs::new(place.scratch.outputs(), SystemClock);
    let shell = numbered_job_shell(&place, 1);
    jobs.start(1, HAS_A_CHILD_THAT_LEFT.to_owned(), shell)
        .expect("there is room");
    let left = place.path("work/left");
    within_3_seconds(async {
        while !left.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    let paused = within_3_seconds(jobs.pause()).await;
    paused.expect("the job can be paused");
    std::fs::write(place.path("paused"), "paused\n").expect("the test reads the pipe");
    std::future::pending::<()>().await;
}

/// Runs the test `name` once more in a process of its own, where it stands in for a Halter whose jobs
/// are in `place`.
fn stand_in_running(name: &str, place: &Place) -> Started {
    let halter = Command::new(std::env::current_exe().expect("the test is a program"))
        .args(["--exact", name, "--nocapture"])
        .env(STAND_IN, place.path(""))
        .stdout(Stdio::null())
        .spawn();
    Started(halter.expect("the test's program starts"))
}

#[test]
fn no_process_of_a_job_is_left_when_halter_is_killed() {
    if let Some(root) = std::env::var_os(STAND_IN) {
        return stand_in_for_halter(root.into());
    }
    let place = Place::new();
    let lines = lines_of_pipe(&place.path("work/held"));
    let name = "job::background::no_process_of_a_job_is_left_when_halter_is_killed";
    let mut halter = stand_in_running(name, &place);
    both_hold_it(&lines);

    halter.0.kill().unwrap();

    let status = halter.0.wait().unwrap();
    assert_eq!(status.signal(), Some(9));
    nothing_holds_it(&lines);
}

#[test]
fn no_process_of_a_paused_job_is_left_when_halter_is_killed() {
    if let Some(root) = std::env::var_os(STAND_IN) {
        return stand_in_for_halter_in_a_pause(root.into());
    }
    let place = Place::new();
    let lines = lines_of_pipe(&place.path("work/held"));
    let paused = lines_of_pipe(&place.path("paused"));
    let name = "job::background::no_process_of_a_paused_job_is_left_when_halter_is_killed";
    let mut halter = stand_in_running(name, &place);
    let said = paused.recv_timeout(Duration::from_secs(3));
    assert_eq!(said.as_deref(), Ok("paused"));

    halter.0.kill().unwrap();

    nothing_holds_it(&lines);
}

#[tokio::test]
async fn no_process_of_a_job_is_left_once_it_was_stopped_or_its_session_closed() {
    let place = Place::new();
    let lines = lines_of_pipe(&place.path("work/held"));
    let mut jobs = jobs_in(&place);
    let lines = tokio::task::spawn_blocking(|| {
        both_hold_it(&lines);
        lines
    });
    // The jobs need this thread, so the pipe is read on another one.
    let lines = lines.await.unwrap();

    assert!(jobs.stop(1, JobEnding::StoppedByUser));
    let stopped = within_3_seconds(jobs.next_ended()).await.unwrap();
    let closed = within_3_seconds(jobs.stop_all(JobEnding::SessionClosed)).await;

    assert_eq!((stopped.job, stopped.ending), (1, JobEnding::StoppedByUser));
    let closed: Vec<_> = closed
        .into_iter()
        .map(|job| (job.job, job.ending))
        .collect();
    assert_eq!(closed, [(2, JobEnding::SessionClosed)]);
    nothing_holds_it(&lines);
}

#[tokio::test]
async fn no_process_of_a_job_is_left_once_the_jobs_were_dropped() {
    let place = Place::new();
    let lines = lines_of_pipe(&place.path("work/held"));
    let jobs = jobs_in(&place);
    let lines = tokio::task::spawn_blocking(|| {
        both_hold_it(&lines);
        lines
    });
    let lines = lines.await.unwrap();

    drop(jobs);

    // The jobs end on this thread, so the pipe is read on another one.
    let gone = tokio::task::spawn_blocking(move || nothing_holds_it(&lines));
    gone.await.unwrap();
}

#[tokio::test]
async fn a_program_that_always_starts_its_successor_ends_with_its_job() {
    ends_with_its_job(STARTS_SUCCESSORS).await;
}

#[tokio::test]
async fn such_a_program_ends_beside_hundreds_of_others() {
    // They take no SIGTERM either, so the search at the end has to kill them all.
    let others = "(trap '' TERM; for other in {1..200}; do sleep 600 & done) > held";
    ends_with_its_job(&format!("{others}; {STARTS_SUCCESSORS}")).await;
}

/// Runs `command`, which writes "left" to the pipe `held`, in a job that goes on after it. Checks that
/// nothing that holds the pipe outlives the job.
async fn ends_with_its_job(command: &str) {
    let _turn = ENDLESS_STARTS.lock().await;
    let place = Place::new();
    let lines = lines_of_pipe(&place.path("work/held"));
    let mut jobs = Jobs::new(place.scratch.outputs(), SystemClock);
    let shell = numbered_job_shell(&place, 1);
    jobs.start(1, format!("{command}; sleep 600"), shell)
        .expect("there is room");
    let lines = tokio::task::spawn_blocking(|| {
        let said = lines.recv_timeout(Duration::from_secs(3));
        assert_eq!(said.as_deref(), Ok("left"));
        lines
    });
    let lines = lines.await.expect("the job says that it runs");

    within_3_seconds(jobs.stop_all(JobEnding::SessionClosed)).await;

    nothing_holds_it(&lines);
}
