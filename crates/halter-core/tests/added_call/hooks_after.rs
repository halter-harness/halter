//! Runs whole sessions whose calls have hooks after them, with a stand-in for each hook.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::added_tool::{AddedTool, CallEnding};
use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use halter_core::extensions::{HookEnding, HookTime};
use halter_core::hook::{Hook, HookRun};
use halter_core::limits::Limits;
use halter_core::resume::{ResumeSetup, resume};
use halter_core::session::{Command, SessionSetup, start};
use halter_core::tool::ToolSpec;
use halter_core::tool_word::ToolWord;
use serde_json::{Value, json};

use crate::hooks_before::{StandInHook, hook, refusing, run_one_call, steps};
use crate::switched_hooks::switch;
use crate::{
    ISSUE, Scratch, StandIn, answer, call, end, issue, issue_tool, limits, model, results, run,
    text, within_3_seconds,
};

const EXITED: HookEnding = HookEnding::Exited { code: 0 };

/// A hook that ends well and says this.
fn saying(output: &str) -> Arc<StandInHook> {
    Arc::new(StandInHook::ending(HookRun {
        output: output.to_owned(),
        ..HookRun::silent(EXITED)
    }))
}

/// The hook `program`, which `runner` runs after each call to the issue tool.
fn after(program: &str, runner: &Arc<StandInHook>) -> Hook {
    let mut hook = hook(program, &[ISSUE], runner);
    hook.set.when = HookTime::AfterCall;
    hook
}

/// The only result of a session.
fn result(lines: &[Line]) -> (ToolStatus, String) {
    let results = results(lines);
    assert_eq!(results.len(), 1, "{results:?}");
    results.into_iter().next().unwrap()
}

#[tokio::test]
async fn a_hook_after_a_call_reads_how_it_ended_and_adds_to_its_result() {
    let failed = CallEnding::Answered {
        text: "no such issue".to_owned(),
        is_error: true,
    };
    for (answered, status, wire_name) in [
        (text("open"), ToolStatus::Completed, "completed"),
        (answer(failed), ToolStatus::Failed, "failed"),
    ] {
        let scratch = Scratch::new();
        let issues = StandIn::answering([answered]);
        let format = saying("Formatted src/shop.py.");
        let hooks = vec![after("/opt/format.sh", &format)];

        let lines = run_one_call(&scratch, hooks, &issues, issue("call_1")).await;

        let ended = format!("{status:?}");
        assert_eq!(steps(&lines), ["started", "hook /opt/format.sh", &ended]);
        let (input, limit) = format.runs().remove(0);
        assert_eq!(limit, Duration::from_secs(10));
        assert_eq!(input.find('\n'), Some(input.len() - 1), "{input:?}");
        assert_eq!(
            serde_json::from_str::<Value>(&input).unwrap(),
            json!({
                "tool": ISSUE,
                "arguments": {"number": 413},
                "workspace": scratch.path("workspace"),
                "status": wire_name,
            })
        );
        let says = "The user's hook /opt/format.sh ran after this call. It says:\nFormatted \
            src/shop.py.";
        let (told, output) = result(&lines);
        assert_eq!(told, status);
        assert!(output.ends_with(&format!("\n\n{says}")), "{output}");
        let when = lines.iter().find_map(|line| match &line.entry {
            Entry::HookFinished { when, .. } => Some(*when),
            _ => None,
        });
        assert_eq!(when, Some(HookTime::AfterCall));
    }
}

