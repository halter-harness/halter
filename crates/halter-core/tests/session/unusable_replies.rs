//! Sessions whose replies are empty or hold a tool call written as text: what the model is told,
//! how often, and how the prompt ends.

use super::cut_off_replies::{answered, cut_off, ends, runs, turns, user, write_record};
use super::*;

const EMPTY: &str = "Your last reply was empty: it held no text and no tool call. If the work is \
                     not done, take the next step. If it is done, give your final answer.\n";

const TYPED: &str = "Your last reply held a tool call written as text, so nothing ran. To run it, \
                     call the tool itself. If the work is done, give your final answer without a \
                     call in it.\n";

const TYPED_CALL: &str = r#"Let me look.{"name":"shell","args":{"command":"touch ran"}}"#;

type Reply = Result<ModelReply, ModelFailure>;

fn empty() -> Reply {
    reply(StopReason::EndTurn, Vec::new())
}

fn typed() -> Reply {
    done(TYPED_CALL)
}

/// The kinds of the reminders in the record, in their order.
fn reminders(lines: &[Line]) -> Vec<Guard> {
    let reminder = |line: &Line| match line.entry {
        Entry::GuardMessage {
            guard: guard @ (Guard::CutOffReply | Guard::EmptyReply | Guard::TypedCall),
            ..
        } => Some(guard),
        _ => None,
    };
    lines.iter().filter_map(reminder).collect()
}

/// Runs a session to its end and returns the messages of its second request too.
async fn run_and_see(script: Vec<Reply>) -> (Ended, Vec<Message>, Scratch) {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(script);
    let running = Running::start(&scratch, limits(), &clock(), model.clone());
    let ended = running.end().await;
    let second = model.requests()[1].messages.clone();
    (ended, second, scratch)
}

#[tokio::test]
async fn an_empty_reply_is_followed_by_a_reminder_and_the_work_goes_on() {
    let white_space = reply(StopReason::ToolUse, vec![say("\n\n"), say(" ")]);
    for nothing in [empty(), white_space] {
        let script = vec![nothing.clone(), runs("call_1"), done("done")];
        let (ended, second, _scratch) = run_and_see(script).await;

        assert_eq!(ended.end, EndReason::Completed, "{nothing:?}");
        assert_eq!(reminders(&ended.lines), [Guard::EmptyReply], "{nothing:?}");
        assert_eq!(ended.intents(), ["call_1"], "{nothing:?}");
        assert_eq!(second.len(), 2, "nothing of the empty reply goes back");
        assert_eq!(second[1], user(EMPTY));
    }
}

#[tokio::test]
async fn a_typed_call_is_followed_by_a_reminder_and_does_not_run() {
    let script = vec![typed(), runs("call_1"), done("done")];
    let (ended, second, scratch) = run_and_see(script).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(reminders(&ended.lines), [Guard::TypedCall]);
    assert_eq!(ended.intents(), ["call_1"]);
    assert!(!scratch.workspace().join("ran").exists());
    let [_, Message::Assistant { blocks, .. }, told] = second.as_slice() else {
        panic!("the model sees its reply and then the reminder: {second:?}");
    };
    assert_eq!(*blocks, [say(TYPED_CALL)]);
    assert_eq!(*told, user(TYPED));
}

#[tokio::test]
async fn a_third_unusable_reply_in_a_row_ends_the_prompt_whatever_each_was() {
    for (script, end) in [
        ([empty(), empty(), empty()], EndReason::NoUsableReply),
        ([typed(), typed(), typed()], EndReason::NoUsableReply),
        ([cut_off(), typed(), empty()], EndReason::NoUsableReply),
        ([empty(), typed(), cut_off()], EndReason::OutputLimit),
    ] {
        let script = [script.to_vec(), vec![done("never sent")]].concat();
        let (ended, _scratch) = run(script.clone(), limits()).await;

        assert_eq!(ended.end, end, "{script:?}");
        assert_eq!(reminders(&ended.lines).len(), 2, "{script:?}");
        assert_eq!(turns(&ended.lines), [1, 2, 3], "{script:?}");
    }
}

#[tokio::test]
async fn a_usable_reply_starts_the_count_again() {
    let script = vec![
        empty(),
        typed(),
        runs("call_1"),
        typed(),
        empty(),
        done("done"),
    ];
    let (ended, _scratch) = run(script, limits()).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(reminders(&ended.lines).len(), 4);
}

