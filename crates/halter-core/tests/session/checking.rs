//! Sessions with a check of the user's: when it runs, what the model reads of it and how the prompt
//! ends.

#![expect(
    clippy::unwrap_used,
    reason = "the helpers belong to the tests, where a panic is a failed test"
)]

use halter_core::event::{CheckSetting, SessionChange};
use halter_core::limits::Limits;
use halter_core::resume::reopen;
use halter_core::session::{OpenSessionHandle, open};

use super::*;

const HALF_AN_HOUR: Duration = Duration::from_mins(30);

/// How long a resume waits until a command that the process before it left is gone.
const UNTIL_GONE: Duration = Duration::from_secs(3);

fn runs(id: &str, command: &str) -> Result<ModelReply, ModelFailure> {
    reply(StopReason::ToolUse, vec![shell(id, command)])
}

fn check_setup(
    scratch: &Scratch,
    check: &str,
    limits: Limits,
    clock: &ManualClock,
) -> SessionSetup<ManualClock> {
    SessionSetup {
        check: Some(check.to_owned()),
        ..setup(scratch, limits, clock)
    }
}

/// Starts a session on a prompt with the check `check`.
fn start_checked(
    scratch: &Scratch,
    check: &str,
    clock: &ManualClock,
    model: &ScriptedModel,
) -> Running {
    let setup = check_setup(scratch, check, limits(), clock);
    let handle = start(setup, "fix the dates".to_owned(), model.clone(), None).unwrap();
    Running {
        handle,
        events: Vec::new(),
    }
}

/// Runs a session of one prompt with the check `check` to its end.
async fn run_checked(
    check: &str,
    script: Vec<Result<ModelReply, ModelFailure>>,
) -> (Ended, ScriptedModel, Scratch) {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(script);
    let running = start_checked(&scratch, check, &clock(), &model);
    (running.end().await, model, scratch)
}

/// The type of each line, as the record names it.
pub(super) fn types(lines: &[Line]) -> Vec<String> {
    let name = |line| {
        serde_json::to_value(line).unwrap()["type"]
            .as_str()
            .map(str::to_owned)
    };
    lines.iter().filter_map(name).collect()
}

/// How each run of the check ended.
fn check_ends(lines: &[Line]) -> Vec<(ToolStatus, Option<i32>)> {
    let ended = |line: &Line| match &line.entry {
        Entry::CheckFinished {
            status, exit_code, ..
        } => Some((*status, *exit_code)),
        _ => None,
    };
    lines.iter().filter_map(ended).collect()
}

/// Whether each run of the check had `pipefail`.
fn pipefail_of_checks(lines: &[Line]) -> Vec<bool> {
    let pipefail = |line: &Line| match line.entry {
        Entry::CheckStarted { pipefail, .. } => Some(pipefail),
        _ => None,
    };
    lines.iter().filter_map(pipefail).collect()
}

/// What the guards told the model.
fn told(lines: &[Line]) -> Vec<(Guard, &str)> {
    let told = |line| match line {
        &Line {
            entry: Entry::GuardMessage {
                guard, ref text, ..
            },
            ..
        } => Some((guard, text.as_str())),
        _ => None,
    };
    lines.iter().filter_map(told).collect()
}

/// The number of each turn, once for one that was started again.
fn turns(lines: &[Line]) -> Vec<u32> {
    let started = lines.iter().filter_map(|line| match line.entry {
        Entry::TurnStarted { turn, .. } => Some(turn),
        _ => None,
    });
    let mut turns: Vec<u32> = started.collect();
    turns.dedup();
    turns
}

fn count(lines: &[Line], name: &str) -> usize {
    types(lines).iter().filter(|other| *other == name).count()
}

const EXIT_1: (ToolStatus, Option<i32>) = (ToolStatus::Completed, Some(1));
const PASSED: (ToolStatus, Option<i32>) = (ToolStatus::Completed, Some(0));

const FAILED_AT_FIRST: &str = "Halter: the user set a check, the command `test -f fixed`. Halter \
    runs it when you say you are done, and the work counts as done only when it exits with 0. \
    Halter ran it once before this turn, and it failed: exit code 1.";