#[tokio::test]
async fn the_result_says_how_a_hook_after_the_call_failed() {
    let failed = |problem: &str| {
        format!(
            "open\n\nThe user's hook /opt/format.sh, which runs after this call, failed: it \
             {problem}. The call itself ended as said above. What the hook does to files may be \
             missing or half done. If you can't put that right, tell the user."
        )
    };
    let wrote = |ending| HookRun {
        output: "one line".to_owned(),
        errors: "no such command: ruff".to_owned(),
        ..HookRun::silent(ending)
    };
    let not_started = HookEnding::NotStarted {
        reason: "the file /opt/format.sh changed".to_owned(),
    };
    let runs = [
        (HookRun::silent(EXITED), "open".to_owned()),
        (
            wrote(EXITED),
            "open\n\nThe user's hook /opt/format.sh ran after this call. It says:\none line"
                .to_owned(),
        ),
        (
            HookRun {
                left_out: 12,
                ..wrote(EXITED)
            },
            "open\n\nThe user's hook /opt/format.sh ran after this call. It says:\none line\n\
             [Halter left out the 12 bytes after this.]"
                .to_owned(),
        ),
        (
            wrote(HookEnding::Exited { code: 2 }),
            failed("ended with exit status 2") + "\n\nIt wrote:\nno such command: ruff",
        ),
        (
            HookRun {
                output: "a.py:1: unused import".to_owned(),
                ..HookRun::silent(HookEnding::Exited { code: 1 })
            },
            failed("ended with exit status 1") + "\n\nIt wrote:\na.py:1: unused import",
        ),
        (
            HookRun {
                output: "a.py:1: unused import".to_owned(),
                left_out: 40,
                ..HookRun::silent(HookEnding::Exited { code: 1 })
            },
            failed("ended with exit status 1")
                + "\n\nIt wrote:\na.py:1: unused import\n[Halter left out the 40 bytes after \
                   this.]",
        ),
        (
            HookRun::silent(HookEnding::Signalled { signal: 11 }),
            failed("was ended by signal 11"),
        ),
        (
            HookRun::silent(HookEnding::TimedOut),
            failed("took longer than its 10 s"),
        ),
        (
            HookRun::silent(not_started),
            failed("could not run: the file /opt/format.sh changed"),
        ),
    ];
    for (hook_run, wanted) in runs {
        let scratch = Scratch::new();
        let issues = StandIn::answering([text("open")]);
        let format = Arc::new(StandInHook::ending(hook_run));
        let hooks = vec![after("/opt/format.sh", &format)];

        let lines = run_one_call(&scratch, hooks, &issues, issue("call_1")).await;

        assert_eq!(result(&lines), (ToolStatus::Completed, wanted));
    }
}

#[tokio::test]
async fn a_hook_that_failed_leaves_the_next_one_to_run() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([text("open")]);
    let second = saying("Formatted.");
    let hooks = vec![
        after("/opt/first.sh", &refusing()),
        after("/opt/second.sh", &second),
    ];

    let lines = run_one_call(&scratch, hooks, &issues, issue("call_1")).await;

    assert_eq!(
        steps(&lines),
        [
            "started",
            "hook /opt/first.sh",
            "hook /opt/second.sh",
            "Completed"
        ]
    );
    let output = result(&lines).1;
    let of_second = "\n\nThe user's hook /opt/second.sh ran after this call. It says:\nFormatted.";
    assert!(output.contains("hook /opt/first.sh, which"), "{output}");
    assert!(output.ends_with(of_second), "{output}");
}

#[tokio::test]
async fn no_hook_runs_after_a_call_that_did_not() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([]);
    let format = saying("Formatted.");
    let needs_a_yes = AddedTool {
        word: ToolWord::Ask,
        ..issue_tool(&issues)
    };
    let setup = SessionSetup {
        hooks: vec![after("/opt/format.sh", &format)],
        ..scratch.setup(vec![needs_a_yes])
    };

    let (lines, _) = run(setup, vec![vec![issue("call_1")]]).await;

    assert_eq!(steps(&lines), ["question", "Refused", "RefusedByBoundary"]);
    let hooks = vec![
        hook("/opt/guard.sh", &[ISSUE], &refusing()),
        after("/opt/format.sh", &format),
    ];
    let scratch = Scratch::new();
    let lines = run_one_call(&scratch, hooks, &issues, issue("call_1")).await;
    assert_eq!(steps(&lines), ["hook /opt/guard.sh", "RefusedByBoundary"]);
    assert_eq!(format.count(), 0);
}

#[tokio::test]
async fn no_hook_runs_after_a_call_that_the_user_stopped() {
    let scratch = Scratch::new();
    let sent = CallEnding::NoAnswer {
        why: "The call was stopped.".to_owned(),
    };
    let issues = StandIn::stopped_with(answer(sent));
    let format = saying("Formatted.");
    let setup = SessionSetup {
        hooks: vec![after("/opt/format.sh", &format)],
        ..scratch.setup(vec![issue_tool(&issues)])
    };
    let script = model(vec![vec![issue("call_1")]]);
    let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
    within_3_seconds(issues.begun.notified()).await;
    handle.commands.send(Command::Cancel).await.unwrap();

    let (ended, lines) = end(handle).await;

    assert_eq!(ended, EndReason::Cancelled);
    assert_eq!(steps(&lines), ["started", "Unknown"]);
    assert_eq!(format.count(), 0);
}

