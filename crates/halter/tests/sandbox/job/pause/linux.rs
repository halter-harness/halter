//! Programs that get in the way of a pause on Linux, by plan or not.

use std::fs;
use std::future::ready;
use std::time::Duration;

use halter_core::job_ending::JobEnding;
use halter_core::jobs::{NotPaused, Obstacle};
use nix::sys::resource::{Resource, getrlimit, setrlimit};
use nix::sys::signal::Signal;

use super::Running;
use crate::support::within_3_seconds;

/// The numbers of the kernel's calls that the programs here make.
struct Calls {
    clone: u32,
    prctl: u32,
    prlimit: u32,
    ptrace: u32,
    timer_create: u32,
    timer_settime: u32,
    wait4: u32,
}

#[cfg(target_arch = "x86_64")]
const CALLS: Calls = Calls {
    clone: 56,
    prctl: 157,
    prlimit: 302,
    ptrace: 101,
    timer_create: 222,
    timer_settime: 223,
    wait4: 61,
};
#[cfg(target_arch = "aarch64")]
const CALLS: Calls = Calls {
    clone: 220,
    prctl: 167,
    prlimit: 261,
    ptrace: 117,
    timer_create: 107,
    timer_settime: 110,
    wait4: 260,
};

/// A command that runs `program` in Perl, which can call the kernel itself. `note` there adds a
/// letter to the file it names.
pub(crate) fn perl(program: &str) -> String {
    format!(
        "exec perl -MPOSIX -e '\
         sub note {{ open(F, \">>\", $_[0]) or die; syswrite(F, \"x\"); close(F) }} {program}'"
    )
}

/// Pauses the one job a few times, and checks that `file` gets longer only between the pauses.
async fn stands_still_in_each_pause(running: &mut Running, file: &str) {
    for _ in 0..3 {
        assert_eq!(within_3_seconds(running.jobs.pause()).await, Ok(vec![1]));
        running.none_grows(&[file]);
        running.jobs.go_on();
        running.all_grow(&[file]).await;
    }
    within_3_seconds(running.jobs.close()).await;
}

#[tokio::test]
async fn a_process_that_has_the_kernel_wake_it_stands_still_during_a_pause() {
    let Calls {
        timer_create,
        timer_settime,
        ..
    } = CALLS;
    // Every 10 milliseconds it is sent SIGCONT, which no other process can stop.
    let program = perl(&format!(
        "$SIG{{CONT}} = sub {{}}; \
         my $event = pack(\"x8 l l x48\", SIGCONT, 0); my $timer = pack(\"q\", 0); \
         syscall({timer_create}, 1, $event, $timer) == 0 or die; \
         my $times = pack(\"q4\", 0, 10000000, 0, 10000000); \
         syscall({timer_settime}, unpack(\"q\", $timer), 0, $times, 0) == 0 or die; \
         note(\"woken\") while 1"
    ));
    let mut running = Running::new(&[&program], &["woken"]).await;
    stands_still_in_each_pause(&mut running, "woken").await;
}

#[tokio::test]
async fn a_job_that_blinds_the_program_that_pauses_it_is_not_taken_for_paused() {
    let prlimit = CALLS.prlimit;
    // The program that pauses started bash, which became this one. From now on it can open no file.
    let program = perl(&format!(
        "my $none = pack(\"Q2\", 0, 0); \
         syscall({prlimit}, getppid(), 7, $none, 0) == 0 or die; \
         note(\"other\") while 1"
    ));
    let mut running = Running::new(&[&program], &["other"]).await;
    let clock = running.clock.clone();
    let (paused, ()) = within_3_seconds(async {
        // Nobody answers. Halter waits for this long.
        tokio::join!(
            running.jobs.pause(),
            clock.advance_through_sleep(Duration::from_secs(3))
        )
    })
    .await;
    let obstacle = Obstacle::TooSlow;
    assert_eq!(paused, Err(NotPaused { job: 1, obstacle }));
    running.all_grow(&["other"]).await;
    within_3_seconds(running.jobs.close()).await;
}