#[tokio::test]
async fn a_prompt_whose_check_passes_on_the_work_ends_as_completed() {
    let script = vec![runs("call_1", "touch fixed"), done("Fixed.")];
    let (ended, model, _scratch) = run_checked("test -f fixed", script).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(
        types(&ended.lines),
        [
            "session_started",
            "session_changed",
            "prompt_started",
            "check_started",
            "check_finished",
            "guard_message",
            "turn_started",
            "assistant_message",
            "tool_call_started",
            "tool_call_finished",
            "turn_started",
            "assistant_message",
            "check_started",
            "check_finished",
            "prompt_ended",
        ]
    );
    assert_eq!(check_ends(&ended.lines), [EXIT_1, PASSED]);
    assert_eq!(told(&ended.lines), [(Guard::CheckSet, FAILED_AT_FIRST)]);
    let first = serde_json::to_string(&model.requests()[0]).unwrap();
    assert!(first.contains(FAILED_AT_FIRST), "{first}");
}

#[tokio::test]
async fn a_failure_goes_back_to_the_model_which_can_still_fix_it() {
    let script = vec![
        done("Nothing to do."),
        runs("call_1", "touch fixed"),
        done("Fixed."),
    ];
    let check = "echo looked for it; test -f fixed";
    let (ended, model, _scratch) = run_checked(check, script).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(check_ends(&ended.lines), [EXIT_1, EXIT_1, PASSED]);
    let failure = "Halter ran the user's check `echo looked for it; test -f fixed` when you said \
        you were done, and it failed. The work is not done. What the check gave:\n\
        exit code 1\nlooked for it\n";
    let told = told(&ended.lines);
    assert_eq!(told.len(), 2);
    assert_eq!(told[1], (Guard::Check, failure));
    let second = &model.requests()[1];
    let Some(Message::User { text, .. }) = second.messages.last() else {
        panic!("the failure ends the request: {second:?}");
    };
    assert!(text.contains(failure), "{text}");
}

#[tokio::test]
async fn a_check_that_still_fails_after_three_rounds_ends_the_prompt_as_check_failed() {
    let script = vec![done("Done."), done("Now."), done("And now."), done("Yes.")];
    let (ended, model, _scratch) = run_checked("exit 3", script).await;

    assert_eq!(ended.end, EndReason::CheckFailed);
    assert_eq!(model.requests().len(), 4);
    let exit_3 = (ToolStatus::Completed, Some(3));
    assert_eq!(check_ends(&ended.lines), [exit_3; 5]);
    let guards: Vec<Guard> = told(&ended.lines).iter().map(|told| told.0).collect();
    assert_eq!(
        guards,
        [Guard::CheckSet, Guard::Check, Guard::Check, Guard::Check]
    );
}

