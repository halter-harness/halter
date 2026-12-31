//! When a session pauses its background jobs, and what the model reads of that.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use halter_core::added_tool::StopCall;
use halter_core::approval::{Decision, Question};
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, ToolStatus};
use halter_core::extensions::{HookEnding, HookTime, SetHook};
use halter_core::grant_use::GrantUse;
use halter_core::hook::{Hook, HookRun, RunHook, RunningHook};
use halter_core::job_ending::JobEnding;
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::resume::{ResumeDecision, ResumeSetup, resume};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, SessionError, SessionSetup};
use halter_core::when_asked::WhenAsked;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::json;

use super::killed::stopped;
use super::{
    FIRST_LOOK, Open, Reply, call, completed, endings, results, shell, start_job, until_up,
    with_jobs,
};
use crate::host_question::{Scratch, done, end_of, resume_setup, send};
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

/// Waits until the user is asked about a command.
async fn until_asked(open: &mut Open) {
    open.line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
}

/// Answers the question that is open about the call that [`shell`] or [`start_job`] made.
async fn answer(open: &Open, decision: Decision) {
    let call_id = "call_1".to_owned();
    send(&open.session, Command::Decide { call_id, decision }).await;
}

/// Allows the next command that is asked about.
pub(super) async fn allow(open: &mut Open) {
    until_asked(open).await;
    answer(open, Decision::Allowed).await;
}

/// Whether the record holds a question.
fn was_asked(scratch: &Scratch) -> bool {
    let mut lines = scratch.lines().into_iter();
    lines.any(|line| matches!(line.entry, Entry::ApprovalRequested { .. }))
}

/// What [`LOOKS`] says outside the sandbox.
fn looked(scratch: &Scratch) -> String {
    let looked = std::process::Command::new("bash")
        .args(["-c", LOOKS])
        .current_dir(scratch.0.join("work"))
        .output();
    String::from_utf8_lossy(&looked.expect("bash starts").stdout).into_owned()
}

/// The same setup with a made-up credential that a command gets without a question.
pub(super) fn granting_a_credential(
    mut setup: SessionSetup<ManualClock>,
) -> SessionSetup<ManualClock> {
    setup.os_sandbox = setup.os_sandbox.map(granting);
    setup
}

/// The same sandbox with that credential.
fn granting(sandbox: SessionSandbox) -> SessionSandbox {
    let free = BTreeMap::from([("CI_TOKEN".to_owned(), GrantUse::Free)]);
    let value = [("CI_TOKEN".into(), "made-up-token-0123456789".into())];
    let granted = sandbox.granting(&["CI_TOKEN".to_owned()], value, &free, &[]);
    granted.expect("the credential can be granted")
}

