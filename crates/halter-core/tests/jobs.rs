//! Runs background jobs with a plain shell, with a test clock standing in for time.

#[path = "fixtures/on_a_thread.rs"]
mod on_a_thread;

use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::job_ending::JobEnding;
use halter_core::jobs::{EndedJob, Jobs, MOST_AT_ONCE, job_output_file};
use halter_core::tool::job_output::JobOutput;
use halter_core::tool::output_file::{OutputFolder, OutputLimits};
use halter_core::tool::shell::Shell;

use crate::on_a_thread::on_a_thread;

/// A workspace with a session folder in it, removed when the test ends.
struct Place {
    root: PathBuf,
    clock: ManualClock,
}

impl Place {
    fn new() -> Place {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("halter-jobs-test-{}-{count}", std::process::id());
        let root = std::env::temp_dir().join(name);
        fs::create_dir_all(root.join("session")).expect("the temporary folder is writable");
        let start = "2027-01-10T09:00:00Z".parse().expect("the time is valid");
        Place {
            root,
            clock: ManualClock::new(start),
        }
    }

    fn outputs(&self) -> OutputFolder {
        OutputFolder::new(&self.root.join("session"), OutputLimits::DEFAULT)
    }

    fn jobs(&self) -> Jobs<ManualClock> {
        Jobs::new(self.outputs(), self.clock.clone())
    }

    fn shell(&self) -> Shell {
        Shell::new(self.root.clone(), Vec::new(), self.outputs())
    }

