//! Runs whole sessions whose calls have hooks before them, with a stand-in for each hook.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::added_tool::{AddedTool, StopCall};
use halter_core::approval::Decision;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, Line, SessionChange, ToolStatus};
use halter_core::extensions::{HookEnding, HookTime, SetHook};
use halter_core::hook::{Hook, HookRun, RunHook, RunningHook};
use halter_core::limits::Limits;
use halter_core::model::Block;
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::resume::{ResumeSetup, resume};
use halter_core::session::{Command, Event, SessionSetup, start};
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{
    ISSUE, Scratch, StandIn, call, end, issue, issue_tool, limits, model, outside, results, run,
    started, text, within_3_seconds,
};

/// A stand-in for a hook, which ends each run as it was told to.
#[derive(Debug)]
pub(crate) struct StandInHook {
    /// Its endings, the last one first. The first one is given for ever once it is alone.
    pub(crate) endings: Mutex<Vec<HookRun>>,
    /// What each run read, and its time limit.
    pub(crate) runs: Mutex<Vec<(String, Duration)>>,
    /// Whether a run ends only once it is asked to stop.
    pub(crate) waits_for_the_stop: bool,
    /// The clock, and how far each run moves it.
    pub(crate) takes: Option<(ManualClock, Duration)>,
    /// Told when a run has begun.
    pub(crate) begun: Notify,
}

impl StandInHook {
    fn new(endings: impl IntoIterator<Item = (HookEnding, &'static str)>) -> StandInHook {
        let mut endings: Vec<HookRun> = endings
            .into_iter()
            .map(|(ending, errors)| HookRun {
                errors: errors.to_owned(),
                ..HookRun::silent(ending)
            })
            .collect();
        endings.reverse();
        StandInHook {
            endings: Mutex::new(endings),
            ..StandInHook::ending(HookRun::silent(HookEnding::Exited { code: 0 }))
        }
    }

    /// A hook whose runs all end as this one.
    pub(crate) fn ending(run: HookRun) -> StandInHook {
        StandInHook {
            endings: Mutex::new(vec![run]),
            runs: Mutex::default(),
            waits_for_the_stop: false,
            takes: None,
            begun: Notify::new(),
        }
    }

    pub(crate) fn runs(&self) -> Vec<(String, Duration)> {
        self.runs.lock().unwrap().clone()
    }

    /// How many runs it had.
    pub(crate) fn count(&self) -> usize {
        self.runs().len()
    }
}

impl RunHook for StandInHook {
    fn run<'a>(&'a self, input: &'a str, limit: Duration, stop: StopCall<'a>) -> RunningHook<'a> {
        Box::pin(async move {
            self.runs.lock().unwrap().push((input.to_owned(), limit));
            self.begun.notify_one();
            if let Some((clock, takes)) = &self.takes {
                clock.advance(*takes);
            }
            if self.waits_for_the_stop {
                stop.await;
            }
            let mut endings = self.endings.lock().unwrap();
            if endings.len() == 1 {
                endings[0].clone()
            } else {
                endings.pop().expect("the stand-in has an ending left")
            }
        })
    }

    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

const PASSES: (HookEnding, &str) = (HookEnding::Exited { code: 0 }, "");
const REFUSES: (HookEnding, &str) = (HookEnding::Exited { code: 2 }, "no publishing on a Friday");

pub(crate) fn passing() -> Arc<StandInHook> {
    Arc::new(StandInHook::new([PASSES]))
}

pub(crate) fn refusing() -> Arc<StandInHook> {
    Arc::new(StandInHook::new([REFUSES]))
}