#[tokio::test]
async fn a_cancel_stops_the_hook_after_a_call_and_the_ones_that_follow() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([text("open")]);
    let format = Arc::new(StandInHook {
        waits_for_the_stop: true,
        ..StandInHook::ending(HookRun::silent(HookEnding::Cancelled))
    });
    let next = saying("Formatted.");
    let setup = SessionSetup {
        hooks: vec![
            after("/opt/format.sh", &format),
            after("/opt/next.sh", &next),
        ],
        ..scratch.setup(vec![issue_tool(&issues)])
    };
    let script = model(vec![vec![issue("call_1"), issue("call_2")]]);
    let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
    within_3_seconds(format.begun.notified()).await;
    handle.commands.send(Command::Cancel).await.unwrap();

    let (ended, lines) = end(handle).await;

    assert_eq!(ended, EndReason::Cancelled);
    assert_eq!(
        steps(&lines),
        ["started", "hook /opt/format.sh", "Completed", "NotRun"]
    );
    let output = &results(&lines)[0].1;
    assert!(output.contains("failed: it was stopped."), "{output}");
    let missing = "\n\nThe user's hook /opt/next.sh, which runs after this call, did not run, since \
        the prompt ended first. What it does to files is missing.";
    assert!(output.ends_with(missing), "{output}");
    assert_eq!(next.count(), 0);
}

#[tokio::test]
async fn the_end_of_the_prompts_time_stops_a_hook_after_a_call() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([text("open")]);
    let clock = crate::clock();
    let format = Arc::new(StandInHook {
        takes: Some((clock.clone(), Duration::from_secs(4))),
        waits_for_the_stop: true,
        ..StandInHook::ending(HookRun::silent(HookEnding::Cancelled))
    });
    let setup = SessionSetup {
        hooks: vec![after("/opt/format.sh", &format)],
        clock,
        limits: Limits {
            max_seconds: 4,
            ..limits()
        },
        ..scratch.setup(vec![issue_tool(&issues)])
    };

    let script = model(vec![vec![issue("call_1")]]);
    let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
    let (ended, lines) = end(handle).await;

    assert_eq!(ended, EndReason::TimeCap);
    let (status, output) = result(&lines);
    assert_eq!(status, ToolStatus::Completed);
    let why = "failed: it was stopped at the end of the prompt's time.";
    assert!(output.contains(why), "{output}");
}

#[tokio::test]
async fn no_hook_starts_after_a_call_that_used_up_the_prompts_time() {
    let scratch = Scratch::new();
    let clock = crate::clock();
    let issues = Arc::new(StandIn {
        answers: Mutex::new(vec![text("open")]),
        takes: Some((clock.clone(), Duration::from_secs(4))),
        ..StandIn::default()
    });
    let format = saying("Formatted.");
    let setup = SessionSetup {
        hooks: vec![after("/opt/format.sh", &format)],
        clock,
        limits: Limits {
            max_seconds: 4,
            ..limits()
        },
        ..scratch.setup(vec![issue_tool(&issues)])
    };

    let script = model(vec![vec![issue("call_1")]]);
    let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
    let (ended, lines) = end(handle).await;

    assert_eq!((ended, format.count()), (EndReason::TimeCap, 0));
    assert_eq!(steps(&lines), ["started", "Completed"]);
    let output = result(&lines).1;
    let missing = "format.sh, which runs after this call, did not run, since the prompt ended \
        first.";
    assert!(output.contains(missing), "{output}");
}

#[tokio::test]
async fn no_hook_runs_after_a_call_that_was_never_made() {
    let not_sent = answer(CallEnding::NotSent {
        why: "github has ended.".to_owned(),
    });
    let command = json!({"command": "true"});
    let calls = [issue("call_1"), call("call_1", "shell", command)];
    for block in calls {
        let scratch = Scratch::new();
        // No command starts in a workspace that Git would take for a bare repository.
        std::fs::create_dir(scratch.path("workspace/objects")).unwrap();
        std::fs::write(scratch.path("workspace/HEAD"), "ref: refs/heads/main\n").unwrap();
        let issues = StandIn::answering([not_sent.clone()]);
        let format = saying("Formatted.");
        let hooks = ["shell", ISSUE].map(|tool| {
            let mut hook = hook("/opt/format.sh", &[tool], &format);
            hook.set.when = HookTime::AfterCall;
            hook
        });

        let lines = run_one_call(&scratch, hooks.to_vec(), &issues, block).await;

        assert_eq!(format.count(), 0, "{lines:?}");
        assert_eq!(steps(&lines), ["started", "Failed"]);
    }
}