#[tokio::test]
async fn after_two_reminders_the_check_says_whether_the_work_is_done() {
    let typed = done(r#"{"name":"shell","args":{"command":"touch fixed"}}"#);
    for last in [done(""), typed] {
        let silent = vec![last.clone(); 3];
        let works = [vec![runs("call_1", "touch fixed")], silent.clone()].concat();
        let (ended, model, _scratch) = run_checked("test -f fixed", works).await;
        assert_eq!(ended.end, EndReason::Completed, "{last:?}");
        assert_eq!(check_ends(&ended.lines), [EXIT_1, PASSED], "{last:?}");
        assert_eq!(model.requests().len(), 4, "{last:?}");

        // A check that fails goes back to the model like any other.
        let fixed_late = vec![runs("call_1", "touch fixed"), done("Fixed.")];
        let script = [silent, fixed_late].concat();
        let (ended, _, _scratch) = run_checked("test -f fixed", script).await;
        assert_eq!(ended.end, EndReason::Completed, "{last:?}");
        assert_eq!(
            check_ends(&ended.lines),
            [EXIT_1, EXIT_1, PASSED],
            "{last:?}"
        );
    }
}

#[tokio::test]
async fn an_empty_reply_on_the_last_turn_leaves_the_end_to_the_check() {
    let scratch = Scratch::new();
    let two_turns = Limits {
        max_turns: 2,
        ..limits()
    };
    let setup = check_setup(&scratch, "test -f fixed", two_turns, &clock());
    let model = ScriptedModel::new(vec![runs("call_1", "touch fixed"), done("")]);
    let handle = start(setup, "fix the dates".to_owned(), model, None).unwrap();
    let running = Running {
        handle,
        events: Vec::new(),
    };
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(check_ends(&ended.lines), [EXIT_1, PASSED]);
}

#[tokio::test]
async fn a_prompt_stopped_around_the_check_after_two_reminders_ends_as_the_check_says() {
    let script = [vec![runs("call_1", "touch fixed")], vec![done(""); 3]].concat();
    let (whole, _, _scratch) = run_checked("test -f fixed", script).await;
    assert_eq!(whole.end, EndReason::Completed);
    let before_the_check = &whole.lines[..whole.lines.len() - 3];
    let after_the_check = &whole.lines[..whole.lines.len() - 1];
    assert_eq!(types(before_the_check).last().unwrap(), "assistant_message");

    for (kept, command, end, runs_it) in [
        (before_the_check, None, EndReason::Completed, true),
        (after_the_check, None, EndReason::Completed, false),
        (
            before_the_check,
            Some(Command::CarryOn),
            EndReason::Completed,
            true,
        ),
        (
            after_the_check,
            Some(Command::CarryOn),
            EndReason::Completed,
            false,
        ),
        (
            before_the_check,
            Some(Command::Cancel),
            EndReason::CheckNotRun,
            false,
        ),
        (
            after_the_check,
            Some(Command::Cancel),
            EndReason::Completed,
            false,
        ),
    ] {
        let scratch = stopped_after(kept);
        fs::write(scratch.workspace().join("fixed"), "").unwrap();
        let case = format!("{command:?} after {}", types(kept).last().unwrap());
        let (lines, ended) = if let Some(command) = command {
            after(reopened(&scratch, Vec::new()), command).await
        } else {
            let ended = resume_with(&scratch, kept, Vec::new(), resume_setup(limits()));
            let ended = ended.end().await;
            (types(&ended.lines).split_off(1), ended.end)
        };
        assert_eq!(ended, end, "{case}");
        let expected: &[&str] = if runs_it {
            &["check_started", "check_finished", "prompt_ended"]
        } else {
            &["prompt_ended"]
        };
        assert_eq!(lines, expected, "{case}");
    }
}

#[tokio::test]
async fn no_work_starts_on_a_check_that_cannot_start() {
    let (ended, model, _scratch) = run_checked("mke-no-such-program test", Vec::new()).await;

    assert_eq!(ended.end, EndReason::CheckNotRun);
    let not_found = (ToolStatus::Completed, Some(127));
    assert_eq!(check_ends(&ended.lines), [not_found]);
    assert_eq!(model.requests(), []);
}

/// Exits with what is in the file `code`, as a check whose output goes into a pipe.
fn exits_with_the_code(readers: &str) -> String {
    format!("(echo looked; exit \"$(cat code)\") | {readers}")
}

#[tokio::test]
async fn a_failure_that_only_tail_tee_or_cat_read_goes_back_to_the_model() {
    for readers in [
        "tail -1",
        "cat",
        "tee log | tail -1",
        "tail -n $(echo 1 | head -1)",
    ] {
        let check = exits_with_the_code(readers);
        let scratch = Scratch::new();
        std::fs::write(scratch.workspace().join("code"), "3").unwrap();
        let model = ScriptedModel::new(vec![
            done("Done."),
            runs("call_1", "echo 0 > code"),
            done("Fixed."),
        ]);
        let ended = start_checked(&scratch, &check, &clock(), &model)
            .end()
            .await;

        assert_eq!(ended.end, EndReason::Completed, "{readers}");
        let exit_3 = (ToolStatus::Completed, Some(3));
        assert_eq!(check_ends(&ended.lines), [exit_3, exit_3, PASSED]);
        let (guard, text) = told(&ended.lines)[1];
        assert_eq!(guard, Guard::Check);
        assert!(
            text.contains(&format!("`{check}`")) && text.ends_with("exit code 3\nlooked\n"),
            "{text}"
        );
        assert_eq!(pipefail_of_checks(&ended.lines), [true; 3]);
    }
}

#[tokio::test]
async fn a_program_that_may_be_the_one_that_checks_decides_by_its_own_exit_code() {
    for (readers, end) in [
        ("grep -q looked", PASSED),
        ("grep -q missed", EXIT_1),
        ("head -1", PASSED),
    ] {
        let check = format!("(echo looked; exit 3) | {readers}");
        let (ended, _, _scratch) = run_checked(&check, vec![done("Done."); 4]).await;

        assert_eq!(check_ends(&ended.lines)[0], end, "{readers}");
        assert!(!pipefail_of_checks(&ended.lines)[0], "{readers}");
    }
}

#[tokio::test]
async fn a_check_that_passes_before_the_work_is_told_of_as_one_that_shows_little() {
    let (ended, _, _scratch) = run_checked("true", vec![done("Done.")]).await;

    assert_eq!(ended.end, EndReason::Completed);
    let told = told(&ended.lines);
    assert_eq!(told.len(), 1);
    let last = "Halter ran it once before this turn, and it passed, so a later pass shows only \
        that nothing broke.";
    assert!(told[0].1.ends_with(last), "{}", told[0].1);
}

#[tokio::test]
async fn a_check_that_a_signal_ends_failed() {
    let script = vec![runs("call_1", "touch fixed"), done("Fixed.")];
    let (ended, _, _scratch) = run_checked("test -f fixed || kill -9 $$", script).await;

    assert_eq!(ended.end, EndReason::Completed);
    let killed = (ToolStatus::Completed, None);
    assert_eq!(check_ends(&ended.lines), [killed, PASSED]);
    let text = told(&ended.lines)[0].1;
    assert!(
        text.ends_with("it failed: stopped by signal SIGKILL."),
        "{text}"
    );
}

/// A check that fails at once before the work and hangs after it. bash turns into the `sleep`, since
/// one that it is just starting can miss the signal that stops the check, and then only a kill after a
/// wait that no test runs out ends it.
const HANGS_AFTER_THE_WORK: &str = "test -f fixed && exec sleep 30";

fn makes_it_hang() -> ScriptedModel {
    ScriptedModel::new(vec![runs("call_1", "touch fixed"), done("Fixed.")])
}

/// Waits until the check has started for the second time.
async fn until_the_check_hangs(running: &mut Running) {
    for _ in 0..2 {
        running
            .line_where(|entry| matches!(entry, Entry::CheckStarted { .. }))
            .await;
    }
}

#[tokio::test]
async fn a_check_that_runs_out_of_its_half_hour_is_no_pass() {
    let (scratch, clock) = (Scratch::new(), clock());
    let mut running = start_checked(&scratch, HANGS_AFTER_THE_WORK, &clock, &makes_it_hang());
    until_the_check_hangs(&mut running).await;
    within_3_seconds(clock.advance_through_sleep(HALF_AN_HOUR)).await;
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::CheckNotRun);
    assert_eq!(
        check_ends(&ended.lines),
        [EXIT_1, (ToolStatus::TimedOut, None)]
    );
}

