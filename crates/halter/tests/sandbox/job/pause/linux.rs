//! Programs that get in the way of a pause on Linux, by plan or not.

use halter_core::jobs::{NotPaused, Obstacle};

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
fn perl(program: &str) -> String {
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
async fn a_process_that_was_held_as_it_woke_goes_on_after_the_pause() {
    let Calls {
        timer_create,
        timer_settime,
        ..
    } = CALLS;
    // Each is woken every 50 microseconds, so some run again before they are held.
    let program = perl(&format!(
        "fork for 1..3; $SIG{{CONT}} = sub {{}}; \
         my $event = pack(\"x8 l l x48\", SIGCONT, 0); my $timer = pack(\"q\", 0); \
         syscall({timer_create}, 1, $event, $timer) == 0 or die; \
         my $times = pack(\"q4\", 0, 50000, 0, 50000); \
         syscall({timer_settime}, unpack(\"q\", $timer), 0, $times, 0) == 0 or die; \
         my $file = \"woken$$\"; note($file) while 1"
    ));
    let mut running = Running::new(&[&program], &[]).await;
    let work = running.place.path("work");
    let woken = || -> Vec<String> {
        let files = std::fs::read_dir(&work).unwrap();
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        names.filter(|name| name.starts_with("woken")).collect()
    };
    within_3_seconds(async {
        while woken().len() < 8 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    let files = woken();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    for _ in 0..5 {
        // It may take too long, and then all of them go on too.
        let _ = within_3_seconds(running.jobs.pause()).await;
        running.jobs.go_on();
        running.all_grow(&files).await;
    }
    within_3_seconds(running.jobs.close()).await;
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
    let paused = within_3_seconds(running.jobs.pause()).await;
    let obstacle = Obstacle::TooSlow;
    assert_eq!(paused, Err(NotPaused { job: 1, obstacle }));
    running.all_grow(&["other"]).await;
    within_3_seconds(running.jobs.close()).await;
}

#[tokio::test]
async fn a_process_under_a_debugger_stands_still_during_a_pause_and_goes_on_after_it() {
    let Calls { ptrace, wait4, .. } = CALLS;
    // The first process runs the second one as a debugger does, and passes on every signal.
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
    stands_still_in_each_pause(&mut running, "traced").await;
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
    let paused = within_3_seconds(running.jobs.pause()).await;
    let obstacle = Obstacle::CannotBeHeld;
    assert_eq!(paused, Err(NotPaused { job: 1, obstacle }));
    running.all_grow(&["other"]).await;
    within_3_seconds(running.jobs.close()).await;
}
