//! The user's check: the command they set for Halter to run on the model's work, and what the
//! record says of its runs.
//!
//! The rules read only the record, so a resumed session decides the same way as the process that
//! stopped.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;

use crate::active_path::active_path;
use crate::event::{CheckSetting, Entry, Guard, Line, ToolStatus};
use crate::finish_check::prompt_lines;
use crate::job_ending::JobEnding;
use crate::job_texts::named;

/// What the model is told once about a check. `{command}` is filled in with the command and
/// `{first_run}` with how its run before the work ended.
pub(crate) const CHECK_SET_TEXT: &str = "Halter: the user set a check, the command `{command}`. \
    Halter runs it when you say you are done, and the work counts as done only when it exits with \
    0. {first_run}";

/// How the first run ended when it failed. `{end}` is filled in with its exit code or its signal.
pub(crate) const FIRST_RUN_FAILED_TEXT: &str =
    "Halter ran it once before this turn, and it failed: {end}.";

/// The same when it passed.
pub(crate) const FIRST_RUN_PASSED_TEXT: &str = "Halter ran it once before this turn, and it passed, \
    so a later pass shows only that nothing broke.";

/// What the model reads when the check failed on its work. `{command}` is filled in with the
/// command, `{cut_off}` with the jobs it had to do without, if any, and `{output}` with what the run
/// gave, its exit code first.
pub(crate) const CHECK_FAILED_TEXT: &str = "Halter ran the user's check `{command}` when you said \
    you were done, and it failed. The work is not done.{cut_off} What the check gave:\n{output}";

/// What a failure says of jobs that ended because Halter did. `{jobs}` is filled in with them.
pub(crate) const CUT_OFF_BEFORE_IT_TEXT: &str = " Halter was killed before that run, which cut off \
    {jobs}, and Halter does not start that again.";

/// How many times in one prompt a failure goes back to the model.
pub(crate) const MOST_ROUNDS: usize = 3;

/// How a run of the check ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It ran to its end and exited with 0.
    Passed,
    /// It ran to its end and did not pass.
    Failed,
    /// It could not start, ran out of time or was stopped, so it says nothing of the work.
    NotRun,
}

/// A run of the check that ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CheckRun<'a> {
    pub(crate) verdict: Verdict,
    /// What it gave, its ending first.
    pub(crate) output: &'a str,
}

/// The command of the check in the session of `lines`, or none when it is off or was never set. A
/// rewind takes no setting back, so every line counts, also those on a branch a rewind left.
#[must_use]
pub fn check_now(lines: &[Line]) -> Option<&str> {
    Some(setting(lines)?.1)
}

/// The line that set the check as it is now, by its number, and the command.
fn setting(lines: &[Line]) -> Option<(u64, &str)> {
    let (seq, setting) = lines.iter().rev().find_map(|line| match &line.entry {
        Entry::SessionChanged(change) => Some((line.seq, change.check.as_ref()?)),
        _ => None,
    })?;
    match setting {
        CheckSetting::Command(command) => Some((seq, command)),
        CheckSetting::Off => None,
    }
}

/// What a run that ended with this status and exit code says of the work.
pub fn verdict(status: ToolStatus, exit_code: Option<i32>) -> Verdict {
    if status != ToolStatus::Completed {
        return Verdict::NotRun;
    }
    match exit_code {
        Some(0) => Verdict::Passed,
        // bash exits with these when it can't run a program or finds none of that name.
        Some(126 | 127) => Verdict::NotRun,
        // One with no exit code was ended by a signal, as a test that crashes is.
        Some(_) | None => Verdict::Failed,
    }
}

/// The check that the model has not been told of in the conversation as it is now, or none when
/// there is no check or the model knows of it.
pub(crate) fn untold_check(lines: &[Line]) -> Option<&str> {
    let (set_at, command) = setting(lines)?;
    let was_told = active_path(lines).iter().any(|line| {
        line.seq > set_at
            && matches!(
                line.entry,
                Entry::GuardMessage {
                    guard: Guard::CheckSet | Guard::Check,
                    ..
                }
            )
    });
    (!was_told).then_some(command)
}

/// The last run of the check `command` that ended in the prompt with this number and since the check
/// was set.
pub(crate) fn run_since_it_was_set<'a>(
    lines: &'a [Line],
    prompt: u32,
    command: &str,
) -> Option<CheckRun<'a>> {
    let (set_at, _) = setting(lines)?;
    let in_prompt = prompt_lines(lines, prompt);
    let since = in_prompt.partition_point(|line| line.seq <= set_at);
    last_run(&in_prompt[since..], command)
}

/// The last run of the check `command` that ended after the model's last reply, so on the work as
/// that reply left it.
pub(crate) fn run_after_last_reply<'a>(lines: &'a [Line], command: &str) -> Option<CheckRun<'a>> {
    let reply = lines
        .iter()
        .rposition(|line| matches!(line.entry, Entry::AssistantMessage { .. }))?;
    last_run(&lines[reply..], command)
}