#[tokio::test]
async fn a_check_gets_no_more_time_than_the_prompt_has_left() {
    let (scratch, clock) = (Scratch::new(), clock());
    let limits = Limits {
        max_seconds: 60,
        ..limits()
    };
    let setup = check_setup(&scratch, HANGS_AFTER_THE_WORK, limits, &clock);
    let handle = start(setup, "fix it".to_owned(), makes_it_hang(), None).unwrap();
    let mut running = Running {
        handle,
        events: Vec::new(),
    };
    until_the_check_hangs(&mut running).await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_mins(1))).await;

    assert_eq!(running.end().await.end, EndReason::CheckNotRun);
}

#[tokio::test]
async fn a_cancel_stops_the_check_and_the_prompt_does_not_count_as_checked() {
    let scratch = Scratch::new();
    let model = makes_it_hang();
    let mut running = start_checked(&scratch, HANGS_AFTER_THE_WORK, &clock(), &model);
    until_the_check_hangs(&mut running).await;
    running.handle.commands.send(Command::Cancel).await.unwrap();
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::CheckNotRun);
    assert_eq!(
        check_ends(&ended.lines),
        [EXIT_1, (ToolStatus::Cancelled, None)]
    );
}

#[tokio::test]
async fn a_message_sent_while_the_check_runs_is_answered_and_the_check_runs_again() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![
        runs("call_1", "touch fixed"),
        done("Fixed."),
        done("Aliases kept."),
    ]);
    // It waits for the test, which lets it end once the message is in the record.
    let check = "test -f fixed && until test -f go; do sleep 0.01; done";
    let mut running = start_checked(&scratch, check, &clock(), &model);
    until_the_check_hangs(&mut running).await;
    let message = Command::Message("Keep the aliases.".to_owned());
    running.handle.commands.send(message).await.unwrap();
    running
        .line_where(|entry| matches!(entry, Entry::UserMessage { .. }))
        .await;
    fs::write(scratch.workspace().join("go"), "").unwrap();
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(model.requests().len(), 3);
    assert_eq!(check_ends(&ended.lines), [EXIT_1, PASSED, PASSED]);
}

#[tokio::test]
async fn a_message_sent_while_the_last_check_fails_gives_the_model_one_more_turn() {
    let scratch = Scratch::new();
    let mut script = vec![done("Done."); 4];
    script.push(runs("call_1", "touch fixed"));
    script.push(done("Fixed."));
    let model = ScriptedModel::new(script);
    // It waits for the test once it has run four times.
    let check = "echo run >> runs; test $(grep -c run runs) -lt 5 || \
        until test -f go; do sleep 0.01; done; test -f fixed";
    let mut running = start_checked(&scratch, check, &clock(), &model);
    for _ in 0..5 {
        running
            .line_where(|entry| matches!(entry, Entry::CheckStarted { .. }))
            .await;
    }
    let message = Command::Message("Touch it.".to_owned());
    running.handle.commands.send(message).await.unwrap();
    running
        .line_where(|entry| matches!(entry, Entry::UserMessage { .. }))
        .await;
    fs::write(scratch.workspace().join("go"), "").unwrap();
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(check_ends(&ended.lines).len(), 6);
}

