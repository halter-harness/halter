//! Rewinds a session while it stays open, with no checkpoints, so only the conversation goes back.

use halter_core::receipt::{FilesUntouched, Receipt, RewindKind};
use halter_core::rewind::{RewindRefused, RewindTo};
use halter_core::rewind_plan::Include;
use halter_core::rewind_targets::{TargetPlace, rewind_targets};

use super::*;

pub(super) fn conversation(target: u64) -> RewindTo {
    RewindTo {
        target,
        kind: RewindKind::Conversation,
        include: Include::default(),
    }
}

/// The line before the prompt with this number.
pub(super) fn before_prompt(lines: &[Line], number: u32) -> u64 {
    rewind_targets(lines)
        .expect("the record is new enough")
        .into_iter()
        .find(|target| {
            matches!(target.place, TargetPlace::BeforePrompt { prompt, .. } if prompt == number)
        })
        .expect("the prompt is in the conversation")
        .seq
}

impl Opened {
    pub(super) async fn prompt(&mut self, text: &str) -> EndReason {
        self.send(Command::Message(text.to_owned())).await;
        self.prompt_end().await
    }

    /// Reads events until one answers a question about a rewind. No line may come first.
    async fn answer(&mut self) -> Event {
        within_patience(async {
            match self.handle.events.recv().await.expect("an answer comes") {
                Event::Recorded(line) => panic!("a line came first: {line:?}"),
                answer => answer,
            }
        })
        .await
    }

    async fn refusal(&mut self) -> RewindRefused {
        match self.answer().await {
            Event::RewindRefused { why, .. } => why,
            other => panic!("the rewind was not refused: {other:?}"),
        }
    }

    pub(super) async fn rewound(&mut self) {
        self.until(|entry| matches!(entry, Entry::Rewound { .. }))
            .await;
    }
}

fn users(request: &ModelRequest) -> Vec<Message> {
    let of_the_user = |message: &&Message| matches!(message, Message::User { .. });
    request
        .messages
        .iter()
        .filter(of_the_user)
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_rewound_conversation_goes_on_without_what_it_left_and_can_be_taken_back() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(["one", "two", "three", "four"].map(done).to_vec());
    let mut session = Opened::new(&scratch, model.clone());
    session.prompt("first").await;
    session.prompt("second").await;
    let left_from = scratch.lines().len() as u64 - 1;

    let target = before_prompt(&scratch.lines(), 2);
    session.send(Command::Rewind(conversation(target))).await;
    session.rewound().await;
    session.prompt("third").await;
    session.send(Command::Rewind(conversation(left_from))).await;
    session.rewound().await;
    session.prompt("fourth").await;
    let lines = session.close().await;

    let requests = model.requests();
    assert_eq!(users(&requests[2]), ["first", "third"].map(user));
    assert_eq!(users(&requests[3]), ["first", "second", "fourth"].map(user));
    let parents: Vec<Option<u64>> = lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::Rewound { .. }))
        .map(|line| line.parent)
        .collect();
    assert_eq!(parents, [Some(target), Some(left_from)]);
    let numbers: Vec<u32> = lines
        .iter()
        .filter_map(|line| match line.entry {
            Entry::PromptStarted { prompt, .. } => Some(prompt),
            _ => None,
        })
        .collect();
    assert_eq!(numbers, [1, 2, 3, 4], "no number is used twice");
    let Some(Entry::PromptEnded { session_totals, .. }) = lines.last().map(|line| &line.entry)
    else {
        panic!("the last prompt ended");
    };
    assert_eq!(session_totals.turns, 4, "what was left still counts");
}

#[tokio::test]
async fn a_preview_says_what_a_rewind_would_do_and_leaves_no_line() {
    let scratch = Scratch::new();
    let mut session = Opened::new(&scratch, ScriptedModel::new(vec![done("one")]));
    session.prompt("first").await;
    let before = scratch.lines();
    let to = conversation(before_prompt(&before, 1));
    let with_files = RewindTo {
        kind: RewindKind::FilesAndConversation,
        ..to
    };
    // No command ran, so every host reached is known: none.
    let nothing = Receipt {
        network_known: true,
        ..Receipt::default()
    };
    let no_files = Receipt {
        files_untouched: Some(FilesUntouched::CheckpointsOff),
        ..nothing.clone()
    };

    for (asked, wanted) in [(to, nothing), (with_files, no_files)] {
        session.send(Command::PreviewRewind(asked)).await;
        let Event::RewindPreview { to, receipt } = session.answer().await else {
            panic!("the preview was refused");
        };
        assert_eq!((to, *receipt), (asked, wanted));
    }

    session.close().await;
    assert_eq!(scratch.lines(), before);
}

#[tokio::test]
async fn differences_of_a_rewind_that_touches_no_file_are_never_told() {
    let scratch = Scratch::new();
    let mut session = Opened::new(&scratch, ScriptedModel::new(vec![done("one")]));
    session.prompt("first").await;
    let to = conversation(before_prompt(&scratch.lines(), 1));

    session.send(Command::ReadDifferences(to)).await;
    session.send(Command::PreviewRewind(to)).await;
    session.send(Command::ReadDifferences(to)).await;
    session.send(Command::PreviewRewind(to)).await;

    for _ in 0..2 {
        assert!(matches!(
            session.answer().await,
            Event::RewindPreview { .. }
        ));
    }
    session.close().await;
}