/// The last run of the check `command` that both started and ended in `lines`.
fn last_run<'a>(lines: &'a [Line], command: &str) -> Option<CheckRun<'a>> {
    let started = lines.iter().rposition(
        |line| matches!(&line.entry, Entry::CheckStarted { command: run, .. } if run == command),
    )?;
    // One that was cut off has no end, and the next end is that of a later run.
    let its_end = lines[started + 1..].iter().find(|line| is_of_a_run(line))?;
    match &its_end.entry {
        Entry::CheckFinished {
            status,
            exit_code,
            output,
            ..
        } => Some(CheckRun {
            verdict: verdict(*status, *exit_code),
            output,
        }),
        _ => None,
    }
}

/// Whether the line starts or ends a run of the check.
pub(crate) fn is_of_a_run(line: &Line) -> bool {
    matches!(
        line.entry,
        Entry::CheckStarted { .. } | Entry::CheckFinished { .. }
    )
}

/// When a process took the session over from one that died as the check ran, if nothing ended that
/// run since. The process that died had stopped by then.
pub(crate) fn left_running_at(lines: &[Line]) -> Option<Timestamp> {
    let last = lines.iter().rposition(is_of_a_run)?;
    let (last, since) = lines[last..].split_first()?;
    let is_open = matches!(last.entry, Entry::CheckStarted { .. });
    let taken_over = |line: &&Line| matches!(line.entry, Entry::SessionResumed { .. });
    since
        .iter()
        .find(taken_over)
        .filter(|_| is_open)
        .map(|line| line.ts)
}

/// How many failures of the check went back to the model in the prompt with this number.
pub(crate) fn rounds(lines: &[Line], prompt: u32) -> usize {
    let in_prompt = prompt_lines(lines, prompt).iter();
    in_prompt
        .filter(|line| {
            matches!(
                line.entry,
                Entry::GuardMessage {
                    guard: Guard::Check,
                    ..
                }
            )
        })
        .count()
}

/// Whether a call of the prompt with this number, or a job that ran during it, may have changed a
/// file of the workspace. A call with a snapshot on each side changed one only when the two differ,
/// so a change to files that snapshots leave out, such as ignored folders, does not count.
pub(crate) fn may_have_changed_files(lines: &[Line], prompt: u32) -> bool {
    let in_prompt = prompt_lines(lines, prompt);
    let before = &lines[..lines.len() - in_prompt.len()];
    if a_job_runs_after(before) {
        return true;
    }
    // Calls run one at a time, so a result belongs to the call that started last.
    let mut started: Option<Option<&str>> = None;
    for line in in_prompt {
        match &line.entry {
            Entry::ToolCallStarted {
                workspace_before,
                cannot_write_workspace: false,
                ..
            } => started = Some(workspace_before.as_deref()),
            Entry::ToolCallFinished {
                workspace_after, ..
            } => {
                if let Some(before) = started.take()
                    && (before.is_none() || before != workspace_after.as_deref())
                {
                    return true;
                }
            }
            Entry::JobStarted { .. } => return true,
            _ => {}
        }
    }
    started.is_some()
}

/// Whether a job that started in `lines` has no end there.
fn a_job_runs_after(lines: &[Line]) -> bool {
    let mut running = BTreeSet::new();
    for line in lines {
        match line.entry {
            Entry::JobStarted { job, .. } => {
                running.insert(job);
            }
            Entry::JobEnded { job, .. } => {
                running.remove(&job);
            }
            _ => {}
        }
    }
    !running.is_empty()
}

/// What the model is told of the check `command`, whose run before the work ended as `first`.
pub(crate) fn check_set_message(command: &str, first: &CheckRun<'_>) -> String {
    let first_run = if first.verdict == Verdict::Passed {
        FIRST_RUN_PASSED_TEXT.to_owned()
    } else {
        // The output starts with the line on how the command ended.
        let end = first.output.lines().next().unwrap_or_default();
        FIRST_RUN_FAILED_TEXT.replace("{end}", end)
    };
    // The command goes in last, since nobody knows what is in it.
    CHECK_SET_TEXT
        .replace("{first_run}", &first_run)
        .replace("{command}", command)
}