    fn start(&self, jobs: &mut Jobs<ManualClock>, job: u32, command: &str) -> JobOutput {
        jobs.start(job, command.to_owned(), self.shell())
            .expect("there is room for a job")
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        // A folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Fails the test instead of hanging it. No result depends on the real time.
async fn within_3_seconds<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the jobs should be done within 3 seconds")
}

async fn next_ended(jobs: &mut Jobs<ManualClock>) -> EndedJob {
    within_3_seconds(jobs.next_ended())
        .await
        .expect("a job was running")
}

fn exited(code: i32) -> JobEnding {
    JobEnding::Exited {
        exit_code: Some(code),
        signal: None,
    }
}

#[tokio::test]
async fn a_job_that_ends_by_itself_tells_how_and_keeps_its_output() {
    let place = Place::new();
    let mut jobs = place.jobs();
    let output = place.start(&mut jobs, 3, "echo out; echo err >&2; exit 4");
    assert_eq!(jobs.running().collect::<Vec<_>>(), [3]);

    let ended = next_ended(&mut jobs).await;

    assert_eq!((ended.job, ended.ending), (3, exited(4)));
    assert_eq!(ended.command, "echo out; echo err >&2; exit 4");
    assert_eq!(ended.ran, Some(Duration::ZERO));
    assert_eq!(ended.network, None);
    assert_eq!(output.take_unseen().text, "out\nerr\n");
    assert_eq!(ended.output.bytes(), 8);
    let file = place.root.join("session").join(job_output_file(3));
    assert_eq!(fs::read_to_string(file).unwrap(), "out\nerr\n");
    assert_eq!(jobs.running().count(), 0);
    assert!(jobs.output(3).is_none());
    assert!(within_3_seconds(jobs.next_ended()).await.is_none());
}

#[tokio::test]
async fn whoever_does_not_wait_hears_of_an_end_too() {
    let place = Place::new();
    let mut jobs = place.jobs();
    assert!(jobs.next_ended_already().is_none());
    place.start(&mut jobs, 1, "exit 4");

    let ended = within_3_seconds(async {
        loop {
            match jobs.next_ended_already() {
                Some(ended) => return ended,
                None => tokio::task::yield_now().await,
            }
        }
    });

    assert_eq!(ended.await.ending, exited(4));
    assert!(jobs.next_ended_already().is_none());
}

#[tokio::test]
async fn a_job_prints_while_it_runs_and_ends_as_what_stopped_it() {
    let place = Place::new();
    let mut jobs = place.jobs();
    place.start(&mut jobs, 1, "echo up; exec sleep 60");
    let output = jobs.output(1).expect("the job runs").clone();
    within_3_seconds(output.printed()).await;
    assert_eq!(output.take_unseen().text, "up\n");
    place.clock.advance(Duration::from_secs(192));
    // The job sleeps with the machine.
    place.clock.advance_asleep(Duration::from_hours(8));
    assert_eq!(jobs.ran(1), Some(Duration::from_secs(192)));

    assert!(jobs.stop(1, JobEnding::StoppedByModel));
    assert!(jobs.stop(1, JobEnding::StoppedByUser));
    let ended = next_ended(&mut jobs).await;

    assert_eq!(ended.ending, JobEnding::StoppedByModel);
    assert_eq!(ended.ran, Some(Duration::from_secs(192)));
    assert_eq!(jobs.ran(1), None);
    assert!(!jobs.stop(1, JobEnding::StoppedByModel));
}

#[tokio::test]
async fn a_job_that_ignores_a_stop_is_killed_two_seconds_later() {
    let place = Place::new();
    let mut jobs = place.jobs();
    let output = place.start(
        &mut jobs,
        1,
        "trap 'echo asked; : > asked' TERM; echo up; while :; do :; done",
    );
    within_3_seconds(output.printed()).await;

    jobs.stop(1, JobEnding::StoppedByUser);
    let (ended, ()) = tokio::join!(next_ended(&mut jobs), async {
        // The time runs only once the job has had its chance to answer.
        while !place.root.join("asked").exists() {
            tokio::task::yield_now().await;
        }
        place
            .clock
            .advance_through_sleep(Duration::from_secs(2))
            .await;
    });

    assert_eq!(ended.ending, JobEnding::StoppedByUser);
    assert_eq!(output.take_unseen().text, "up\nasked\n");
}

#[tokio::test]
async fn a_close_that_was_given_up_loses_no_job() {
    let place = Place::new();
    let mut jobs = place.jobs();
    let stubborn = "trap '' TERM; echo up; while :; do :; done";
    let output = place.start(&mut jobs, 1, stubborn);
    place.start(&mut jobs, 2, "sleep 1000");
    within_3_seconds(output.printed()).await;

    within_3_seconds(async {
        while jobs.running().count() == 2 {
            tokio::select! {
                biased;
                _ = jobs.stop_all(JobEnding::SessionClosed) => panic!("job 1 ends only when it is killed"),
                () = tokio::task::yield_now() => {}
            }
        }
    })
    .await;
    assert_eq!(next_ended(&mut jobs).await.job, 2);

    let time = place.clock.advance_through_sleep(Duration::from_secs(2));
    let (rest, ()) =
        within_3_seconds(async { tokio::join!(jobs.stop_all(JobEnding::SessionClosed), time) })
            .await;
    let rest: Vec<u32> = rest.iter().map(|ended| ended.job).collect();
    assert_eq!(rest, [1]);
}

#[tokio::test]
async fn a_signal_from_elsewhere_and_a_job_that_cannot_start_are_told_apart() {
    let place = Place::new();
    let mut jobs = place.jobs();
    place.start(&mut jobs, 1, "kill -KILL $$");
    let killed = JobEnding::Exited {
        exit_code: None,
        signal: Some(9),
    };
    assert_eq!(next_ended(&mut jobs).await.ending, killed);

    let nowhere = Shell::new(place.root.join("nowhere"), Vec::new(), place.outputs());
    jobs.start(2, "true".to_owned(), nowhere).unwrap();
    let ended = next_ended(&mut jobs).await;
    let JobEnding::FailedToStart { reason } = ended.ending else {
        panic!("the job started in a folder that is not there");
    };
    assert!(reason.contains("No such file"), "{reason}");
    assert_eq!(ended.ran, None);
}

#[tokio::test]
async fn a_job_too_many_is_refused_with_those_that_run() {
    let place = Place::new();
    let mut jobs = place.jobs();
    let most = u32::try_from(MOST_AT_ONCE).unwrap();
    for job in 1..=most {
        assert_eq!(jobs.check_room(), Ok(()));
        place.start(&mut jobs, job, &format!("exec sleep {}", 60 + job));
    }

    let refused = jobs
        .start(most + 1, "true".to_owned(), place.shell())
        .unwrap_err();

    assert_eq!(jobs.check_room(), Err(refused.clone()));
    assert_eq!(
        refused.to_string(),
        "5 jobs are running, and no more can run at once: job 1 (sleep 61), job 2 (sleep 62), \
         job 3 (sleep 63), job 4 (sleep 64), job 5 (sleep 65)"
            .replace("(sleep", "(exec sleep")
    );
    jobs.stop(2, JobEnding::StoppedByUser);
    assert_eq!(next_ended(&mut jobs).await.job, 2);
    assert_eq!(jobs.check_room(), Ok(()));
    within_3_seconds(jobs.stop_all(JobEnding::SessionClosed)).await;
}

#[tokio::test]
async fn closing_stops_every_job_and_tells_of_each() {
    let place = Place::new();
    let mut jobs = place.jobs();
    for job in [1, 2] {
        let output = place.start(&mut jobs, job, "echo up; exec sleep 60");
        within_3_seconds(output.printed()).await;
    }

    let mut ended: Vec<(u32, JobEnding)> =
        within_3_seconds(jobs.stop_all(JobEnding::SessionClosed))
            .await
            .into_iter()
            .map(|ended| (ended.job, ended.ending))
            .collect();

    ended.sort_by_key(|(job, _)| *job);
    let closed = JobEnding::SessionClosed;
    assert_eq!(ended, [(1, closed.clone()), (2, closed)]);
}

#[tokio::test]
async fn dropping_the_jobs_kills_them() {
    let place = Place::new();
    let mut jobs = place.jobs();
    let held = place.root.join("held");
    let made = std::process::Command::new("mkfifo").arg(&held).status();
    assert!(made.unwrap().success());
    let reading = on_a_thread(move || fs::read_to_string(held).unwrap());
    // The test's end of the pipe closes once no process has the other end.
    let output = place.start(
        &mut jobs,
        1,
        "exec 3> held; trap '' TERM; echo held >&3; echo up; while :; do :; done",
    );
    within_3_seconds(output.printed()).await;

    drop(jobs);

    assert_eq!(within_3_seconds(reading).await.unwrap(), "held\n");
}

#[tokio::test]
async fn a_job_that_fills_the_disk_is_stopped() {
    let place = Place::new();
    let mut jobs = place.jobs();
    let looks = AtomicU32::new(0);
    let shell = place.shell().told_of_free_space(move |_| {
        let is_first = looks.fetch_add(1, Ordering::Relaxed) == 0;
        Some(if is_first { 50_000_000_000 } else { 1_000 })
    });
    jobs.start(1, "exec sleep 60".to_owned(), shell)
        .expect("there is room for a job");
    let time = place.clock.advance_through_sleep(Duration::from_secs(1));

    let (ended, ()) = tokio::join!(next_ended(&mut jobs), time);
    assert_eq!(ended.ending, JobEnding::DiskLimit);
}