#[tokio::test]
async fn a_cap_after_a_failed_check_is_no_pass_and_the_finish_check_stays_out() {
    let scratch = Scratch::new();
    let limits = Limits {
        max_turns: 2,
        ..limits()
    };
    let mut setup = check_setup(&scratch, "exit 1", limits, &clock());
    setup.profile.guards = Some(Guards { finish_check: true });
    let model = ScriptedModel::new(vec![runs("call_1", "true"), done("Done.")]);
    let handle = start(setup, "fix it".to_owned(), model, None).unwrap();
    let running = Running {
        handle,
        events: Vec::new(),
    };
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::TurnCap);
    let guards: Vec<Guard> = told(&ended.lines).iter().map(|told| told.0).collect();
    assert_eq!(guards, [Guard::CheckSet, Guard::Check]);
}

// Resuming.

/// The replies of a session whose check fails once on its work. Each command names itself in a
/// ledger, so one that ran twice shows.
fn two_tries() -> Vec<Result<ModelReply, ModelFailure>> {
    vec![
        runs("call_1", "echo call_1 >> ledger"),
        done("Done."),
        runs("call_2", "echo call_2 >> ledger; touch fixed"),
        done("Now it is."),
    ]
}

/// A stopped session whose record holds `lines`, with what the commands that had started did.
fn stopped_after(lines: &[Line]) -> Scratch {
    let scratch = Scratch::new();
    let mut lines = lines.to_vec();
    let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    scratch
        .workspace()
        .to_str()
        .unwrap()
        .clone_into(&mut manifest.workspace);
    for line in &lines {
        if let Entry::ToolCallStarted { call_id, .. } = &line.entry {
            let ledger = scratch.workspace().join("ledger");
            let before = fs::read_to_string(&ledger).unwrap_or_default();
            fs::write(ledger, format!("{before}{call_id}\n")).unwrap();
            if call_id == "call_2" {
                fs::write(scratch.workspace().join("fixed"), "").unwrap();
            }
        }
    }
    let record: String = lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap() + "\n")
        .collect();
    let folder = scratch.sessions().join(SESSION);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("record.jsonl"), record).unwrap();
    scratch
}

/// Resumes the session with the replies of `script` that its record does not hold.
fn resume_with(
    scratch: &Scratch,
    kept: &[Line],
    script: Vec<Result<ModelReply, ModelFailure>>,
    setup: ResumeSetup<ManualClock>,
) -> Running {
    let replied = count(kept, "assistant_message");
    let model = ScriptedModel::new(script.into_iter().skip(replied).collect());
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    Running {
        handle: resume(stopped, setup, None, model, None).unwrap(),
        events: Vec::new(),
    }
}

#[tokio::test]
async fn a_session_stopped_after_any_line_still_runs_its_check_and_no_command_twice() {
    let (whole, _, _scratch) = run_checked("test -f fixed", two_tries()).await;
    assert_eq!(whole.end, EndReason::Completed);
    let mut expected = types(&whole.lines);
    expected.dedup();
    let starts = whole
        .lines
        .iter()
        .position(|line| matches!(line.entry, Entry::PromptStarted { .. }))
        .unwrap();
    let mut cut_off_checks = 0;
    for kept in starts + 1..whole.lines.len() {
        let kept = &whole.lines[..kept];
        let scratch = stopped_after(kept);
        let setup = resume_setup(limits());
        let clock = setup.clock.clone();
        let running = resume_with(&scratch, kept, two_tries(), setup);
        let last = types(kept).pop().unwrap();
        // A run that was cut off is over for certain only 3 seconds later, and nothing starts
        // before that.
        if last == "check_started" {
            cut_off_checks += 1;
            within_3_seconds(clock.advance_through_sleep(UNTIL_GONE)).await;
        }
        let ended = running.end().await;

        let stopped_at = format!("stopped after {last} at {}", kept.len() - 1);
        assert_eq!(ended.end, EndReason::Completed, "{stopped_at}");
        let ledger = fs::read_to_string(scratch.workspace().join("ledger")).unwrap();
        assert_eq!(ledger, "call_1\ncall_2\n", "{stopped_at}");
        // What was cut off is started again, and nothing else is new or missing.
        let lines = [kept, &ended.lines].concat();
        assert_eq!(turns(&lines), turns(&whole.lines), "{stopped_at}");
        let mut all = types(&lines);
        all.retain(|name| name != "session_resumed");
        all.dedup();
        assert_eq!(all, expected, "{stopped_at}");
    }
    assert_eq!(cut_off_checks, 3);
}

