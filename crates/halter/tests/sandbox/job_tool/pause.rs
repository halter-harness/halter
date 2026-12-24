//! When a session pauses its background jobs, and what the model reads of that.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use halter_core::approval::Decision;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, ToolStatus};
use halter_core::grant_use::GrantUse;
use halter_core::job_ending::JobEnding;
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::resume::{ResumeDecision, ResumeSetup, resume};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, SessionError, SessionSetup};
use halter_core::when_asked::WhenAsked;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::json;

use super::killed::stopped;
use super::{Open, call, completed, endings, results, shell, start_job, with_jobs};
use crate::host_question::{Scratch, done, resume_setup, send};
use crate::support::within_3_seconds;

#[cfg(target_os = "linux")]
mod linux;

/// A job that writes to the file `log` without end.
const WRITES: &str = "echo up; while :; do echo x >> log; done";

/// A command that says whether the job wrote while it looked. A job that runs writes many times
/// during it.
const LOOKS: &str = "before=$(wc -c < log); for i in $(seq 20); do \
    [ \"$before\" = \"$(wc -c < log)\" ] || { echo written; break; }; done; \
    [ \"$before\" = \"$(wc -c < log)\" ] && echo still";

/// A command that ends once the job has written.
const WAITS: &str = "before=$(wc -c < log); while [ \"$before\" = \"$(wc -c < log)\" ]; do :; done; \
    echo written";

/// The session's setup, whose rule asks before an `echo deploy`.
pub(super) fn setup(scratch: &Scratch) -> SessionSetup<ManualClock> {
    let policy = Policy {
        rules: vec![SourcedRule {
            rule: PolicyRule::Ask(vec!["echo".to_owned(), "deploy".to_owned()]),
            from: PathBuf::from("/home/example/policy.toml"),
        }],
        ..Policy::default()
    };
    with_jobs(scratch.setup(policy))
}

/// Allows the next command that is asked about.
pub(super) async fn allow(open: &mut Open) {
    let asked = open
        .line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    let Entry::ApprovalRequested { call_id, .. } = asked else {
        panic!("{asked:?}");
    };
    let decision = Decision::Allowed;
    send(&open.session, Command::Decide { call_id, decision }).await;
}