/// The hook `program`, which `runner` runs before each call to one of `tools`.
pub(crate) fn hook(program: &str, tools: &[&str], runner: &Arc<StandInHook>) -> Hook {
    Hook {
        set: SetHook {
            when: HookTime::BeforeCall,
            tools: tools.iter().map(|&tool| tool.to_owned()).collect(),
            command: vec![program.to_owned(), "--strict".to_owned()],
            pin_sha256: "77aa".to_owned(),
        },
        settings_sha256: "88bb".to_owned(),
        is_on: true,
        limit: Duration::from_secs(10),
        runner: Arc::clone(runner) as Arc<dyn RunHook>,
    }
}

fn shell(id: &str, command: &str) -> Block {
    call(id, "shell", json!({"command": command}))
}

/// Runs a session with `hooks` whose model makes the one call `block`.
pub(crate) async fn run_one_call(
    scratch: &Scratch,
    hooks: Vec<Hook>,
    issues: &Arc<StandIn>,
    block: Block,
) -> Vec<Line> {
    let setup = SessionSetup {
        hooks,
        ..scratch.setup(vec![issue_tool(issues)])
    };
    run(setup, vec![vec![block]]).await.0
}

/// The lines about calls and their hooks, each in a word or two.
pub(crate) fn steps(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::HookFinished { command, .. } => Some(format!("hook {}", command[0])),
            Entry::ApprovalRequested { .. } => Some("question".to_owned()),
            Entry::ApprovalDecided { decision, .. } => Some(format!("{decision:?}")),
            Entry::ToolCallStarted { .. } => Some("started".to_owned()),
            Entry::ToolCallFinished { status, .. } => Some(format!("{status:?}")),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_hook_reads_the_call_and_lets_it_through() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([text("open")]);
    let guard = passing();
    let hooks = vec![hook("/opt/guard.sh", &["shell", ISSUE], &guard)];

    let lines = run_one_call(&scratch, hooks, &issues, issue("call_1")).await;

    assert_eq!(
        steps(&lines),
        ["hook /opt/guard.sh", "started", "Completed"]
    );
    let (input, limit) = guard.runs().remove(0);
    assert_eq!(limit, Duration::from_secs(10));
    assert_eq!(input.find('\n'), Some(input.len() - 1), "{input:?}");
    let workspace = scratch.path("workspace");
    assert_eq!(
        serde_json::from_str::<Value>(&input).unwrap(),
        json!({"tool": ISSUE, "arguments": {"number": 413}, "workspace": workspace})
    );
    let line = lines
        .iter()
        .find(|line| matches!(line.entry, Entry::HookFinished { .. }));
    assert_eq!(
        line.unwrap().entry,
        Entry::HookFinished {
            call_id: "call_1".to_owned(),
            when: HookTime::BeforeCall,
            command: vec!["/opt/guard.sh".to_owned(), "--strict".to_owned()],
            ending: HookEnding::Exited { code: 0 },
            duration_ms: 0,
        }
    );
}

#[tokio::test]
async fn a_hook_that_ends_in_any_way_but_well_refuses_the_call() {
    let refused = "The user's hook /opt/guard.sh refused this call. Nothing was done. Don't try \
        the same thing another way. Go on without it, or say what you need.\n\nIt says:\nno \
        publishing on a Friday";
    let broken = |problem: &str| {
        format!(
            "Halter refused this call: the user's hook /opt/guard.sh has to let it through, and \
             the hook is broken: it {problem}. Nothing was done. Tell the user, who can repair \
             the hook."
        )
    };
    let not_started = HookEnding::NotStarted {
        reason: "the file /opt/guard.sh changed".to_owned(),
    };
    let endings = [
        (REFUSES, refused.to_owned()),
        (
            (HookEnding::Exited { code: 1 }, "no such command: jq"),
            broken("ended with exit status 1") + "\n\nIt wrote:\nno such command: jq",
        ),
        (
            (HookEnding::Signalled { signal: 11 }, ""),
            broken("was ended by signal 11"),
        ),
        (
            (HookEnding::TimedOut, ""),
            broken("took longer than its 10 s"),
        ),
        (
            (not_started, ""),
            broken("could not run: the file /opt/guard.sh changed"),
        ),
    ];
    for (ending, why) in endings {
        let scratch = Scratch::new();
        let issues = StandIn::answering([]);
        let guard = Arc::new(StandInHook::new([ending]));
        let hooks = vec![hook("/opt/guard.sh", &[ISSUE], &guard)];

        let lines = run_one_call(&scratch, hooks, &issues, issue("call_1")).await;

        assert_eq!(results(&lines), [(ToolStatus::RefusedByBoundary, why)]);
        assert_eq!(started(&lines), 0);
    }
}