/// The lines of a session that a check failed until it gave up, without the last one.
async fn failed_to_the_end() -> Vec<Line> {
    let (mut whole, _, _scratch) = run_checked("exit 1", vec![done("Done."); 4]).await;
    assert_eq!(whole.end, EndReason::CheckFailed);
    whole.lines.pop();
    whole.lines
}

#[tokio::test]
async fn a_resume_counts_the_rounds_from_before_and_runs_no_check_that_has_run() {
    let kept = failed_to_the_end().await;
    let scratch = stopped_after(&kept);
    let running = resume_with(&scratch, &kept, Vec::new(), resume_setup(limits()));
    let ended = running.end().await;

    assert_eq!(ended.end, EndReason::CheckFailed);
    assert_eq!(types(&ended.lines), ["session_resumed", "prompt_ended"]);
}

#[tokio::test]
async fn a_resume_can_name_another_check_which_runs_first() {
    let (first, _, scratch) = run_checked("mke-no-such-program", Vec::new()).await;
    assert_eq!(first.end, EndReason::CheckNotRun);
    for (check, changes) in [("exit 1", 1), ("true", 1), ("true", 0)] {
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let setup = ResumeSetup {
            check: Some(check.to_owned()),
            ..resume_setup(Limits {
                max_turns: 1,
                ..limits()
            })
        };
        let model = ScriptedModel::new(vec![done("Done.")]);
        let prompt = Some("go on".to_owned());
        let running = Running {
            handle: resume(stopped, setup, prompt, model, None).unwrap(),
            events: Vec::new(),
        };
        let ended = running.end().await;

        assert_eq!(count(&ended.lines, "session_changed"), changes);
        // The model is told of a new check, and of one that it knows it is not told again.
        let guards = told(&ended.lines);
        let introduced = guards.iter().filter(|told| told.0 == Guard::CheckSet);
        assert_eq!(introduced.count(), changes);
        let passes = check == "true";
        let expected = if passes {
            EndReason::Completed
        } else {
            EndReason::TurnCap
        };
        assert_eq!(ended.end, expected);
        let set_at = types(&ended.lines)
            .iter()
            .position(|name| name == "session_changed");
        assert_eq!(set_at, (changes == 1).then_some(1));
    }
}

// Sessions that stay open.

struct Opened {
    handle: OpenSessionHandle,
    lines: Vec<Line>,
}

impl Opened {
    fn start(scratch: &Scratch, script: Vec<Result<ModelReply, ModelFailure>>) -> Opened {
        let setup = setup(scratch, limits(), &clock());
        let handle = open(setup, ScriptedModel::new(script), None).unwrap();
        Opened {
            handle,
            lines: Vec::new(),
        }
    }

    async fn send(&self, command: Command) {
        self.handle.commands.send(command).await.unwrap();
    }

    async fn set_check(&self, check: CheckSetting) {
        let change = SessionChange {
            check: Some(check),
            ..SessionChange::default()
        };
        self.send(Command::Change(change)).await;
    }

    /// Reads lines until one has this type.
    async fn until(&mut self, name: &str) -> Line {
        within_3_seconds(async {
            loop {
                let event = self.handle.events.recv().await.expect("the line comes");
                if let Event::Recorded(line) = event {
                    self.lines.push(line.clone());
                    if types(std::slice::from_ref(&line)) == [name] {
                        return line;
                    }
                }
            }
        })
        .await
    }

    /// Runs a prompt to its end, and returns its lines and why it ended.
    async fn prompt(&mut self, text: &str) -> (Vec<Line>, EndReason) {
        self.send(Command::Message(text.to_owned())).await;
        self.until("prompt_started").await;
        let start = self.lines.len();
        let Entry::PromptEnded { end, .. } = self.until("prompt_ended").await.entry else {
            panic!("the line ends the prompt");
        };
        (self.lines[start..].to_vec(), end)
    }
}

