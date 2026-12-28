//! Sessions whose replies are cut off at the output limit: the reminder, how often it is sent and
//! how the prompt ends.

#![expect(
    clippy::unwrap_used,
    reason = "the helpers belong to the tests, where a panic is a failed test"
)]

use std::future::ready;

use halter_core::resume::reopen;
use halter_core::session::OpenSessionHandle;

use super::*;

const REMINDER: &str = "Your last reply was cut off at the output limit, so none of it was kept \
                        and none of its tool calls ran. Think briefly, then take the next step. \
                        Write a long file in several smaller calls.\n";

pub(super) fn cut_off() -> Result<ModelReply, ModelFailure> {
    reply(StopReason::OutputLimit, vec![shell("cut", "touch ran")])
}

pub(super) fn runs(id: &str) -> Result<ModelReply, ModelFailure> {
    let command = format!("echo {id} >> ledger");
    reply(StopReason::ToolUse, vec![shell(id, &command)])
}

pub(super) fn user(text: &str) -> Message {
    Message::User {
        text: text.to_owned(),
        pictures: Vec::new(),
    }
}

/// The texts of the reminders in the record.
fn reminders(lines: &[Line]) -> Vec<&str> {
    let reminder = |line| match line {
        &Line {
            entry:
                Entry::GuardMessage {
                    guard: Guard::CutOffReply,
                    ref text,
                    ..
                },
            ..
        } => Some(text.as_str()),
        _ => None,
    };
    lines.iter().filter_map(reminder).collect()
}

/// The numbers of the turns, once for one that was started again.
pub(super) fn turns(lines: &[Line]) -> Vec<u32> {
    let started = lines.iter().filter_map(|line| match line.entry {
        Entry::TurnStarted { turn, .. } => Some(turn),
        _ => None,
    });
    let mut turns: Vec<u32> = started.collect();
    turns.dedup();
    turns
}

pub(super) fn write_record(scratch: &Scratch, lines: &[Line]) {
    let text: String = lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap() + "\n")
        .collect();
    let folder = scratch.sessions().join(SESSION);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("record.jsonl"), text).unwrap();
}

#[tokio::test]
async fn a_cut_off_reply_is_followed_by_a_reminder_and_the_work_goes_on() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![cut_off(), runs("call_1"), done("done")]);
    let ended = Running::start(&scratch, limits(), &clock(), model.clone())
        .end()
        .await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(reminders(&ended.lines), [REMINDER]);
    assert_eq!(turns(&ended.lines), [1, 2, 3]);
    let requests = model.requests();
    assert_eq!(
        requests[1].messages,
        [requests[0].messages.clone(), vec![user(REMINDER)]].concat(),
        "nothing of the cut-off reply goes back"
    );
}

#[tokio::test]
async fn no_call_of_a_cut_off_reply_runs() {
    let half_written = reply(
        StopReason::OutputLimit,
        vec![
            shell("cut_1", "touch ran"),
            Block::MalformedToolCall {
                id: "cut_2".to_owned(),
                name: "shell".to_owned(),
                arguments: "{\"command\": \"touch ran".to_owned(),
                error: "EOF while parsing a string".to_owned(),
            },
        ],
    );
    let (ended, scratch) = run(vec![half_written, done("done")], limits()).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(ended.intents(), Vec::<String>::new());
    assert_eq!(ended.results(), []);
    assert!(!scratch.workspace().join("ran").exists());
}

#[tokio::test]
async fn a_third_cut_off_reply_in_a_row_ends_the_prompt() {
    let script = vec![cut_off(), cut_off(), cut_off(), done("never sent")];
    let (ended, _scratch) = run(script, limits()).await;

    assert_eq!(ended.end, EndReason::OutputLimit);
    assert_eq!(reminders(&ended.lines).len(), 2);
    assert_eq!(turns(&ended.lines), [1, 2, 3]);
}

#[tokio::test]
async fn a_complete_reply_starts_the_count_again() {
    let script = vec![
        cut_off(),
        cut_off(),
        runs("call_1"),
        cut_off(),
        cut_off(),
        done("done"),
    ];
    let (ended, _scratch) = run(script, limits()).await;

    assert_eq!(ended.end, EndReason::Completed);
    assert_eq!(reminders(&ended.lines).len(), 4);
}

/// A model whose reply is cut off after ten seconds.
struct SlowModel(ManualClock);

impl ModelClient for SlowModel {
    async fn call(
        &self,
        _request: &ModelRequest,
        _deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        self.0.advance(Duration::from_secs(10));
        ready(cut_off()).await
    }
}

