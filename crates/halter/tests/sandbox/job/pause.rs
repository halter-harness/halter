//! Whether everything in a job's sandbox stops when Halter pauses the job, and goes on after it.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;

use halter_core::clock::ManualClock;
use halter_core::job_ending::JobEnding;
use halter_core::jobs::Jobs;
use tokio::sync::MutexGuard;

use super::{ENDLESS_STARTS, LOOK_PAUSE, numbered_job_shell};
use crate::server::Place;
use crate::support::{clock, within_3_seconds};

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
mod macos;

/// A bash function that writes to the file named after its first argument without end, each time
/// from a new process.
const WRITES: &str = "writes() { while :; do bash -c \"echo x >> $1\"; done; };";

/// What the test itself runs to give a paused job the chance to show that something in it still
/// runs. No event says that nothing will happen, and a job that runs writes many times during it.
const LOOK_ON: &str = "for i in $(seq 30); do /bin/sh -c :; done";

/// A command that runs `program` in Perl, which can call the kernel itself. `note` there adds a
/// letter to the file it names first, or the text it names after that.
pub(crate) fn perl(program: &str) -> String {
    format!(
        "exec perl -MPOSIX -e '\
         sub note {{ open(F, \">>\", $_[0]) or die; syswrite(F, $_[1] // \"x\"); close(F) }} \
         {program}'"
    )
}

/// Two jobs or fewer, and the files they write to.
struct Running {
    place: Place,
    jobs: Jobs<ManualClock>,
    clock: ManualClock,
    /// Given back last, once the jobs are dropped.
    _turn: MutexGuard<'static, ()>,
}

impl Running {
    /// Starts these commands as jobs, and waits until each of `files` is written to.
    async fn new(commands: &[&str], files: &[&str]) -> Running {
        let turn = ENDLESS_STARTS.lock().await;
        let place = Place::new();
        let clock = clock();
        let mut jobs = Jobs::new(place.scratch.outputs(), clock.clone());
        for (job, command) in (1..).zip(commands) {
            let shell = numbered_job_shell(&place, job);
            jobs.start(job, format!("{WRITES} {command}"), shell)
                .expect("there is room");
        }
        let running = Running {
            place,
            jobs,
            clock,
            _turn: turn,
        };
        running.all_grow(files).await;
        running
    }

    fn file(&self, name: &str) -> PathBuf {
        self.place.path("work").join(name)
    }

    /// How much is in the file `name`.
    fn size(&self, name: &str) -> u64 {
        fs::metadata(self.file(name)).map_or(0, |file| file.len())
    }

    /// Waits until each of `files` has got longer.
    async fn all_grow(&self, files: &[&str]) {
        let before: Vec<u64> = files.iter().map(|name| self.size(name)).collect();
        within_3_seconds(async {
            for (name, before) in files.iter().zip(before) {
                while self.size(name) <= before {
                    tokio::task::yield_now().await;
                }
            }
        })
        .await;
    }

    /// Checks that nothing is written to `files` for a while.
    fn none_grows(&self, files: &[&str]) {
        let (before, after) = self.looked_on(files);
        assert_eq!(after, before);
    }

    /// Checks that nothing is written to `files` for a while in a pause. macOS lets a process that
    /// was starting its program when it was stopped run that, and then Halter has to hear of it. It
    /// also lets a write end that waited for the disk, of which nobody hears.
    async fn none_grows_unheard(&mut self, files: &[&str]) {
        if cfg!(target_os = "macos") {
            self.looked_on(files);
        }
        let (before, after) = self.looked_on(files);
        if cfg!(target_os = "linux") || within_3_seconds(self.jobs.has_moved()).await.is_none() {
            assert_eq!(after, before);
        }
    }

    /// The sizes of `files` before and after a while.
    fn looked_on(&self, files: &[&str]) -> (Vec<u64>, Vec<u64>) {
        let sizes = || files.iter().map(|name| self.size(name)).collect();
        let before = sizes();
        let looked = Command::new("/bin/sh").args(["-c", LOOK_ON]).status();
        assert!(looked.expect("a shell is there").success());
        (before, sizes())
    }
}

#[tokio::test]
async fn everything_in_every_job_stands_still_during_a_pause_and_goes_on_after_it() {
    let files = ["first", "second", "third", "other"];
    // One of them leaves the session that the job's first process is in.
    let many = "writes first & writes second & \
        perl -MPOSIX -e 'fork and exit; setsid(); exec @ARGV' \
            bash -c 'while :; do bash -c \"echo x >> third\"; done'; wait";
    let mut running = Running::new(&[many, "writes other"], &files).await;

    for _ in 0..3 {
        assert_eq!(within_3_seconds(running.jobs.pause()).await, Ok(vec![1, 2]));
        assert_eq!(running.jobs.paused().collect::<Vec<_>>(), [1, 2]);
        running.none_grows_unheard(&files).await;
        running.jobs.go_on();
        assert_eq!(running.jobs.paused().count(), 0);
        running.all_grow(&files).await;
    }
    within_3_seconds(running.jobs.stop_all(JobEnding::SessionClosed)).await;
}