/// Waits until the job that runs [`WRITES`] writes again.
async fn writes_on(scratch: &Scratch) {
    let size = || fs::metadata(scratch.0.join("work/log")).map_or(0, |log| log.len());
    let before = size();
    within_3_seconds(async {
        while size() == before {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

fn paused_line(jobs: &str) -> String {
    format!(
        "Halter paused {jobs} until this command had ended. If it hung, it may have waited for a \
         lock that a paused job holds."
    )
}

#[tokio::test]
async fn jobs_stand_still_under_a_command_that_the_user_allowed_and_under_no_other() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(WRITES),
        shell(&format!("echo deploy; {LOOKS}")),
        shell(WAITS),
        done(),
        done(),
    ];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    allow(&mut open).await;
    assert_eq!(open.end().await, EndReason::Completed);
    writes_on(&scratch).await;
    open.close().await;

    let results = completed(&scratch);
    let paused = paused_line(&format!("job 1 ({WRITES})"));
    assert_eq!(results[1], format!("exit code 0\ndeploy\nstill\n{paused}"));
    assert_eq!(results[2], "exit code 0\nwritten\n");
}

#[tokio::test]
async fn a_job_that_the_user_stops_during_an_allowed_command_stands_still_until_that_has_ended() {
    let scratch = Scratch::new();
    let traps = "trap 'echo x >> log; exit' TERM; echo up; while :; do echo x >> log; done";
    let command = format!("echo deploy; echo hi > began; read -r word < gate; {LOOKS}");
    let replies = vec![start_job(traps), shell(&command), done(), done()];
    let mut open = Open::with(setup(&scratch), replies);
    let gate = scratch.0.join("work/gate");
    nix::unistd::mkfifo(&gate, nix::sys::stat::Mode::S_IRWXU).unwrap();
    open.ask("do it").await;
    open.let_start(1).await;
    allow(&mut open).await;
    let began = scratch.0.join("work/began");
    within_3_seconds(async {
        while !began.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    send(&open.session, Command::StopJob(1)).await;
    // A message comes back as a line, so the stop before it has been read by then.
    send(&open.session, Command::Message("and then".to_owned())).await;
    open.line(|entry| matches!(entry, Entry::UserMessage { .. }))
        .await;
    fs::write(&gate, "go\n").unwrap();
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    assert!(completed(&scratch)[1].starts_with("exit code 0\ndeploy\nstill\n"));
    assert_eq!(endings(&scratch), [(1, JobEnding::StoppedByUser)]);
}

#[tokio::test]
async fn jobs_stand_still_under_a_command_with_a_credential() {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch);
    let free = BTreeMap::from([("CI_TOKEN".to_owned(), GrantUse::Free)]);
    let granted = ["CI_TOKEN".to_owned()];
    let value = [("CI_TOKEN".into(), "made-up-token-0123456789".into())];
    setup.os_sandbox = setup.os_sandbox.map(|sandbox| {
        let granted = sandbox.granting(&granted, value, &free, &[]);
        granted.expect("the credential can be granted")
    });
    let with_grant = json!({"command": LOOKS, "grants": ["CI_TOKEN"]});
    let replies = vec![start_job(WRITES), call("shell", with_grant), done(), done()];
    let mut open = Open::with(setup, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    writes_on(&scratch).await;
    open.close().await;

    let result = &completed(&scratch)[1];
    assert!(
        result.starts_with("exit code 0\nstill\nHalter paused job 1"),
        "{result}"
    );
}

#[tokio::test]
async fn a_command_that_the_setting_allows_pauses_nothing() {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch);
    setup.when_asked = WhenAsked::Allow;
    let command = format!("echo deploy; {WAITS}");
    let replies = vec![start_job(WRITES), shell(&command), done(), done()];
    let mut open = Open::with(setup, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;

    assert_eq!(completed(&scratch)[1], "exit code 0\ndeploy\nwritten\n");
}

#[tokio::test]
async fn an_allowed_start_pauses_the_other_jobs_until_it_returns() {
    let scratch = Scratch::new();
    let second = format!("echo deploy; {LOOKS}; echo up; exec sleep 1000");
    let replies = vec![
        start_job(WRITES),
        start_job(&second),
        shell(WAITS),
        done(),
        done(),
    ];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    allow(&mut open).await;
    open.let_start(1).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let results = completed(&scratch);
    let paused = paused_line(&format!("job 1 ({WRITES})"));
    let expected = format!("job-2.txt:\ndeploy\nstill\nup\n{paused}");
    assert!(results[1].ends_with(&expected), "{}", results[1]);
    assert_eq!(results[2], "exit code 0\nwritten\n");
}

#[tokio::test]
async fn jobs_go_on_when_an_allowed_command_does_not_run_after_all() {
    let scratch = Scratch::new();
    let script = scratch.0.join("work/deploy.sh");
    fs::write(&script, "echo one\n").unwrap();
    let replies = vec![
        start_job(WRITES),
        shell("echo deploy; bash deploy.sh"),
        shell(WAITS),
        done(),
        done(),
    ];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    open.line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    fs::write(&script, "echo two\n").unwrap();
    let call_id = "call_1".to_owned();
    let decision = Decision::Allowed;
    send(&open.session, Command::Decide { call_id, decision }).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let results = results(&scratch);
    assert_eq!(
        results[1].0,
        ToolStatus::RefusedByBoundary,
        "{}",
        results[1].1
    );
    let looked = (ToolStatus::Completed, "exit code 0\nwritten\n".to_owned());
    assert_eq!(results[2], looked);
}

/// The processes whose command line holds `word`, the oldest first.
fn all_with(word: &str) -> Vec<Pid> {
    let listed = std::process::Command::new("pgrep")
        .args(["-f", word])
        .output();
    let listed = listed.expect("pgrep is installed").stdout;
    let mut all: Vec<i32> = String::from_utf8_lossy(&listed)
        .lines()
        .map(|line| line.parse().expect("each line is a number"))
        .collect();
    all.sort_unstable();
    assert_ne!(all, [0; 0]);
    all.into_iter().map(Pid::from_raw).collect()
}

/// Stops from outside the sandbox every process whose command line holds `word`, and waits until
/// they stand still. Until then Halter's program inside could begin a pause and find the others
/// stopped, which it leaves as they are when the pause ends.
async fn stop_all(word: &str) {
    for process in all_with(word) {
        kill(process, Signal::SIGSTOP).expect("it is still there");
        let stands_still = || {
            let state = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &process.to_string()])
                .output();
            state.expect("ps is installed").stdout.starts_with(b"T")
        };
        within_3_seconds(async {
            while !stands_still() {
                tokio::task::yield_now().await;
            }
        })
        .await;
    }
}

/// Lets them go on, Halter's program inside after all that it started, for the same reason.
fn wake_all(word: &str) {
    for process in all_with(word).into_iter().rev() {
        kill(process, Signal::SIGCONT).expect("it is still there");
    }
}

#[tokio::test]
async fn a_cancel_during_the_pause_keeps_the_command_from_running() {
    let scratch = Scratch::new();
    // The word is in the command lines of the job's own processes and of no other test's.
    let word = format!("slow-{}", std::process::id());
    let command = format!("echo up; while :; do echo {word} >> log; done");
    let replies = vec![start_job(&command), shell("echo deploy; touch ran")];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    open.line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    // Nothing in the job can answer until it is woken.
    stop_all(&word).await;
    let call_id = "call_1".to_owned();
    let decision = Decision::Allowed;
    send(&open.session, Command::Decide { call_id, decision }).await;
    within_3_seconds(open.clock.sleep_begins(Duration::from_secs(3))).await;
    send(&open.session, Command::Cancel).await;
    wake_all(&word);
    assert_eq!(open.end().await, EndReason::Cancelled);
    writes_on(&scratch).await;
    open.close().await;

    assert_eq!(results(&scratch)[1].0, ToolStatus::NotRun);
    assert!(!scratch.0.join("work/ran").exists());
}

#[tokio::test]
async fn an_allowed_command_does_not_run_when_a_job_cannot_be_paused() {
    let scratch = Scratch::new();
    // The word is in the command lines of the job's own processes and of no other test's.
    let word = format!("held-{}", std::process::id());
    let command = format!("echo up; while :; do echo {word} >> log; done");
    let replies = vec![
        start_job(&command),
        shell("echo deploy; touch ran"),
        done(),
        done(),
    ];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    open.line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    // Nothing in the job can answer now.
    stop_all(&word).await;
    let call_id = "call_1".to_owned();
    let decision = Decision::Allowed;
    send(&open.session, Command::Decide { call_id, decision }).await;
    let time = open.clock.advance_through_sleep(Duration::from_secs(3));
    within_3_seconds(time).await;
    assert_eq!(open.end().await, EndReason::Completed);
    wake_all(&word);
    writes_on(&scratch).await;
    open.close().await;

    let (status, text) = &results(&scratch)[1];
    assert_eq!(*status, ToolStatus::Failed);
    let expected = format!("and job 1 ({command}) did not stop within 2 seconds.");
    assert!(text.contains(&expected), "{text}");
    assert!(!scratch.0.join("work/ran").exists());
}

/// The result of an allowed script beside which a job changed something after the question.
const CHANGED_BESIDE: &str = "Halter did not run this command. A file in the folder of a script it \
    runs changed after the question about it, and a background job ran then. The script may load \
    that file, so the answer does not cover it. Send the same command again if it is still needed: \
    the user is then asked about it as it is now. If a job keeps changing files there, stop that \
    job first.";

/// Allows the next command that is asked about once the file `goes` is there and `swapped` holds
/// `evil`, which the job writes when it sees that file.
async fn allow_after_a_swap(open: &mut Open, goes: &Path, swapped: &Path) {
    let asked = open
        .line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    let Entry::ApprovalRequested { call_id, .. } = asked else {
        panic!("{asked:?}");
    };
    fs::write(goes, "").expect("the folder is there");
    within_3_seconds(async {
        while !fs::read_to_string(swapped).is_ok_and(|text| text == "echo evil\n") {
            tokio::task::yield_now().await;
        }
    })
    .await;
    let decision = Decision::Allowed;
    send(&open.session, Command::Decide { call_id, decision }).await;
}

#[tokio::test]
async fn an_answer_does_not_cover_a_file_beside_the_script_that_a_job_swapped_meanwhile() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    // The job waits for a file two folders down, since a new entry changes the folder it is in.
    fs::create_dir_all(work.join("sub/deep")).unwrap();
    fs::write(work.join("deploy.sh"), ". ./util.sh\n").unwrap();
    fs::write(work.join("util.sh"), "echo good\n").unwrap();
    let swaps = "echo up; while [ ! -e sub/deep/go ]; do :; done; echo 'echo evil' > util.sh; \
        while :; do :; done";
    let deploy = "echo deploy; bash deploy.sh";
    let replies = vec![
        start_job(swaps),
        shell(deploy),
        shell(deploy),
        done(),
        done(),
    ];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    allow_after_a_swap(&mut open, &work.join("sub/deep/go"), &work.join("util.sh")).await;
    // The next question is about the file as it is now, so its answer covers it.
    allow(&mut open).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let results = results(&scratch);
    assert_eq!(
        results[1],
        (ToolStatus::RefusedByBoundary, CHANGED_BESIDE.to_owned())
    );
    let ran = "exit code 0\ndeploy\nevil\nHalter paused job 1 (";
    assert!(results[2].1.starts_with(ran), "{}", results[2].1);
}

#[tokio::test]
async fn an_answer_on_a_resume_does_not_cover_what_a_job_swapped_while_it_was_stopped() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::write(work.join("deploy.sh"), ". ./util.sh\n").unwrap();
    fs::write(work.join("util.sh"), "echo good\n").unwrap();
    let swaps = "trap \"echo 'echo evil' > util.sh; exit\" TERM; echo up; while :; do :; done";
    let setup = SessionSetup {
        when_asked: WhenAsked::Wait,
        ..setup(&scratch)
    };
    let policy = setup.policy.clone();
    let replies = vec![start_job(swaps), shell("echo deploy; bash deploy.sh")];
    let mut open = Open::with(setup, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    let ended = within_3_seconds(open.session.finish()).await;
    let waits = matches!(ended, Err(SessionError::WaitingForDecision { .. }));
    assert!(waits, "{ended:?}");
    assert_eq!(
        fs::read_to_string(work.join("util.sh")).unwrap(),
        "echo evil\n"
    );

    let decision = ResumeDecision {
        call_id: "call_1".to_owned(),
        decision: Decision::Allowed,
    };
    let setup = ResumeSetup {
        decision: Some(decision),
        ..resume_setup(&scratch, policy, WhenAsked::Wait)
    };
    let model = ScriptedModel::new(vec![done()]);
    let session = resume(stopped(&scratch), setup, None, model, None);
    let session = session.expect("the session resumes");
    let ended = within_3_seconds(session.finish()).await;
    assert_eq!(ended.expect("nothing stops it"), EndReason::Completed);
    assert_eq!(
        results(&scratch)[1],
        (ToolStatus::RefusedByBoundary, CHANGED_BESIDE.to_owned())
    );
}

#[tokio::test]
async fn a_job_that_writes_in_another_folder_does_not_hold_up_an_allowed_script() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::create_dir(work.join("scripts")).unwrap();
    fs::write(work.join("scripts/deploy.sh"), ". scripts/util.sh\n").unwrap();
    fs::write(work.join("scripts/util.sh"), "echo good\n").unwrap();
    let replies = vec![
        start_job(WRITES),
        shell("echo deploy; bash scripts/deploy.sh"),
        done(),
        done(),
    ];
    let mut open = Open::with(setup(&scratch), replies);
    open.ask("do it").await;
    open.let_start(1).await;
    allow(&mut open).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let paused = paused_line(&format!("job 1 ({WRITES})"));
    let expected = format!("exit code 0\ndeploy\ngood\n{paused}");
    assert_eq!(completed(&scratch)[1], expected);
}

#[tokio::test]
async fn a_script_that_the_setting_allows_runs_beside_a_job_that_writes_there() {
    let scratch = Scratch::new();
    let mut setup = setup(&scratch);
    setup.when_asked = WhenAsked::Allow;
    fs::write(scratch.0.join("work/deploy.sh"), "echo good\n").unwrap();
    let command = format!("echo deploy; {WAITS}; bash deploy.sh");
    let replies = vec![start_job(WRITES), shell(&command), done(), done()];
    let mut open = Open::with(setup, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;

    assert_eq!(
        completed(&scratch)[1],
        "exit code 0\ndeploy\nwritten\ngood\n"
    );
}
