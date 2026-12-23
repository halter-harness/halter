//! Runs whole sessions in which the user switches a hook on or off.

use std::sync::Arc;

use halter_core::event::{Line, SessionChange, SwitchedHook};
use halter_core::extensions::HookTime;
use halter_core::hook::Hook;
use halter_core::resume::{ResumeSetup, resume};
use halter_core::session::{Command, SessionSetup, start};

use crate::hooks_before::{StandInHook, hook, refusing, steps};
use crate::{ISSUE, Scratch, StandIn, end, issue, issue_tool, model, text, within_3_seconds};

/// What tells a session that the user switched each of these hooks.
pub(crate) fn switch(hooks: &[(&Hook, bool)]) -> Command {
    let switched = hooks.iter().map(|(hook, on)| SwitchedHook {
        hook: hook.set.clone(),
        on: *on,
    });
    Command::Change(SessionChange {
        hooks: switched.collect(),
        ..SessionChange::default()
    })
}

/// A hook that refuses each call to the issue tool, and is on or off when the session starts.
fn guard(program: &str, is_on: bool) -> Hook {
    Hook {
        is_on,
        ..hook(program, &[ISSUE], &refusing())
    }
}

/// The steps of a new session with `hooks` whose model makes one call once the user has switched
/// these.
async fn after_a_switch(
    scratch: &Scratch,
    hooks: Vec<Hook>,
    switched: &[(&Hook, bool)],
) -> Vec<String> {
    let setup = SessionSetup {
        hooks,
        ..scratch.setup(vec![issue_tool(&StandIn::answering([text("open")]))])
    };
    let script = model(vec![vec![issue("call_1")]]);
    let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
    for one in switched {
        handle.commands.send(switch(&[*one])).await.unwrap();
    }
    steps(&end(handle).await.1)
}

#[tokio::test]
async fn a_hook_runs_while_it_is_on_and_the_last_switch_decides() {
    let refused = ["hook /opt/guard.sh", "RefusedByBoundary"];
    let ran = ["started", "Completed"];
    for (is_on, switches, expected) in [
        (true, &[][..], &refused[..]),
        (false, &[], &ran),
        (true, &[false], &ran),
        (false, &[true], &refused),
        (true, &[false, true], &refused),
        (false, &[true, false], &ran),
    ] {
        let scratch = Scratch::new();
        let guard = guard("/opt/guard.sh", is_on);
        let switched: Vec<(&Hook, bool)> = switches.iter().map(|on| (&guard, *on)).collect();
        let steps = after_a_switch(&scratch, vec![guard.clone()], &switched).await;
        assert_eq!(steps, expected, "{is_on} {switches:?}");
    }
}

#[tokio::test]
async fn switching_one_hook_leaves_the_others_as_they_are() {
    let scratch = Scratch::new();
    let (one, other) = (guard("/opt/one.sh", true), guard("/opt/other.sh", true));
    let hooks = vec![one.clone(), other];
    let steps = after_a_switch(&scratch, hooks, &[(&one, false)]).await;
    assert_eq!(steps, ["hook /opt/other.sh", "RefusedByBoundary"]);
}

#[tokio::test]
async fn a_resume_goes_by_what_it_is_given_and_not_by_an_earlier_switch() {
    let scratch = Scratch::new();
    let guard = guard("/opt/guard.sh", true);
    let steps_1 = after_a_switch(&scratch, vec![guard.clone()], &[(&guard, false)]).await;
    assert_eq!(steps_1, ["started", "Completed"]);

    let setup = ResumeSetup {
        hooks: vec![guard],
        ..scratch.resume_setup(vec![issue_tool(&StandIn::answering([]))])
    };
    let again = Some("again".to_owned());
    let next = model(vec![vec![issue("call_2")]]);
    let handle = resume(scratch.stopped(), setup, again, next, None).unwrap();
    let steps_2 = steps(&end(handle).await.1);
    assert_eq!(steps_2, ["hook /opt/guard.sh", "RefusedByBoundary"]);
}

/// The hook after calls to the issue tool that is switched on while such a call runs, and what
/// the session wrote.
async fn switched_on_during_a_call(format: &Arc<StandInHook>) -> Vec<Line> {
    let scratch = Scratch::new();
    let mut after = hook("/opt/format.sh", &[ISSUE], format);
    after.set.when = HookTime::AfterCall;
    after.is_on = false;
    let issues = StandIn::stopped_with(text("open"));
    let setup = SessionSetup {
        hooks: vec![after.clone()],
        ..scratch.setup(vec![issue_tool(&issues)])
    };
    let script = model(vec![vec![issue("call_1")]]);
    let handle = start(setup, "read issue 413".to_owned(), script, None).unwrap();
    within_3_seconds(issues.begun.notified()).await;
    handle
        .commands
        .send(switch(&[(&after, true)]))
        .await
        .unwrap();
    // The call ends well once it is asked to stop.
    handle.commands.send(Command::Cancel).await.unwrap();
    end(handle).await.1
}

#[tokio::test]
async fn a_hook_after_a_call_that_is_switched_on_while_the_call_runs_waits_for_the_next() {
    let format = crate::hooks_before::passing();
    let lines = switched_on_during_a_call(&format).await;
    assert_eq!(steps(&lines), ["started", "Completed"]);
    assert_eq!(format.count(), 0);
}