/// The jobs of the conversation as it is now that were cut off and that no message about a failed
/// check has named yet. A check that passed did without them, and one whose command was started
/// again runs, so those are left out.
pub(crate) fn untold_cut_off_jobs(lines: &[Line]) -> Vec<String> {
    let mut commands = BTreeMap::new();
    let mut cut_off = BTreeMap::new();
    for line in active_path(lines) {
        match &line.entry {
            Entry::JobStarted { job, command, .. } => {
                commands.insert(*job, command.trim());
                cut_off.retain(|_, other| *other != command.trim());
            }
            Entry::JobEnded {
                job,
                ending: JobEnding::CutOff,
                ..
            } => {
                if let Some(command) = commands.get(job) {
                    cut_off.insert(*job, *command);
                }
            }
            Entry::CheckFinished {
                status, exit_code, ..
            } if verdict(*status, *exit_code) == Verdict::Passed => cut_off.clear(),
            Entry::GuardMessage {
                guard: Guard::Check,
                ..
            } => cut_off.clear(),
            _ => {}
        }
    }
    let jobs = cut_off.into_iter();
    jobs.map(|(job, command)| named(job, command)).collect()
}

/// What the model reads after a `run` of the check `command` that failed on its work, and that had
/// to do without the jobs `cut_off`.
pub(crate) fn check_failed_message(
    command: &str,
    run: &CheckRun<'_>,
    cut_off: &[String],
) -> String {
    let without_jobs = if cut_off.is_empty() {
        String::new()
    } else {
        CUT_OFF_BEFORE_IT_TEXT.replace("{jobs}", &cut_off.join(" and "))
    };
    let (before, after) = CHECK_FAILED_TEXT
        .split_once("{output}")
        .unwrap_or((CHECK_FAILED_TEXT, ""));
    // What nobody knows the words of goes in where nothing is filled in after it.
    let (before, between) = before.split_once("{cut_off}").unwrap_or((before, ""));
    format!(
        "{}{without_jobs}{between}{}{after}",
        before.replace("{command}", command),
        run.output
    )
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use serde_json::{Value, json};

    use super::*;

    /// The lines of prompt 1 with these in it.
    fn in_a_prompt(entries: &[Value]) -> Vec<Line> {
        let prompt = json!({"type": "prompt_started", "prompt": 1, "text": "Go"});
        let entries = std::iter::once(&prompt).chain(entries).zip(0..);
        let line = |(entry, seq): (&Value, u64)| Line {
            seq,
            parent: seq.checked_sub(1),
            ts: Timestamp::UNIX_EPOCH,
            entry: serde_json::from_value(entry.clone()).unwrap(),
        };
        entries.map(line).collect()
    }

    fn call_started(before: Option<&str>) -> Value {
        json!({"type": "tool_call_started", "call_id": "c", "name": "shell", "input": {},
            "before_sha256": null, "after_sha256": null, "workspace_before": before,
            "settled_by": "nothing_to_decide"})
    }

    fn call_finished(after: Option<&str>) -> Value {
        json!({"type": "tool_call_finished", "call_id": "c", "status": "completed", "output": "",
            "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0, "workspace_after": after})
    }

    #[test]
    fn a_prompt_changed_files_unless_every_call_is_known_to_have_changed_none() {
        let mut looks = call_started(None);
        looks["cannot_write_workspace"] = json!(true);
        let job = json!({"type": "job_started", "job": 1, "call_id": "c", "command": "make",
            "ports": [], "output_file": "outputs/job-1.txt"});
        let same = [call_started(Some("a")), call_finished(Some("a"))];
        let cases = [
            (vec![], false),
            // A call that was refused never started.
            (vec![call_finished(None)], false),
            (same.to_vec(), false),
            (
                vec![call_started(Some("a")), call_finished(Some("b"))],
                true,
            ),
            (vec![call_started(Some("a")), call_finished(None)], true),
            (vec![call_started(None), call_finished(Some("a"))], true),
            (vec![call_started(None), call_finished(None)], true),
            (vec![call_started(Some("a"))], true),
            (vec![looks.clone(), call_finished(None)], false),
            (vec![looks, job, call_finished(None)], true),
        ];
        for (entries, changed) in cases {
            let lines = in_a_prompt(&entries);
            assert_eq!(may_have_changed_files(&lines, 1), changed, "{entries:?}");
        }
    }

    #[test]
    fn a_job_from_an_earlier_prompt_that_runs_on_may_change_files_in_this_one() {
        let job = |job: u32| {
            json!({"type": "job_started", "job": job, "call_id": "c", "command": "make",
                "ports": [], "output_file": "outputs/job.txt"})
        };
        let ended = json!({"type": "job_ended", "job": 1, "ran_ms": 1, "output_bytes": 0,
            "ending": "exited", "exit_code": 0});
        let next = json!({"type": "prompt_started", "prompt": 2, "text": "Go on"});
        let changed = |entries: &[Value]| may_have_changed_files(&in_a_prompt(entries), 2);
        assert!(changed(&[job(1), next.clone()]));
        assert!(changed(&[job(1), next.clone(), ended.clone()]));
        assert!(changed(&[job(1), job(2), ended.clone(), next.clone()]));
        let looks = [call_started(Some("a")), call_finished(Some("a"))];
        let mut long = vec![job(1), next.clone()];
        long.extend([looks.clone(), looks].concat());
        assert!(changed(&long));
        assert!(!changed(&[job(1), ended, next]));
    }

    #[test]
    fn a_run_that_was_cut_off_does_not_take_the_end_of_a_later_one() {
        let reply = json!({"type": "assistant_message", "turn": 1, "stop": "end_turn",
            "blocks": [], "usage": null, "cost_usd": null, "model": "m",
            "provider_content": {"provider": "openai-compatible", "message": {}}});
        let started = |command| json!({"type": "check_started", "command": command});
        let passed = json!({"type": "check_finished", "status": "completed", "output": "",
            "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0});
        let lines = in_a_prompt(&[reply, started("a"), started("b"), passed]);
        assert_eq!(run_after_last_reply(&lines, "a"), None);
        let run = run_after_last_reply(&lines, "b");
        assert_eq!(run.map(|run| run.verdict), Some(Verdict::Passed));
    }

    #[test]
    fn a_job_that_was_cut_off_is_named_until_the_model_was_told_or_the_check_passed() {
        let started = |job: u32, command: &str| {
            json!({"type": "job_started", "job": job, "call_id": "c", "command": command,
                "ports": [], "output_file": "outputs/job.txt"})
        };
        let ended = |job: u32, ending: &str| {
            json!({"type": "job_ended", "job": job, "ran_ms": null, "output_bytes": null,
                "ending": ending})
        };
        let ran = |code: i32| {
            json!({"type": "check_finished", "status": "completed", "output": "",
                "exit_code": code, "duration_ms": 1, "bytes_left_out": 0})
        };
        let told = |guard: &str| json!({"type": "guard_message", "prompt": 1, "guard": guard, "text": "It failed."});
        let jobs = [started(1, "npm run dev"), started(2, "make watch")];
        let cut = [ended(1, "cut_off"), ended(2, "cut_off")];
        let both = ["job 1 (npm run dev)", "job 2 (make watch)"].as_slice();
        let cases = [
            (vec![], vec![ran(1)], &[][..]),
            (cut.to_vec(), vec![ran(1)], both),
            // The model reads of the first run without what it gave.
            (cut.to_vec(), vec![ran(1), told("check_set"), ran(1)], both),
            (cut.to_vec(), vec![ran(1), told("check"), ran(1)], &[]),
            (cut.to_vec(), vec![ran(0), ran(1)], &[]),
            (
                cut.to_vec(),
                vec![started(3, "npm run dev\n"), ran(1)],
                &both[1..],
            ),
            (
                vec![ended(1, "stopped_by_model"), ended(2, "cut_off")],
                vec![ran(1)],
                &both[1..],
            ),
        ];
        for (ends, then, named) in cases {
            let lines = in_a_prompt(&[jobs.to_vec(), ends, then].concat());
            assert_eq!(untold_cut_off_jobs(&lines), named, "{lines:?}");
        }

        let mut rewound = in_a_prompt(&[jobs.to_vec(), cut.to_vec(), vec![ran(1)]].concat());
        rewound.last_mut().unwrap().parent = Some(1);
        assert_eq!(untold_cut_off_jobs(&rewound), Vec::<String>::new());
    }

    #[test]
    fn only_a_run_to_the_end_with_exit_code_0_is_a_pass() {
        let ended = |code| verdict(ToolStatus::Completed, code);
        assert_eq!(ended(Some(0)), Verdict::Passed);
        for code in [Some(1), Some(125), Some(128), None] {
            assert_eq!(ended(code), Verdict::Failed, "{code:?}");
        }
        for code in [126, 127] {
            assert_eq!(ended(Some(code)), Verdict::NotRun, "{code}");
        }
        for status in [
            ToolStatus::TimedOut,
            ToolStatus::Cancelled,
            ToolStatus::Failed,
        ] {
            assert_eq!(verdict(status, Some(0)), Verdict::NotRun);
        }
    }

    #[test]
    fn what_stands_in_the_command_or_the_output_is_never_filled_in() {
        let run = CheckRun {
            verdict: Verdict::Failed,
            output: "exit code 1\n{command} {output}",
        };
        let command = "echo {output} {first_run}";
        let failed = check_failed_message(command, &run, &["job 1 ({output})".to_owned()]);
        assert!(failed.contains("`echo {output} {first_run}`"), "{failed}");
        assert!(failed.contains("job 1 ({output})"), "{failed}");
        assert!(
            failed.ends_with("exit code 1\n{command} {output}"),
            "{failed}"
        );
        let set = check_set_message(command, &run);
        assert!(set.contains("`echo {output} {first_run}`"), "{set}");
        assert!(set.ends_with("it failed: exit code 1."), "{set}");
    }
}