#[tokio::test]
async fn a_process_that_had_stopped_before_a_pause_stays_stopped_after_it() {
    // Its parent hears of a child that stops.
    let command = perl(
        "my $child = fork; if (!$child) { note(\"stopped\"); kill STOP => $$; note(\"stopped\") } \
         waitpid($child, WUNTRACED); note(\"other\") while 1",
    );
    let mut running = Running::new(&[&command], &["stopped", "other"]).await;

    within_3_seconds(running.jobs.pause()).await.unwrap();
    running.jobs.go_on();
    running.all_grow(&["other"]).await;
    running.none_grows(&["stopped"]);
    within_3_seconds(running.jobs.stop_all(JobEnding::SessionClosed)).await;
}

/// Pauses a job in which a program that holds this many `bytes` starts another one and ends, again
/// and again.
async fn pause_what_always_starts_another(bytes: u32) {
    let hops =
        format!("my $held = \"x\" x {bytes}; while (1) {{ _exit(0) if fork; note(\"hops\") }}");
    let command = format!("({}) & writes other", perl(&hops));
    let mut running = Running::new(&[&command], &["hops", "other"]).await;

    // On macOS nothing may be able to stop it, and then the pause has to fail.
    if running.jobs.pause().await.is_ok() {
        running.none_grows_unheard(&["hops", "other"]).await;
    }
    within_3_seconds(running.jobs.stop_all(JobEnding::SessionClosed)).await;
}

#[tokio::test]
async fn a_program_that_always_starts_another_and_ends_is_not_passed_over() {
    pause_what_always_starts_another(0).await;
}

#[tokio::test]
async fn a_program_that_takes_long_to_start_another_is_not_passed_over() {
    // The system copies more when a process holds more memory.
    pause_what_always_starts_another(10_000_000).await;
}

#[tokio::test]
async fn processes_that_wake_and_stop_in_turn_are_not_passed_over() {
    // Each stops itself only while the other goes on waking it until it has written.
    let command = perl(
        "sub turns { \
             my ($mine, $other, $pid, $ahead) = @_; \
             for (my $turn = 1; ; $turn++) { \
                 note($mine); \
                 kill CONT => $pid until (-s $other // 0) >= $turn + $ahead; \
                 kill STOP => $$ \
             } \
         } \
         my $child = fork; \
         if ($child) { turns(\"one\", \"two\", $child, 0) } \
         else { turns(\"two\", \"one\", getppid, 1) }",
    );
    let mut running = Running::new(&[&command], &["one", "two"]).await;

    // On macOS nothing may be able to stop them, and then the pause has to fail.
    if running.jobs.pause().await.is_ok() {
        running.none_grows_unheard(&["one", "two"]).await;
    }
    within_3_seconds(running.jobs.stop_all(JobEnding::SessionClosed)).await;
}

#[tokio::test]
async fn a_paused_job_that_is_stopped_can_still_end_as_it_wants_to() {
    let ends_well = "trap 'echo x > ended_well; exit' TERM; writes other";
    let mut running = Running::new(&[ends_well], &["other"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();

    running.jobs.stop(1, JobEnding::StoppedByUser);
    let ended = within_3_seconds(running.jobs.next_ended()).await.unwrap();

    assert_eq!(ended.ending, JobEnding::StoppedByUser);
    assert!(running.file("ended_well").exists());
    assert_eq!(running.jobs.pause().await, Ok(Vec::new()));
}

#[tokio::test]
async fn a_paused_job_that_has_to_end_does_not_run_again() {
    let turn = ENDLESS_STARTS.lock().await;
    let mut place = Place::new();
    let hidden = place.path("work/.env");
    fs::write(&hidden, "made up").unwrap();
    place.policy.hidden = vec![hidden.clone()];
    let clock = clock();
    let mut jobs = Jobs::new(place.scratch.outputs(), clock.clone());
    let command = format!("{WRITES} trap 'echo x > heard' TERM CONT; writes other");
    let shell = numbered_job_shell(&place, 1);
    jobs.start(1, command, shell).expect("there is room");
    let mut running = Running {
        place,
        jobs,
        clock,
        _turn: turn,
    };
    running.all_grow(&["other"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();
    let written = running.size("other");

    // The hidden path leads elsewhere now, which the sandbox can't close.
    fs::write(running.file("another"), "made up too").unwrap();
    fs::remove_file(&hidden).unwrap();
    symlink("another", &hidden).unwrap();
    within_3_seconds(running.clock.advance_through_sleep(LOOK_PAUSE)).await;
    let ended = within_3_seconds(running.jobs.next_ended()).await.unwrap();

    assert!(
        matches!(ended.ending, JobEnding::ClosedFileOpened { .. }),
        "{ended:?}"
    );
    assert_eq!(running.size("other"), written);
    assert!(!running.file("heard").exists());
}

#[tokio::test]
async fn a_job_that_ends_as_it_is_paused_is_not_in_the_way_and_its_end_is_told() {
    let mut running = Running::new(&["echo x > other"], &["other"]).await;

    let paused = within_3_seconds(running.jobs.pause()).await;

    // It may have been stopped just before its last process ended.
    if paused == Ok(vec![1]) {
        running.jobs.go_on();
    } else {
        assert_eq!(paused, Ok(Vec::new()));
    }
    let ended = within_3_seconds(running.jobs.next_ended()).await.unwrap();
    assert_eq!(ended.job, 1);
}