#[tokio::test]
async fn hooks_run_in_order_up_to_the_first_that_refuses() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([]);
    let (first, second, third) = (passing(), refusing(), passing());
    let hooks = vec![
        hook("/opt/first.sh", &[ISSUE], &first),
        hook("/opt/second.sh", &[ISSUE], &second),
        hook("/opt/third.sh", &[ISSUE], &third),
    ];

    let lines = run_one_call(&scratch, hooks, &issues, issue("call_1")).await;

    assert_eq!(
        steps(&lines),
        [
            "hook /opt/first.sh",
            "hook /opt/second.sh",
            "RefusedByBoundary"
        ]
    );
    assert_eq!(third.count(), 0);
}

#[tokio::test]
async fn a_hook_runs_only_before_calls_to_its_tools_that_could_run() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([text("open"), text("open")]);
    let other = refusing();
    let hooks = vec![hook(
        "/opt/shell.sh",
        &["shell", "delete_everything"],
        &other,
    )];
    let calls = vec![
        issue("call_1"),
        call("call_2", "delete_everything", json!({})),
        call("call_3", "shell", json!({"order": "ls"})),
    ];
    let setup = SessionSetup {
        hooks,
        ..scratch.setup(vec![issue_tool(&issues)])
    };

    let (lines, _) = run(setup, vec![calls]).await;

    assert_eq!(other.count(), 0);
    assert_eq!(
        steps(&lines),
        ["started", "Completed", "Rejected", "Rejected"]
    );
}

#[tokio::test]
async fn a_command_and_an_edit_go_through_their_hooks_too() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([]);
    let edit = json!({"path": "state.txt", "old_text": "start", "new_text": "end"});
    let command = json!({"command": "npm publish"});
    // The hook reads the edit under one set of names, whichever the model used.
    let other_names = json!({"file_path": "state.txt", "old_str": "start", "new_str": "end"});
    for (name, asked, input) in [
        ("shell", command.clone(), command),
        ("edit", edit.clone(), edit.clone()),
        ("edit", other_names, edit),
    ] {
        let guard = refusing();
        let hooks = vec![hook("/opt/guard.sh", &[name], &guard)];

        let lines = run_one_call(&scratch, hooks, &issues, call("call_1", name, asked));
        let lines = lines.await;

        assert_eq!(
            steps(&lines),
            ["hook /opt/guard.sh", "RefusedByBoundary"],
            "{name}"
        );
        let read: Value = serde_json::from_str(&guard.runs()[0].0).unwrap();
        assert_eq!(read["tool"], *name);
        assert_eq!(read["arguments"], input);
        std::fs::remove_dir_all(scratch.path("halter/sessions")).unwrap();
    }
}

#[tokio::test]
async fn a_cancel_stops_the_hook_and_no_call_runs() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([]);
    let guard = Arc::new(StandInHook {
        waits_for_the_stop: true,
        ..StandInHook::new([(HookEnding::Cancelled, "")])
    });
    let setup = SessionSetup {
        hooks: vec![hook("/opt/guard.sh", &[ISSUE], &guard)],
        ..scratch.setup(vec![issue_tool(&issues)])
    };
    let script = model(vec![vec![issue("call_1"), issue("call_2")]]);
    let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
    within_3_seconds(guard.begun.notified()).await;
    handle.commands.send(Command::Cancel).await.unwrap();

    let (ended, lines) = end(handle).await;

    assert_eq!(ended, EndReason::Cancelled);
    assert_eq!(steps(&lines), ["hook /opt/guard.sh", "NotRun", "NotRun"]);
}

