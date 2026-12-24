//! Sessions whose model asks the advisor: what the advisor reads, how often it may be asked and when
//! Halter reminds the model of it.

#![expect(
    clippy::unwrap_used,
    reason = "the helpers belong to the tests, where a panic is a failed test"
)]

use halter_core::advisor::{ASK_ADVISOR, advisor_tool};
use halter_core::helper::SharedModel;
use halter_core::report::{ReachedBy, session_report};

use super::*;

const QUESTION: &str = "Should the end date count?";

fn asks(id: &str) -> Block {
    call(id, ASK_ADVISOR, json!({"question": QUESTION}))
}

/// Runs a session on one prompt whose model answers with `script` and whose advisor with `answers`.
async fn advised(
    setup: SessionSetup<ManualClock>,
    script: Vec<Result<ModelReply, ModelFailure>>,
    answers: Vec<Result<ModelReply, ModelFailure>>,
) -> (Ended, ScriptedModel) {
    let advisor = ScriptedModel::new(answers);
    let profile = PROFILE.replace("example-model-1", "example-advisor-1");
    let profile = Profile::from_toml(&profile).unwrap();
    let setup = SessionSetup {
        added_tools: vec![advisor_tool(profile, SharedModel::new(advisor.clone()))],
        ..setup
    };
    let model = ScriptedModel::new(script);
    let handle = start(setup, "fix the dates".to_owned(), model, None).unwrap();
    let running = Running {
        handle,
        events: Vec::new(),
    };
    (running.end().await, advisor)
}

#[tokio::test]
async fn the_advisor_reads_the_users_words_what_ran_and_the_question_and_has_no_tool() {
    let scratch = Scratch::new();
    let script = vec![
        reply(
            StopReason::ToolUse,
            vec![
                shell("call_1", "echo made-up output"),
                call(
                    "call_2",
                    "edit",
                    json!({"path": "new.py", "old_text": "", "new_text": "x = 1\n"}),
                ),
            ],
        ),
        reply(StopReason::ToolUse, vec![asks("call_3")]),
        done("all done"),
    ];
    let answers = vec![done("Yes, count it.")];
    let (session, advisor) = advised(setup(&scratch, limits(), &clock()), script, answers).await;

    assert_eq!(session.end, EndReason::Completed);
    let last = session.results().pop().unwrap();
    let answer = (
        "call_3".to_owned(),
        ToolStatus::Completed,
        "Yes, count it.".to_owned(),
    );
    assert_eq!(last, answer);
    let requests = advisor.requests();
    let [request] = requests.as_slice() else {
        panic!("one question is one model call: {}", requests.len());
    };
    assert!(
        request
            .system
            .starts_with("Another agent is working on a task")
    );
    assert!(!request.system.contains("sandbox"), "{}", request.system);
    assert_eq!(request.tools, []);
    let [Message::User { text, .. }] = request.messages.as_slice() else {
        panic!("it gets one message: {:?}", request.messages);
    };
    for part in [
        "<user_message>\nfix the dates\n</user_message>",
        "$ echo made-up output\n    made-up output",
        "Halter has no snapshots to make a diff from.",
        "changed these files:\n    new.py\n</what_changed>",
    ] {
        assert!(text.contains(part), "{part}\n---\n{text}");
    }
    let end = format!("<question>\n{QUESTION}\n</question>\n\n");
    assert!(text.ends_with(&end), "{text}");

    let report = session_report(&session.lines, None);
    let left = &report.left_machine.calls;
    let by = ReachedBy::Advisor("example-advisor-1".to_owned());
    assert_eq!(left.iter().map(|call| &call.by).collect::<Vec<_>>(), [&by]);
}

#[tokio::test]
async fn a_fourth_question_in_one_prompt_is_not_sent() {
    let scratch = Scratch::new();
    let ids = ["call_1", "call_2", "call_3", "call_4"];
    let script = vec![
        reply(StopReason::ToolUse, ids.map(asks).to_vec()),
        done("all done"),
    ];
    let answers = vec![done("one"), done("two"), done("three"), done("four")];
    let (session, advisor) = advised(setup(&scratch, limits(), &clock()), script, answers).await;

    assert_eq!(advisor.requests().len(), 3);
    let results = session.results();
    assert_eq!(results[2].2, "three");
    assert!(
        results[3]
            .2
            .starts_with("You have asked the advisor three times")
    );
}