#[tokio::test]
async fn an_answer_with_json_in_it_ends_the_session() {
    for answer in [
        r#"I set the new entry to {"name":"dates","args":{"start":"2027-01-10"}}"#,
        "The config is now:\n```json\n{\"name\": \"shell\", \"version\": 2}\n```",
        r#"A model writes {"name":"shell","args":{"command":"ls"}} there, and the parser reads it."#,
    ] {
        let (ended, _scratch) = run(vec![done(answer), done("never sent")], limits()).await;

        assert_eq!(ended.end, EndReason::Completed, "{answer}");
        assert_eq!(reminders(&ended.lines), [], "{answer}");
        assert_eq!(turns(&ended.lines), [1], "{answer}");
    }
}

#[tokio::test]
async fn text_beside_a_real_call_is_no_typed_call() {
    let both = reply(
        StopReason::ToolUse,
        vec![say(TYPED_CALL), shell("call_1", "true")],
    );
    let (ended, _scratch) = run(vec![both, done("done")], limits()).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(ended.intents(), ["call_1"]);
    assert_eq!(reminders(&ended.lines), []);
}

#[tokio::test]
async fn once_a_limit_is_reached_the_prompt_ends_as_not_done() {
    let one_turn = Limits {
        max_turns: 1,
        ..limits()
    };
    for last in [empty(), typed()] {
        let (ended, _scratch) = run(vec![last.clone()], one_turn).await;
        assert_eq!(ended.end, EndReason::NoUsableReply, "{last:?}");
        assert_eq!(reminders(&ended.lines), [], "{last:?}");
    }
}

#[tokio::test]
async fn after_the_finish_check_an_empty_reply_is_an_answer_and_a_typed_call_is_not() {
    let checked = |last: Vec<Reply>| {
        let first = vec![runs("call_1"), done("done")];
        run_checked([first, last].concat(), limits())
    };

    let (ended, _) = checked(vec![empty()]).await;
    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(reminders(&ended.lines), []);

    let (ended, _) = checked(vec![typed(), runs("call_2"), done("done")]).await;
    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(reminders(&ended.lines), [Guard::TypedCall]);
    assert_eq!(ended.intents(), ["call_1", "call_2"]);
}

#[tokio::test]
async fn work_that_goes_on_in_a_typed_call_after_the_finish_check_is_not_done() {
    let three_turns = Limits {
        max_turns: 3,
        ..limits()
    };
    for (typed_calls, limits) in [(3, limits()), (1, three_turns)] {
        let first = vec![runs("call_1"), done("done")];
        let script = [first, vec![typed(); typed_calls]].concat();
        let (ended, _) = run_checked(script, limits).await;
        assert_eq!(ended.end, EndReason::NoUsableReply, "{typed_calls}");
    }
}

#[tokio::test]
async fn a_session_stopped_after_any_line_resumes_with_one_reminder_for_each_such_reply() {
    let script = || vec![runs("call_1"), empty(), typed(), done("done")];
    let (whole, _scratch) = run(script(), limits()).await;
    assert_eq!(whole.end, EndReason::Completed);
    let result = whole
        .lines
        .iter()
        .position(|line| matches!(line.entry, Entry::ToolCallFinished { .. }))
        .unwrap();
    for kept in result + 1..whole.lines.len() {
        let kept = &whole.lines[..kept];
        let scratch = Scratch::new();
        write_record(&scratch, kept);
        let replied = kept
            .iter()
            .filter(|line| matches!(line.entry, Entry::AssistantMessage { .. }))
            .count();
        let model = ScriptedModel::new(script().into_iter().skip(replied).collect());
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let running = Running {
            handle: resume(stopped, resume_setup(limits()), None, model, None).unwrap(),
            events: Vec::new(),
        };
        let ended = running.end().await;

        let stopped_at = format!("stopped after line {}", kept.len() - 1);
        assert_eq!(ended.end, EndReason::Completed, "{stopped_at}");
        let lines = [kept, &ended.lines].concat();
        let both = [Guard::EmptyReply, Guard::TypedCall];
        assert_eq!(reminders(&lines), both, "{stopped_at}");
        assert_eq!(turns(&lines), [1, 2, 3, 4], "{stopped_at}");
    }
}

#[tokio::test]
async fn a_message_after_a_typed_call_follows_the_reminder_in_the_same_prompt() {
    let (whole, scratch) = run(vec![typed(), done("done")], limits()).await;
    let replied = whole
        .lines
        .iter()
        .position(|line| matches!(line.entry, Entry::AssistantMessage { .. }))
        .unwrap();
    write_record(&scratch, &whole.lines[..=replied]);

    let message = Command::Message("also check leap years".to_owned());
    let (lines, model) = answered(&scratch, message, vec![done("done")]).await;

    assert_eq!(ends(&lines), [EndReason::Completed]);
    let requests = model.requests();
    let messages = &requests[0].messages;
    assert_eq!(
        messages[messages.len() - 2..],
        [user(TYPED), user("also check leap years")]
    );
}