/// A call that runs `command` with that credential.
pub(super) fn with_the_credential(command: &str) -> Reply {
    call("shell", json!({"command": command, "grants": ["CI_TOKEN"]}))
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
    let replies = vec![
        start_job(WRITES),
        with_the_credential(LOOKS),
        done(),
        done(),
    ];
    let mut open = Open::with(granting_a_credential(setup(&scratch)), replies);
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
    until_asked(&mut open).await;
    fs::write(&script, "echo two\n").unwrap();
    answer(&open, Decision::Allowed).await;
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

/// A session whose job writes without end while the user is asked about a command.
async fn asked_beside_a_job(setup: SessionSetup<ManualClock>) -> Open {
    let replies = vec![
        start_job(WRITES),
        shell("echo deploy; touch ran"),
        shell(WAITS),
        done(),
        done(),
    ];
    let mut open = Open::with(setup, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    until_asked(&mut open).await;
    open
}

#[tokio::test]
async fn jobs_stand_still_while_the_user_is_asked_and_go_on_after_a_no() {
    let scratch = Scratch::new();
    let mut open = asked_beside_a_job(setup(&scratch)).await;
    assert_eq!(looked(&scratch), "still\n");

    answer(&open, Decision::Refused).await;

    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;
    let results = results(&scratch);
    assert_eq!(results[1].0, ToolStatus::RefusedByBoundary);
    let wrote = (ToolStatus::Completed, "exit code 0\nwritten\n".to_owned());
    assert_eq!(results[2], wrote);
}

#[tokio::test]
async fn jobs_go_on_when_the_user_cancels_instead_of_an_answer() {
    let scratch = Scratch::new();
    let mut open = asked_beside_a_job(setup(&scratch)).await;

    send(&open.session, Command::Cancel).await;

    assert_eq!(open.end().await, EndReason::Cancelled);
    writes_on(&scratch).await;
    open.close().await;
}

/// A hook that lets the first run of a command pass and refuses the later ones.
#[derive(Debug, Default)]
struct RefusesTheSecond(AtomicBool);

impl RunHook for RefusesTheSecond {
    fn run<'a>(&'a self, input: &'a str, _: Duration, _: StopCall<'a>) -> RunningHook<'a> {
        let has_run = input.contains("deploy") && self.0.swap(true, Ordering::Relaxed);
        let code = if has_run { 2 } else { 0 };
        let ended = HookRun::silent(HookEnding::Exited { code });
        Box::pin(std::future::ready(ended))
    }

    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn jobs_go_on_when_a_hook_stops_an_allowed_command() {
    let scratch = Scratch::new();
    let hook = Hook {
        set: SetHook {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec!["refuses".to_owned()],
            pin_sha256: "77aa".to_owned(),
        },
        settings_sha256: "88bb".to_owned(),
        is_on: true,
        limit: Duration::from_secs(10),
        runner: Arc::new(RefusesTheSecond::default()),
    };
    let setup = SessionSetup {
        hooks: vec![hook],
        ..setup(&scratch)
    };
    let mut open = asked_beside_a_job(setup).await;

    answer(&open, Decision::Allowed).await;

    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;
    assert_eq!(results(&scratch)[2].1, "exit code 0\nwritten\n");
    assert!(!scratch.0.join("work/ran").exists());
}

#[tokio::test]
async fn a_question_that_waits_for_a_later_process_comes_after_what_jobs_write_as_they_stop() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::write(work.join("deploy.sh"), "echo one\n").unwrap();
    let setup = SessionSetup {
        when_asked: WhenAsked::Wait,
        ..setup(&scratch)
    };
    let policy = setup.policy.clone();
    let traps = "trap 'echo echo two > deploy.sh; exit' TERM; echo up; while :; do :; done";
    let deploys = "echo deploy; bash deploy.sh";
    let replies = vec![start_job(traps), shell(deploys)];
    let mut open = Open::with(setup, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    let ended = within_3_seconds(open.session.finish()).await;
    let waits = matches!(ended, Err(SessionError::WaitingForDecision { .. }));
    assert!(waits, "{ended:?}");
    assert_eq!(endings(&scratch), [(1, JobEnding::SessionClosed)]);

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
    let ended = end_of(session.expect("the session resumes")).await;

    // The user saw the file as the job left it, so their yes holds.
    assert_eq!(ended.expect("nothing stops it"), EndReason::Completed);
    assert_eq!(completed(&scratch)[1], "exit code 0\ndeploy\ntwo\n");
}

#[tokio::test]
async fn jobs_run_on_when_a_command_is_refused_before_a_question_that_would_wait() {
    let scratch = Scratch::new();
    let pipe = scratch.0.join("work/deploy.sh");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();
    let setup = SessionSetup {
        when_asked: WhenAsked::Wait,
        ..setup(&scratch)
    };
    let replies = vec![
        start_job(WRITES),
        shell("echo deploy; bash deploy.sh"),
        shell(WAITS),
        done(),
        done(),
    ];
    let mut open = Open::with(setup, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;

    let results = results(&scratch);
    assert!(results[1].1.contains("a named pipe"), "{}", results[1].1);
    assert_eq!(results[2].1, "exit code 0\nwritten\n");
    assert!(!was_asked(&scratch));
}

#[tokio::test]
async fn jobs_run_on_when_a_command_is_refused_again_without_a_question() {
    let scratch = Scratch::new();
    // The question also names what a command may have changed beside the script. One of these files has a
    // credential for its name, which the record hides.
    let tools = scratch.0.join("work/tools");
    fs::create_dir(&tools).unwrap();
    for file in ["deploy.sh", "made-up-token-0123456789"] {
        fs::write(tools.join(file), "echo hi").unwrap();
    }
    let long_ago = ManualClock::new("2000-01-01T00:00:00Z".parse().unwrap());
    let setup = SessionSetup {
        when_asked: WhenAsked::Wait,
        clock: long_ago.clone(),
        ..granting_a_credential(setup(&scratch))
    };
    let policy = setup.policy.clone();
    let deploys = "echo deploy; sh tools/deploy.sh";
    let open = Open::with(setup, vec![shell(deploys)]);
    open.ask("do it").await;
    let output = open.output_file(1);
    let ended = within_3_seconds(open.session.finish()).await;
    let waits = matches!(ended, Err(SessionError::WaitingForDecision { .. }));
    assert!(waits, "{ended:?}");

    let decision = ResumeDecision {
        call_id: "call_1".to_owned(),
        decision: Decision::Refused,
    };
    let resumed = resume_setup(&scratch, policy, WhenAsked::Wait);
    let setup = ResumeSetup {
        decision: Some(decision),
        clock: long_ago,
        os_sandbox: resumed.os_sandbox.map(granting),
        ..resumed
    };
    let clock = setup.clock.clone();
    let replies = vec![
        start_job(WRITES),
        shell(deploys),
        shell(WAITS),
        done(),
        done(),
    ];
    let model = ScriptedModel::new(replies);
    let session = resume(stopped(&scratch), setup, None, model, None);
    let start = async {
        until_up(&output).await;
        clock.advance_through_sleep(FIRST_LOOK).await;
    };
    let session = session.expect("the session resumes");
    let (ended, ()) = tokio::join!(end_of(session), start);

    assert_eq!(ended.expect("nothing stops it"), EndReason::Completed);
    let results = results(&scratch);
    assert!(results[2].1.contains("did not ask again"), "{results:?}");
    assert_eq!(results[3].1, "exit code 0\nwritten\n");
    let shown = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::ApprovalRequested {
                question: Question::Command { changed_beside, .. },
                ..
            } => Some(changed_beside),
            _ => None,
        });
    let shown = shown.expect("the user is asked");
    assert!(
        shown.iter().any(|name| name.contains("CI_TOKEN")),
        "{shown:?}"
    );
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
async fn a_cancel_during_the_pause_keeps_the_question_from_being_asked() {
    let scratch = Scratch::new();
    // The word is in the command lines of the job's own processes and of no other test's.
    let word = format!("slow-{}", std::process::id());
    let command = format!("echo up; while :; do echo {word} >> log; done");
    let replies = vec![start_job(&command), shell("echo deploy; touch ran")];
    let mut open = Open::held(setup(&scratch), replies, 1);
    open.ask("do it").await;
    open.let_start(1).await;
    // Nothing in the job can answer until it is woken.
    stop_all(&word).await;
    open.permits.add_permits(1);
    within_3_seconds(open.clock.sleep_begins(Duration::from_secs(3))).await;
    send(&open.session, Command::Cancel).await;
    wake_all(&word);
    assert_eq!(open.end().await, EndReason::Cancelled);
    writes_on(&scratch).await;
    open.close().await;

    assert_eq!(results(&scratch)[1].0, ToolStatus::NotRun);
    assert!(!was_asked(&scratch));
}

#[tokio::test]
async fn nobody_is_asked_about_a_command_when_a_job_cannot_be_paused() {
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
    let mut open = Open::held(setup(&scratch), replies, 1);
    open.ask("do it").await;
    open.let_start(1).await;
    // Nothing in the job can answer now.
    stop_all(&word).await;
    open.permits.add_permits(3);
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
    assert!(!was_asked(&scratch));
    assert!(!scratch.0.join("work/ran").exists());
}