#[tokio::test]
async fn an_advisor_that_gives_no_answer_leaves_the_model_to_go_on_alone() {
    let scratch = Scratch::new();
    let script = vec![
        reply(StopReason::ToolUse, vec![asks("call_1")]),
        done("done without it"),
    ];
    let refused = ModelFailure::BadRequest {
        message: "no such model".to_owned(),
    };
    let (session, _) = advised(
        setup(&scratch, limits(), &clock()),
        script,
        vec![Err(refused)],
    )
    .await;

    assert_eq!(session.end, EndReason::Completed);
    let (_, status, text) = session.results().pop().unwrap();
    assert_eq!(status, ToolStatus::Failed);
    assert!(text.contains("no such model"), "{text}");
}

/// Lets the waits after the first four failed model calls of the first helper pass.
async fn pass_its_waits(scratch: &Scratch, clock: &ManualClock) {
    let own = scratch
        .sessions()
        .join(SESSION)
        .join("helpers/1/record.jsonl");
    for passed in 0..4 {
        let wait = loop {
            let record = fs::read_to_string(&own).unwrap_or_default();
            let whole = record
                .split_inclusive('\n')
                .filter(|line| line.ends_with('\n'));
            let lines = whole.map(|line| serde_json::from_str::<Line>(line).unwrap());
            let mut waits = lines.filter_map(|line| match line.entry {
                Entry::ModelCallFailed { retry_in_ms, .. } => retry_in_ms,
                _ => None,
            });
            if let Some(wait) = waits.nth(passed) {
                break wait;
            }
            tokio::task::yield_now().await;
        };
        clock
            .advance_through_sleep(Duration::from_millis(wait))
            .await;
    }
}

#[tokio::test]
async fn nobody_waits_for_an_advisor_that_cannot_be_reached() {
    let scratch = Scratch::new();
    let clock = clock();
    let script = vec![
        reply(StopReason::ToolUse, vec![asks("call_1")]),
        done("done without it"),
    ];
    let waits = Limits {
        wait_for_model_minutes: 60,
        ..limits()
    };
    let down = vec![Err(ModelFailure::ServerError); 20];
    let session = advised(setup(&scratch, waits, &clock), script, down);
    let both = async { tokio::join!(session, pass_its_waits(&scratch, &clock)) };
    let ((session, advisor), ()) = within_3_seconds(Box::pin(both)).await;

    assert_eq!(session.end, EndReason::Completed);
    let (_, _, text) = session.results().pop().unwrap();
    assert!(text.contains("the provider had a server error"), "{text}");
    assert_eq!(advisor.requests().len(), 5);
}

#[tokio::test]
async fn a_question_to_the_advisor_is_no_change_of_the_sessions_without_a_sandbox_either() {
    let scratch = Scratch::new();
    let script = vec![
        reply(StopReason::ToolUse, vec![asks("call_1")]),
        done("all done"),
    ];
    let answers = vec![done("Yes, count it.")];
    let (session, _) = advised(setup(&scratch, limits(), &clock()), script, answers).await;

    let marked = session.lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallStarted {
            cannot_write_workspace,
            ..
        } => Some(*cannot_write_workspace),
        _ => None,
    });
    assert_eq!(marked, Some(true));
}

/// What the model read of each failure of a check that always fails.
fn failures(lines: &[Line]) -> Vec<&str> {
    let told = lines.iter().filter_map(|line| match &line.entry {
        Entry::GuardMessage {
            guard: Guard::Check,
            text,
            ..
        } => Some(text.as_str()),
        _ => None,
    });
    told.collect()
}

#[tokio::test]
async fn the_second_failure_of_the_check_reminds_the_model_of_the_advisor() {
    let replies = || (0..4).map(|_| done("done")).collect();
    let failing = |scratch: &Scratch| SessionSetup {
        check: Some("false".to_owned()),
        ..setup(scratch, limits(), &clock())
    };
    let scratch = Scratch::new();
    let (session, _) = advised(failing(&scratch), replies(), Vec::new()).await;
    let reminded: Vec<bool> = failures(&session.lines)
        .iter()
        .map(|text| text.ends_with("You can ask a stronger model for advice with ask_advisor."))
        .collect();
    assert_eq!(reminded, [false, true, false]);

    let scratch = Scratch::new();
    let handle = start(
        failing(&scratch),
        "fix the dates".to_owned(),
        ScriptedModel::new(replies()),
        None,
    );
    let without = Running {
        handle: handle.unwrap(),
        events: Vec::new(),
    };
    let without = without.end().await;
    assert!(
        failures(&without.lines)
            .iter()
            .all(|text| !text.contains(ASK_ADVISOR))
    );
}