#[tokio::test]
async fn the_end_of_the_prompts_time_stops_a_hook() {
    let scratch = Scratch::new();
    let issues = StandIn::answering([]);
    let clock = crate::clock();
    let guard = Arc::new(StandInHook {
        takes: Some((clock.clone(), Duration::from_secs(4))),
        waits_for_the_stop: true,
        ..StandInHook::new([(HookEnding::Cancelled, "")])
    });
    let setup = SessionSetup {
        hooks: vec![hook("/opt/guard.sh", &[ISSUE], &guard)],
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

    assert_eq!(guard.runs()[0].1, Duration::from_secs(10));
    assert_eq!(ended, EndReason::TimeCap);
    assert_eq!(steps(&lines), ["hook /opt/guard.sh", "NotRun"]);
    let finished = lines.iter().find_map(|line| match &line.entry {
        Entry::HookFinished {
            ending,
            duration_ms,
            ..
        } => Some((ending.clone(), *duration_ms)),
        _ => None,
    });
    assert_eq!(finished, Some((HookEnding::TimedOut, 4000)));
}

/// A policy that asks about each `npm publish`.
fn asks_before_a_publish() -> Policy {
    Policy {
        rules: vec![SourcedRule {
            rule: PolicyRule::Ask(vec!["npm".to_owned(), "publish".to_owned()]),
            from: PathBuf::from("/home/example/.halter/policy.toml"),
        }],
        ..Policy::default()
    }
}

/// A session with the hook `guard` that asks before an `npm publish` and before GitHub's tool.
fn asks_with_a_hook(
    scratch: &Scratch,
    guard: &Arc<StandInHook>,
    issues: &Arc<StandIn>,
) -> SessionSetup<ManualClock> {
    let tool = AddedTool {
        word: ToolWord::Ask,
        ..issue_tool(issues)
    };
    SessionSetup {
        hooks: vec![hook("/opt/guard.sh", &["shell", ISSUE], guard)],
        policy: asks_before_a_publish(),
        when_asked: WhenAsked::Ask,
        ..scratch.setup(vec![tool])
    }
}

#[tokio::test]
async fn a_call_that_waited_for_a_yes_goes_through_its_hooks_again() {
    for block in [shell("call_1", "npm publish"), issue("call_1")] {
        let scratch = Scratch::new();
        let issues = StandIn::answering([]);
        let guard = Arc::new(StandInHook::new([PASSES, REFUSES]));
        let setup = asks_with_a_hook(&scratch, &guard, &issues);
        let script = model(vec![vec![block]]);
        let mut handle = start(setup, "publish it".to_owned(), script, None).unwrap();
        let mut before = Vec::new();
        within_3_seconds(async {
            while !before
                .iter()
                .any(|line: &Line| matches!(line.entry, Entry::ApprovalRequested { .. }))
            {
                if let Some(Event::Recorded(line)) = handle.events.recv().await {
                    before.push(line);
                }
            }
        })
        .await;
        let yes = Command::Decide {
            call_id: "call_1".to_owned(),
            decision: Decision::Allowed,
        };
        handle.commands.send(yes).await.unwrap();

        let (ended, after) = end(handle).await;

        assert_eq!(ended, EndReason::Completed);
        assert_eq!(steps(&before), ["hook /opt/guard.sh", "question"]);
        assert_eq!(
            steps(&after),
            ["Allowed", "hook /opt/guard.sh", "RefusedByBoundary"]
        );
        assert_eq!(issues.calls(), []);
    }
}

/// A hook whose run goes on until it is told that it may end.
#[derive(Debug, Default)]
struct HeldHook {
    begun: Notify,
    may_end: Notify,
}

impl RunHook for HeldHook {
    fn run<'a>(&'a self, _: &'a str, _: Duration, _: StopCall<'a>) -> RunningHook<'a> {
        Box::pin(async {
            self.begun.notify_one();
            self.may_end.notified().await;
            HookRun::silent(HookEnding::Exited { code: 0 })
        })
    }

    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn a_switch_to_ask_while_a_hook_runs_counts_for_the_command_behind_it() {
    let scratch = Scratch::new();
    let held = Arc::new(HeldHook::default());
    let guard = Hook {
        runner: Arc::clone(&held) as Arc<dyn RunHook>,
        ..hook("/opt/guard.sh", &["shell"], &passing())
    };
    let setup = SessionSetup {
        hooks: vec![guard],
        policy: asks_before_a_publish(),
        when_asked: WhenAsked::Allow,
        ..scratch.setup(Vec::new())
    };
    let script = model(vec![vec![shell("call_1", "npm publish")]]);
    let mut handle = start(setup, "publish it".to_owned(), script, None).unwrap();
    within_3_seconds(held.begun.notified()).await;
    let to_ask = SessionChange {
        when_asked: Some(WhenAsked::Ask),
        ..SessionChange::default()
    };
    handle.commands.send(Command::Change(to_ask)).await.unwrap();
    let no = Command::Decide {
        call_id: "call_1".to_owned(),
        decision: Decision::Refused,
    };
    held.may_end.notify_one();
    let mut before = Vec::new();
    within_3_seconds(async {
        while !matches!(
            before.last(),
            Some(Line {
                entry: Entry::ApprovalRequested { .. },
                ..
            })
        ) {
            if let Some(Event::Recorded(line)) = handle.events.recv().await {
                before.push(line);
            }
        }
    })
    .await;
    handle.commands.send(no).await.unwrap();

    let (_, after) = end(handle).await;

    assert_eq!(steps(&after), ["Refused", "RefusedByBoundary"]);
}