#[tokio::test]
async fn an_open_session_checks_only_a_prompt_that_may_have_changed_a_file() {
    let scratch = Scratch::new();
    let script = vec![
        done("It counts days."),
        done("It takes two dates."),
        runs("call_1", "touch fixed"),
        done("Fixed."),
        runs("call_2", "rm fixed"),
        done("Removed."),
    ];
    let mut session = Opened::start(&scratch, script);
    let check = CheckSetting::Command("test -f fixed".to_owned());
    session.set_check(check).await;

    // The first run comes when the check is new, whatever the prompt is about.
    let (lines, end) = session.prompt("What does it do?").await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(check_ends(&lines), [EXIT_1]);
    let (lines, end) = session.prompt("What does it take?").await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(check_ends(&lines), []);
    let (lines, end) = session.prompt("Fix it.").await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(check_ends(&lines), [PASSED]);
    session.set_check(CheckSetting::Off).await;
    let (lines, end) = session.prompt("Take it out.").await;
    assert_eq!(end, EndReason::Completed);
    assert_eq!(check_ends(&lines), []);
}

#[tokio::test]
async fn a_check_set_while_another_runs_takes_its_place() {
    let scratch = Scratch::new();
    let script = vec![runs("call_1", "touch fixed"), done("Fixed.")];
    let mut session = Opened::start(&scratch, script);
    let waits = "test -f fixed && until test -f go; do sleep 0.01; done; exit 1";
    let waits = CheckSetting::Command(waits.to_owned());
    session.set_check(waits).await;
    session.send(Command::Message("Fix it.".to_owned())).await;
    session.until("check_started").await;
    session.until("check_started").await;
    let other = CheckSetting::Command("test -f go".to_owned());
    session.set_check(other).await;
    session.until("session_changed").await;
    fs::write(scratch.workspace().join("go"), "").unwrap();
    let ended = session.until("prompt_ended").await;

    // The failure of the check that no longer counts is not sent back.
    let Entry::PromptEnded { end, .. } = ended.entry else {
        panic!("the line ends the prompt");
    };
    assert_eq!(end, EndReason::Completed);
    assert_eq!(check_ends(&session.lines), [EXIT_1, EXIT_1, PASSED]);
}

/// Opens the session again, whose prompt was cut off.
fn reopened(scratch: &Scratch, script: Vec<Result<ModelReply, ModelFailure>>) -> Opened {
    reopened_at(scratch, script).0
}

/// The same, with the clock it goes by.
fn reopened_at(
    scratch: &Scratch,
    script: Vec<Result<ModelReply, ModelFailure>>,
) -> (Opened, ManualClock) {
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let model = ScriptedModel::new(script);
    let setup = resume_setup(limits());
    let clock = setup.clock.clone();
    let opened = Opened {
        handle: reopen(stopped, setup, model, None).unwrap(),
        lines: Vec::new(),
    };
    (opened, clock)
}

/// What happened to a cut-off prompt: its lines without `session_resumed`, and its end.
async fn after(mut session: Opened, command: Command) -> (Vec<String>, EndReason) {
    session.send(command).await;
    let ended = session.until("prompt_ended").await;
    let Entry::PromptEnded { prompt, end, .. } = ended.entry else {
        panic!("the line ends the prompt");
    };
    assert_eq!(prompt, 1);
    (types(&session.lines).split_off(1), end)
}

/// The lines of a session whose work is done, up to `left` lines before its last reply's end.
async fn without_the_last(left: usize) -> Vec<Line> {
    let script = vec![runs("call_1", "touch call_2_ran"), done("Done.")];
    let (whole, _, _scratch) = run_checked("test -f call_2_ran || exit 1", script).await;
    assert_eq!(whole.end, EndReason::Completed);
    let kept = whole.lines.len() - left;
    whole.lines[..kept].to_vec()
}

#[tokio::test]
async fn a_prompt_opened_again_before_its_check_ran_runs_it_when_it_is_carried_on() {
    let kept = without_the_last(3).await;
    assert_eq!(types(&kept).last().unwrap(), "assistant_message");
    let scratch = stopped_after(&kept);
    fs::write(scratch.workspace().join("call_2_ran"), "").unwrap();
    let session = reopened(&scratch, Vec::new());

    let (lines, end) = after(session, Command::CarryOn).await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(lines, ["check_started", "check_finished", "prompt_ended"]);
}