#[tokio::test]
async fn no_reminder_is_sent_once_a_limit_is_reached() {
    let one_turn = Limits {
        max_turns: 1,
        ..limits()
    };
    let under_one_reply = Limits {
        max_cost_usd: Some(0.0005),
        ..limits()
    };
    for reached in [one_turn, under_one_reply] {
        let (ended, _scratch) = run(vec![cut_off()], reached).await;
        assert_eq!(ended.end, EndReason::OutputLimit, "{reached:?}");
        assert_eq!(reminders(&ended.lines), Vec::<&str>::new(), "{reached:?}");
    }

    let ten_seconds = Limits {
        max_seconds: 10,
        ..limits()
    };
    let scratch = Scratch::new();
    let clock = clock();
    let model = SlowModel(clock.clone());
    let ended = Running::start(&scratch, ten_seconds, &clock, model)
        .end()
        .await;
    assert_eq!(ended.end, EndReason::OutputLimit);
    assert_eq!(reminders(&ended.lines), Vec::<&str>::new());
}

#[tokio::test]
async fn a_session_stopped_after_any_line_resumes_with_one_reminder_for_each_cut_off_reply() {
    let script = || vec![runs("call_1"), cut_off(), cut_off(), done("done")];
    let (whole, _scratch) = run(script(), limits()).await;
    assert_eq!(whole.end, EndReason::Completed);
    // A command that was running when the session stopped has an unknown end, which other tests
    // cover, so the stops begin once its result is written.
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
        assert_eq!(reminders(&lines), [REMINDER; 2], "{stopped_at}");
        assert_eq!(turns(&lines), [1, 2, 3, 4], "{stopped_at}");
    }
}

/// A session that stopped right after `cut_offs` cut-off replies in a row, before what follows the
/// last one.
async fn stopped_after_cut_off_replies(cut_offs: usize) -> Scratch {
    let script = vec![cut_off(); 3];
    let (whole, scratch) = run(script, limits()).await;
    let last = whole
        .lines
        .iter()
        .enumerate()
        .filter(|(_, line)| matches!(line.entry, Entry::AssistantMessage { .. }))
        .nth(cut_offs - 1)
        .unwrap()
        .0;
    write_record(&scratch, &whole.lines[..=last]);
    scratch
}

/// Opens a stopped session so that it stays open, long after its prompt's time would have run
/// out, sends `command` and closes it once a prompt has ended.
pub(super) async fn answered(
    scratch: &Scratch,
    command: Command,
    script: Vec<Result<ModelReply, ModelFailure>>,
) -> (Vec<Line>, ScriptedModel) {
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
    let model = ScriptedModel::new(script);
    let setup = resume_setup(limits());
    let clock = setup.clock.clone();
    let mut handle: OpenSessionHandle = reopen(stopped, setup, model.clone(), None).unwrap();
    let mut lines = Vec::new();
    while let Some(event) = within_3_seconds(handle.events.recv()).await {
        let Event::Recorded(line) = event else {
            continue;
        };
        if matches!(line.entry, Entry::SessionResumed { .. }) {
            clock.advance(Duration::from_hours(6));
            handle.commands.send(command.clone()).await.unwrap();
        }
        let is_end = matches!(line.entry, Entry::PromptEnded { .. });
        lines.push(line);
        if is_end {
            handle.commands.send(Command::Close).await.unwrap();
        }
    }
    within_3_seconds(handle.finish()).await.unwrap();
    (lines, model)
}

pub(super) fn ends(lines: &[Line]) -> Vec<EndReason> {
    let end = |line: &Line| match &line.entry {
        Entry::PromptEnded { end, .. } => Some(end.clone()),
        _ => None,
    };
    lines.iter().filter_map(end).collect()
}

#[tokio::test]
async fn a_person_who_carries_on_after_a_cut_off_reply_gets_the_work_going_again() {
    let scratch = stopped_after_cut_off_replies(1).await;
    let (lines, model) = answered(&scratch, Command::CarryOn, vec![done("done")]).await;
    assert_eq!(ends(&lines), [EndReason::Completed]);
    assert_eq!(reminders(&lines), [REMINDER]);
    assert_eq!(
        model.requests()[0].messages.last(),
        Some(&user(REMINDER)),
        "the model is told before it goes on"
    );
}

#[tokio::test]
async fn a_message_after_a_cut_off_reply_follows_the_reminder_in_the_same_prompt() {
    let scratch = stopped_after_cut_off_replies(1).await;
    let message = Command::Message("also check leap years".to_owned());
    let (lines, model) = answered(&scratch, message, vec![done("done")]).await;
    assert_eq!(ends(&lines), [EndReason::Completed]);
    let requests = model.requests();
    let messages = &requests[0].messages;
    assert_eq!(
        messages[messages.len() - 2..],
        [user(REMINDER), user("also check leap years")]
    );
    assert!(
        !lines
            .iter()
            .any(|line| matches!(line.entry, Entry::PromptStarted { .. }))
    );
}

#[tokio::test]
async fn a_prompt_that_had_its_reminders_ends_when_it_is_carried_on() {
    let scratch = stopped_after_cut_off_replies(3).await;
    let (lines, model) = answered(&scratch, Command::CarryOn, Vec::new()).await;
    assert_eq!(ends(&lines), [EndReason::OutputLimit]);
    assert_eq!(reminders(&lines), Vec::<&str>::new());
    assert_eq!(model.requests().len(), 0);
}