#[tokio::test]
async fn a_call_with_a_hook_after_it_gets_both_snapshots_whatever_its_tool_can_do() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([text("open")]);
    let format = saying("Formatted.");
    let setup = SessionSetup {
        checkpoints: scratch.checkpoints().await,
        hooks: vec![after("/opt/format.sh", &format)],
        ..scratch.setup(vec![issue_tool(&issues)])
    };

    let (lines, _) = run(setup, vec![vec![issue("call_1")]]).await;

    let started = lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallStarted {
            workspace_before,
            cannot_write_workspace,
            ..
        } => Some((workspace_before.as_deref(), *cannot_write_workspace)),
        _ => None,
    });
    let finished = lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallFinished {
            workspace_after, ..
        } => Some(workspace_after.as_deref()),
        _ => None,
    });
    assert_eq!(started, Some((Some("snapshot 2"), false)));
    assert_eq!(finished, Some(Some("snapshot 3")));
}

#[tokio::test]
async fn a_kill_around_a_hook_after_a_call_runs_neither_again_and_the_result_says_so() {
    for cut_after in ["tool_call_started", "hook_finished"] {
        let scratch = Scratch::new();
        let format = saying("Formatted.");
        let hooks = vec![after("/opt/format.sh", &format)];
        let issues = StandIn::answering([text("open")]);
        run_one_call(&scratch, hooks.clone(), &issues, issue("call_1")).await;
        scratch.cut_after(cut_after);
        let again = StandIn::answering([]);

        let setup = ResumeSetup {
            hooks,
            ..scratch.resume_setup(vec![issue_tool(&again)])
        };
        let handle = resume(scratch.stopped(), setup, None, model(Vec::new()), None).unwrap();
        let (_, lines) = end(handle).await;

        let (status, output) = result(&lines);
        assert_eq!(status, ToolStatus::Unknown);
        let unsure = "\n\nThe user's hook /opt/format.sh, which runs after this call, may not \
            have run, or may have changed files. Read a file again before you edit it.";
        assert!(output.ends_with(unsure), "{output}");
        assert_eq!((format.count(), again.calls().len()), (1, 0));
    }
}

#[tokio::test]
async fn a_cut_off_call_tells_of_the_hooks_that_were_on_when_it_started() {
    for (is_on, later_on) in [(false, true), (true, false)] {
        let scratch = Scratch::new();
        let format = saying("Formatted.");
        let given = Hook {
            is_on,
            ..after("/opt/format.sh", &format)
        };
        let setup = SessionSetup {
            hooks: vec![given.clone()],
            ..scratch.setup(vec![issue_tool(&StandIn::answering([text("open")]))])
        };
        let script = model(vec![vec![issue("call_1")]]);
        let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
        let switched = switch(&[(&given, !is_on)]);
        handle.commands.send(switched).await.unwrap();
        end(handle).await;
        scratch.cut_after("tool_call_started");

        // The policy file has it the way it was when the session first started.
        let setup = ResumeSetup {
            hooks: vec![given],
            ..scratch.resume_setup(vec![issue_tool(&StandIn::answering([]))])
        };
        let handle = resume(scratch.stopped(), setup, None, model(Vec::new()), None).unwrap();
        let (_, lines) = end(handle).await;

        let (_, output) = result(&lines);
        let is_told = output.contains("/opt/format.sh, which runs after this call, may not");
        assert_eq!(is_told, later_on, "{output}");
    }
}

#[tokio::test]
async fn a_hook_after_one_tool_leaves_the_calls_to_others_alone() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("open"), text("found")]);
    let search = AddedTool {
        spec: ToolSpec {
            name: "tracker__search".to_owned(),
            ..issue_tool(&runner).spec
        },
        ..issue_tool(&runner)
    };
    let format = saying("Formatted.");
    let setup = SessionSetup {
        hooks: vec![after("/opt/format.sh", &format)],
        ..scratch.setup(vec![issue_tool(&runner), search])
    };
    let calls = vec![
        call("call_1", "tracker__search", json!({})),
        issue("call_2"),
    ];

    let (lines, _) = run(setup, vec![calls]).await;

    assert_eq!(
        steps(&lines),
        [
            "started",
            "Completed",
            "started",
            "hook /opt/format.sh",
            "Completed"
        ]
    );
    assert_eq!(results(&lines)[0].1, "open");
}