#[tokio::test]
async fn a_check_that_fails_after_halter_was_killed_says_which_jobs_were_cut_off() {
    let mut kept = without_the_last(3).await;
    let last = kept.last().unwrap();
    kept.push(Line {
        seq: last.seq + 1,
        parent: Some(last.seq),
        ts: last.ts,
        entry: serde_json::from_value(json!({
            "type": "job_started", "job": 1, "call_id": "call_1", "command": "npm run dev",
            "ports": [5173], "output_file": "outputs/job-1.txt",
        }))
        .unwrap(),
    });
    let scratch = stopped_after(&kept);
    let still_fails = vec![runs("call_2", "true"), done("Done."), done("I can't.")];
    let script = [still_fails, vec![done("It needs the server.")]].concat();
    let mut session = reopened(&scratch, script);

    session.send(Command::CarryOn).await;
    session.until("prompt_ended").await;

    let failures: Vec<&str> = told(&session.lines)
        .into_iter()
        .filter_map(|(guard, text)| (guard == Guard::Check).then_some(text))
        .collect();
    let says = "it failed. The work is not done. Halter was killed before that run, which cut off \
        job 1 (npm run dev), and Halter does not start that again. What the check gave:\nexit code 1";
    assert!(failures[0].contains(says), "{failures:?}");
    // The next run was as much without the job, and the model knows of it by then.
    assert!(!failures[1].contains("npm run dev"), "{failures:?}");
}

#[tokio::test]
async fn a_message_joins_a_prompt_whose_check_has_not_run() {
    let kept = without_the_last(3).await;
    let scratch = stopped_after(&kept);
    fs::write(scratch.workspace().join("call_2_ran"), "").unwrap();
    let session = reopened(&scratch, vec![done("Aliases kept.")]);

    let message = Command::Message("Keep the aliases.".to_owned());
    let (lines, end) = after(session, message).await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        lines,
        [
            "user_message",
            "turn_started",
            "assistant_message",
            "check_started",
            "check_finished",
            "prompt_ended"
        ]
    );
    let record = scratch.record();
    let lines: Vec<Line> = record
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(turns(&lines), [1, 2, 3]);
}

#[tokio::test]
async fn a_message_after_a_check_that_passed_starts_the_next_prompt() {
    let kept = without_the_last(1).await;
    assert_eq!(types(&kept).last().unwrap(), "check_finished");
    let scratch = stopped_after(&kept);
    let session = reopened(&scratch, vec![done("Aliases kept.")]);

    let message = Command::Message("Keep the aliases.".to_owned());
    let (lines, end) = after(session, message).await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(lines, ["prompt_ended"]);
}

#[tokio::test]
async fn no_turn_starts_while_a_check_from_before_may_still_run() {
    let kept = without_the_last(2).await;
    let scratch = stopped_after(&kept);
    fs::write(scratch.workspace().join("call_2_ran"), "").unwrap();
    let (mut session, clock) = reopened_at(&scratch, vec![done("Aliases kept.")]);
    let message = Command::Message("Keep the aliases.".to_owned());
    session.send(message).await;
    session.until("user_message").await;
    let opened = clock.now();
    within_3_seconds(clock.advance_through_sleep(UNTIL_GONE)).await;

    let turn = session.until("turn_started").await;

    assert_eq!(turn.ts.duration_since(opened).as_secs(), 3);
    session.until("prompt_ended").await;
}

#[tokio::test]
async fn a_stopped_prompt_ends_as_its_check_left_it_and_runs_none() {
    let mut all_failed = failed_to_the_end().await;
    // The one command that makes the prompt one that changed a file.
    let with_a_call = without_the_last(3).await;
    let call = with_a_call
        .iter()
        .filter(|line| {
            matches!(
                line.entry,
                Entry::ToolCallStarted { .. } | Entry::ToolCallFinished { .. }
            )
        })
        .cloned();
    let prompt = all_failed
        .iter()
        .position(|line| matches!(line.entry, Entry::PromptStarted { .. }))
        .unwrap();
    all_failed.splice(prompt + 1..=prompt, call);
    for (line, seq) in all_failed.iter_mut().zip(0..) {
        line.seq = seq;
        line.parent = seq.checked_sub(1);
    }
    for (kept, expected) in [
        (without_the_last(3).await, EndReason::CheckNotRun),
        (without_the_last(2).await, EndReason::CheckNotRun),
        (without_the_last(1).await, EndReason::Completed),
        (all_failed, EndReason::CheckFailed),
    ] {
        let scratch = stopped_after(&kept);
        let (session, clock) = reopened_at(&scratch, Vec::new());
        let left_a_check = types(&kept).last().unwrap() == "check_started";

        let stopped = after(session, Command::Cancel);
        let gone = async {
            if left_a_check {
                within_3_seconds(clock.advance_through_sleep(UNTIL_GONE)).await;
            }
        };
        let ((lines, end), ()) = tokio::join!(stopped, gone);

        assert_eq!(end, expected);
        assert_eq!(lines, ["prompt_ended"]);
    }
}