#[tokio::test]
async fn nobody_is_asked_about_a_call_that_a_hook_refused() {
    for block in [shell("call_1", "npm publish"), issue("call_1")] {
        let scratch = Scratch::new();
        let issues = StandIn::answering([]);
        let setup = asks_with_a_hook(&scratch, &refusing(), &issues);

        let (lines, _) = run(setup, vec![vec![block]]).await;

        assert_eq!(steps(&lines), ["hook /opt/guard.sh", "RefusedByBoundary"]);
    }
}

#[tokio::test]
async fn a_kill_after_a_hook_runs_it_again_on_the_resume_and_the_call_once() {
    let scratch = Scratch::new();
    let guard = passing();
    let hooks = vec![hook("/opt/guard.sh", &[ISSUE], &guard)];
    let first = StandIn::answering([text("open")]);
    run_one_call(&scratch, hooks.clone(), &first, issue("call_1")).await;
    scratch.cut_after("hook_finished");
    let again = StandIn::answering([text("open")]);

    let setup = ResumeSetup {
        hooks,
        ..scratch.resume_setup(vec![issue_tool(&again)])
    };
    let handle = resume(scratch.stopped(), setup, None, model(Vec::new()), None).unwrap();
    let (ended, lines) = end(handle).await;

    assert_eq!(ended, EndReason::Completed);
    assert_eq!(
        steps(&lines),
        ["hook /opt/guard.sh", "started", "Completed"]
    );
    assert_eq!((guard.count(), again.calls().len()), (2, 1));
}

#[tokio::test]
async fn with_a_container_as_the_boundary_no_hook_runs() {
    let scratch = Scratch::new();
    let guard = refusing();
    let setup = SessionSetup {
        hooks: vec![hook("/opt/guard.sh", &["shell"], &guard)],
        ..outside(&scratch)
    };

    let (lines, _) = run(setup, vec![vec![shell("call_1", "true")]]).await;

    assert_eq!(guard.count(), 0);
    assert_eq!(steps(&lines), ["started", "Completed"]);
}