#[tokio::test]
async fn a_rewind_that_cannot_be_done_says_why_and_leaves_no_line() {
    let scratch = Scratch::new();
    let mut session = Opened::new(&scratch, ScriptedModel::new(vec![done("one"), done("two")]));
    session.prompt("first").await;
    let before = scratch.lines();
    let files_only = RewindTo {
        kind: RewindKind::Files,
        ..conversation(before_prompt(&before, 1))
    };
    let mid_prompt = before.len() as u64 - 2;
    let checkpoints_off = RewindRefused::Files(FilesUntouched::CheckpointsOff);
    let cases = [
        (
            conversation(mid_prompt),
            RewindRefused::NotATarget(mid_prompt),
        ),
        (conversation(999), RewindRefused::NotATarget(999)),
        (files_only, checkpoints_off),
    ];

    for (to, why) in cases {
        session.send(Command::PreviewRewind(to)).await;
        assert_eq!(session.refusal().await, why);
        session.send(Command::Rewind(to)).await;
        assert_eq!(session.refusal().await, why);
    }

    assert_eq!(scratch.lines(), before);
    assert_eq!(session.prompt("second").await, EndReason::Completed);
    session.close().await;
}

#[tokio::test]
async fn a_rewind_asked_for_while_a_prompt_runs_is_dropped() {
    let scratch = Scratch::new();
    let (ready, go) = (scratch.pipe("ready"), scratch.pipe("go"));
    let model = ScriptedModel::new(vec![
        shell("call_1", &held_command(&ready, &go)),
        done("ok"),
    ]);
    let mut session = Opened::new(&scratch, model);
    session
        .send(Command::Message("list the files".to_owned()))
        .await;
    written(&ready).await;

    let to = conversation(before_prompt(&scratch.lines(), 1));
    session.send(Command::PreviewRewind(to)).await;
    session.send(Command::Rewind(to)).await;
    release(&go);
    assert_eq!(session.prompt_end().await, EndReason::Completed);
    session.close().await;

    assert!(!kinds(&scratch.lines()).contains(&"rewind_started".to_owned()));
}

#[tokio::test]
async fn a_rewind_stops_a_prompt_that_was_cut_off_unless_it_is_refused() {
    let scratch = Scratch::new();
    let script = vec![shell("call_1", COUNTED), done("done")];
    let record = one_prompt(&scratch, ByTurnModel(script)).await;
    let cut = text_through(&record, |entry| {
        matches!(entry, Entry::ToolCallStarted { .. })
    });
    fs::write(scratch.record_path(), cut).unwrap();
    let to = conversation(before_prompt(&scratch.lines(), 1));

    let model = ScriptedModel::new(vec![done("next")]);
    let mut session = reopened(&scratch, model.clone());
    session
        .until(|entry| matches!(entry, Entry::SessionResumed { .. }))
        .await;
    session.send(Command::Rewind(conversation(999))).await;
    assert_eq!(session.refusal().await, RewindRefused::NotATarget(999));
    session.send(Command::PreviewRewind(to)).await;
    assert!(matches!(
        session.answer().await,
        Event::RewindPreview { .. }
    ));
    session.send(Command::Rewind(to)).await;
    assert_eq!(session.prompt_end().await, EndReason::Cancelled);
    session.rewound().await;
    session.prompt("second").await;
    let sent = session.close().await;

    let expected = [
        "session_resumed",
        "tool_call_finished",
        "prompt_ended",
        "rewind_started",
        "rewound",
        "prompt_started",
        "turn_started",
        "assistant_message",
        "prompt_ended",
    ];
    assert_eq!(kinds(&sent), expected);
    let asked = users(&model.requests()[0]);
    let told = format!("{:?}", asked[0]);
    assert!(told.contains("the files were not put back"), "{told}");
    assert_eq!(asked[1..], [user("second")]);
    assert_eq!(times_run(&scratch), 1);
}

#[tokio::test]
async fn a_rewind_that_was_cut_off_is_finished_before_the_session_takes_a_prompt() {
    let scratch = Scratch::new();
    let mut session = Opened::new(&scratch, ScriptedModel::new(vec![done("one"), done("two")]));
    session.prompt("first").await;
    session.prompt("second").await;
    let target = before_prompt(&scratch.lines(), 2);
    session.send(Command::Rewind(conversation(target))).await;
    session.close().await;
    let record = fs::read_to_string(scratch.record_path()).unwrap();
    let cut = text_through(&record, |entry| {
        matches!(entry, Entry::RewindStarted { .. })
    });
    fs::write(scratch.record_path(), cut).unwrap();

    let model = ScriptedModel::new(vec![done("three")]);
    let mut session = reopened(&scratch, model.clone());
    session.prompt("third").await;
    let sent = session.close().await;

    assert_eq!(kinds(&sent)[..2], ["session_resumed", "rewound"]);
    let Entry::Rewound { closed_late, .. } = sent[1].entry else {
        unreachable!("the line was matched as rewound");
    };
    assert!(closed_late);
    assert_eq!(sent[1].parent, Some(target));
    assert_eq!(users(&model.requests()[0]), ["first", "third"].map(user));
}
