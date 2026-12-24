//! The snapshots around each run of the user's check, and what they say of a prompt's need for one.

use halter_core::event::{CheckSetting, SessionChange};

use super::*;

/// The snapshots before and after each run of the check that the lines tell of.
fn around_checks(lines: &[Line]) -> Vec<Option<String>> {
    let around = |line: &Line| match &line.entry {
        Entry::CheckStarted {
            workspace_before: snapshot,
            ..
        }
        | Entry::CheckFinished {
            workspace_after: snapshot,
            ..
        } => Some(snapshot.clone()),
        _ => None,
    };
    lines.iter().filter_map(around).collect()
}

async fn start_checked(scratch: &Scratch, check: &str, script: Vec<Vec<Block>>) -> Running {
    let policy = Policy::default();
    let checkpoints = scratch.store(&policy.checkpoints).await;
    let setup = SessionSetup {
        check: Some(check.to_owned()),
        ..scratch.setup(&clock(), policy, checkpoints, WhenAsked::Refuse)
    };
    Running {
        handle: start(setup, "change the state".to_owned(), model(script), None).unwrap(),
        lines: Vec::new(),
    }
}

#[tokio::test]
async fn each_run_of_the_check_has_a_snapshot_on_each_side() {
    let scratch = Scratch::new();
    scratch.fail(3, &CheckpointFailure::DiskFull);
    let script = vec![vec![shell("call_1", "echo one > state.txt")]];
    let check = "grep -q one state.txt && echo checked > state.txt";

    let (end, lines) = start_checked(&scratch, check, script).await.end().await;

    assert_eq!(end, EndReason::Completed);
    let expected = [Some(2), None, Some(6), Some(7)].map(|number| number.map(snapshot));
    assert_eq!(around_checks(&lines), expected);
    assert_eq!(
        said(&lines),
        [
            no_checkpoint(None, CheckpointFailure::DiskFull),
            started("call_1", Some(4)),
            finished("call_1", DONE, Some(5)),
        ]
    );
    // The last snapshot was taken after the check had ended.
    assert_eq!(scratch.seen().last().unwrap(), "checked");
}

#[tokio::test]
async fn a_cancel_before_the_check_starts_ends_the_prompt_as_cancelled() {
    let scratch = Scratch::new();
    scratch.answer(2, STUCK);
    let mut running = start_checked(&scratch, "true", Vec::new()).await;
    running.until_progress().await;
    running.cancel().await;

    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(around_checks(&lines), []);
}

#[tokio::test]
async fn a_cancel_after_the_check_ended_keeps_its_result_and_ends_the_prompt() {
    let scratch = Scratch::new();
    scratch.answer(3, STUCK);
    let mut running = start_checked(&scratch, "true", Vec::new()).await;
    running.until_progress().await;
    running.cancel().await;

    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(around_checks(&lines), [Some(snapshot(2)), None]);
    assert!(lines.iter().any(|line| matches!(
        line.entry,
        Entry::CheckFinished {
            exit_code: Some(0),
            ..
        }
    )));
}

#[tokio::test]
async fn in_an_open_session_a_command_that_changed_no_file_makes_no_check_due() {
    let same = r#"echo '{"answer":{"Ok":"the same"}}'"#;
    // After the first snapshot and the two of the check's first run come those of the command.
    for (last, checks) in [(same, 1), (r#"echo '{"answer":{"Ok":"another"}}'"#, 2)] {
        let scratch = Scratch::new();
        scratch.answer(4, same);
        scratch.answer(5, last);
        let mut session = scratch
            .open(vec![vec![shell("call_1", "cat state.txt")]])
            .await;
        let change = SessionChange {
            check: Some(CheckSetting::Command("true".to_owned())),
            ..SessionChange::default()
        };
        let change = Command::Change(change);
        session.commands.send(change).await.unwrap();
        let message = Command::Message("what is it?".to_owned());
        session.commands.send(message).await.unwrap();
        let mut lines = Vec::new();
        while !lines
            .last()
            .is_some_and(|line: &Line| matches!(line.entry, Entry::PromptEnded { .. }))
        {
            let event = within_3_seconds(session.events.recv()).await.unwrap();
            if let Event::Recorded(line) = event {
                lines.push(line);
            }
        }

        assert_eq!(around_checks(&lines).len(), 2 * checks);
    }
}