/// Perl code after which the kernel kills the process as soon as somebody writes to the named pipe
/// `bell`. Only `SIGKILL` reaches a process that is held.
pub(crate) const DIES_AT_THE_BELL: &str = "open(BELL, \"+<\", \"bell\") or die; \
    fcntl(BELL, 8, $$ + 0) or die; fcntl(BELL, 10, SIGKILL) or die; \
    fcntl(BELL, F_SETFL, O_RDWR | 020000) or die; note(\"armed\");";

/// Perl code that writes to the file `woken` without end, and that has the kernel send SIGCONT when
/// the parent process dies.
fn woken_by_its_parents_death() -> String {
    let prctl = CALLS.prctl;
    format!(
        "syscall({prctl}, 1, SIGCONT, 0, 0, 0) == 0 or die; $SIG{{CONT}} = sub {{}}; \
         note(\"woken\") while 1"
    )
}

/// Starts `program` in Perl beside a named pipe `bell`, and waits until each of `files` is written
/// to.
async fn beside_a_bell(program: &str, files: &[&str]) -> Running {
    Running::new(&[&format!("mkfifo bell; {}", perl(program))], files).await
}

#[tokio::test]
async fn halter_hears_of_a_process_that_is_killed_in_a_pause_and_nothing_else_moves() {
    let woken = woken_by_its_parents_death();
    let program = format!(
        "if (!fork) {{ if (!fork) {{ {woken} }} {DIES_AT_THE_BELL} sleep while 1 }} \
         note(\"other\") while 1"
    );
    let files = ["woken", "other"];
    let mut running = beside_a_bell(&program, &["woken", "other", "armed"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();
    let moved = running.jobs.moved();

    fs::write(running.file("bell"), "x").unwrap();

    assert_eq!(within_3_seconds(moved).await, 1);
    running.none_grows(&files);
    running.jobs.go_on();
    running.all_grow(&files).await;
    // What was said of that pause doesn't count for the next.
    within_3_seconds(running.jobs.pause()).await.unwrap();
    running.none_grows(&files);
    tokio::select! {
        biased;
        job = running.jobs.moved() => panic!("job {job} did not move again"),
        () = ready(()) => {}
    }
    within_3_seconds(running.jobs.close()).await;
}

#[tokio::test]
async fn a_last_look_finds_a_process_that_was_killed_in_the_pause() {
    let program =
        format!("if (!fork) {{ {DIES_AT_THE_BELL} sleep while 1 }} note(\"other\") while 1");
    let mut running = beside_a_bell(&program, &["other", "armed"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();
    assert_eq!(within_3_seconds(running.jobs.has_moved()).await, None);

    fs::write(running.file("bell"), "x").unwrap();

    within_3_seconds(async { while running.jobs.has_moved().await != Some(1) {} }).await;
    // It is told of once.
    assert_eq!(within_3_seconds(running.jobs.has_moved()).await, None);
    running.jobs.go_on();
    running.all_grow(&["other"]).await;
    within_3_seconds(running.jobs.close()).await;
}

#[tokio::test]
async fn a_move_in_a_job_that_has_ended_since_is_told_of_until_the_pause_is_over() {
    let program = format!("{DIES_AT_THE_BELL} sleep while 1");
    let mut running = beside_a_bell(&program, &["armed"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();

    fs::write(running.file("bell"), "x").unwrap();
    within_3_seconds(running.jobs.next_ended()).await.unwrap();

    assert_eq!(running.jobs.running().count(), 0);
    assert_eq!(running.jobs.paused().collect::<Vec<_>>(), [1]);
    assert_eq!(within_3_seconds(running.jobs.has_moved()).await, Some(1));
    running.jobs.go_on();
    assert_eq!(running.jobs.paused().count(), 0);
}

#[tokio::test]
async fn a_pause_can_take_as_many_files_as_the_system_allows() {
    let (most, highest) = getrlimit(Resource::RLIMIT_NOFILE).unwrap();
    // One file less than the system allows, so that there is something to raise.
    setrlimit(Resource::RLIMIT_NOFILE, most.min(highest - 1), highest).unwrap();
    let limits = "[ \"$(ulimit -Sn)\" != \"$(ulimit -Hn)\" ] && until read -r _ _ _ most highest _ < <(grep 'Max open files' /proc/$PPID/limits) \
                  && [ \"$most\" = \"$highest\" ]; do :; done; echo x > raised";
    let mut running = Running::new(&[limits], &["raised"]).await;
    within_3_seconds(running.jobs.close()).await;
}

#[tokio::test]
async fn nothing_runs_on_when_the_first_process_of_a_paused_job_is_killed() {
    let woken = woken_by_its_parents_death();
    let program = format!("if (!fork) {{ {woken} }} {DIES_AT_THE_BELL} sleep while 1");
    let mut running = beside_a_bell(&program, &["woken", "armed"]).await;
    within_3_seconds(running.jobs.pause()).await.unwrap();
    let moved = running.jobs.moved();
    let written = running.size("woken");

    fs::write(running.file("bell"), "x").unwrap();

    assert_eq!(within_3_seconds(moved).await, 1);
    let ended = within_3_seconds(running.jobs.next_ended()).await.unwrap();
    let signal = Some(Signal::SIGKILL as i32);
    let exit_code = None;
    assert_eq!(ended.ending, JobEnding::Exited { exit_code, signal });
    assert_eq!(running.size("woken"), written);
}

#[tokio::test]
async fn a_pause_fails_for_a_process_that_a_debugger_has() {
    let Calls { ptrace, wait4, .. } = CALLS;
    // The first process runs the second one as a debugger does, and passes on every signal. When it
    // dies, the kernel lets the second one go.
    let program = perl(&format!(
        "my $traced = fork; \
         if (!$traced) {{ \
             syscall({ptrace}, 0, 0, 0, 0) == 0 or die; kill(\"STOP\", $$); note(\"traced\") while 1 \
         }} \
         my ($status, $first) = (pack(\"i\", 0), 1); \
         while (syscall({wait4}, $traced, $status, 0, 0) == $traced) {{ \
             my $stopped = unpack(\"i\", $status); WIFSTOPPED($stopped) or last; \
             syscall({ptrace}, 7, $traced, 0, $first ? 0 : WSTOPSIG($stopped)); $first = 0 \
         }}"
    ));
    let mut running = Running::new(&[&program], &["traced"]).await;
    can_not_be_held(&mut running, "traced").await;
}

/// Checks that the one job can't be paused, and that it runs on after that.
async fn can_not_be_held(running: &mut Running, file: &str) {
    let paused = within_3_seconds(running.jobs.pause()).await;
    let obstacle = Obstacle::CannotBeHeld;
    assert_eq!(paused, Err(NotPaused { job: 1, obstacle }));
    running.all_grow(&[file]).await;
    within_3_seconds(running.jobs.close()).await;
}

#[tokio::test]
async fn a_process_that_waits_for_a_stopped_one_to_start_is_let_go_on_and_paused_again() {
    let clone = CALLS.clone;
    // As after `vfork`, the first process can't stop until the second one runs its program. That
    // one does so once it was stopped and went on.
    let program = perl(&format!(
        "if (syscall({clone}, 0x4000 | SIGCHLD, 0, 0, 0, 0) == 0) {{ \
             my $went_on = 0; $SIG{{CONT}} = sub {{ $went_on = 1 }}; note(\"starts\"); \
             select(undef, undef, undef, 0.001) until $went_on; exec(\"true\") \
         }} \
         note(\"other\") while 1"
    ));
    let mut running = Running::new(&[&program], &["starts"]).await;
    stands_still_in_each_pause(&mut running, "other").await;
}

#[tokio::test]
async fn a_pause_fails_for_a_process_that_hides_from_debuggers() {
    let prctl = CALLS.prctl;
    let program = perl(&format!(
        "syscall({prctl}, 4, 0, 0, 0, 0) == 0 or die; \
         note(\"other\") while 1"
    ));
    let mut running = Running::new(&[&program], &["other"]).await;
    can_not_be_held(&mut running, "other").await;
}
