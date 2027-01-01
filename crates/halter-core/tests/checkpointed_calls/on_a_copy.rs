//! Tests of a session whose workspace is watched, so that its snapshots go on top of a copy.

use std::fs;
use std::time::Duration;

use halter_core::checkpoints::{CheckpointFailure, KEPT_FREE};
use halter_core::clock::{Clock as _, ManualClock};
use halter_core::event::{EndReason, Entry};
use halter_core::live_copy::{CopyStage, CopyState};
use halter_core::model::StopReason;
use halter_core::policy::{CheckpointSettings, Policy};
use halter_core::receipt::RewindKind;
use halter_core::resume::rewind;
use halter_core::rewind::RewindTo;
use halter_core::rewind_plan::Include;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::when_asked::WhenAsked;
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::{
    DONE, Running, Scratch, clock, close, edit, finished, hold, model, no_checkpoint, open, reply,
    said, say, send, shell, start, started, stopped, within_3_seconds,
};

/// What a copy says after its first group, when more are to come.
const BEGUN: &str =
    r#"echo '{"progress":{"copied":{"files":1,"read":1,"has_begun":true,"is_whole":false}}}'"#;

/// What a copy says that is whole at once.
const WHOLE: &str = r#"echo '{"progress":{"copied":{"files":1,"read":1,"has_begun":true,"is_whole":true}}}'
echo '{"answer":{"Ok":null}}'"#;

/// What a copy says that waits for room on the disk.
const LOW_DISK: &str = r#"echo '{"progress":{"low_disk":{"free":5}}}'"#;

/// The answer to a snapshot that finds its copy gone.
const NO_COPY: &str = r#"echo '{"answer":{"Ok":null}}'"#;

impl Scratch {
    /// Runs `script` in place of the answer to the job that copies the workspace.
    fn copying(&self, script: &str) {
        fs::write(self.path("store/answers/copy"), script).unwrap();
    }

    /// Has so many copies be whole at once, and each later one never.
    fn whole_at_most(&self, times: u32) {
        self.copying(&format!(
            "echo >> copies\nif [ $(wc -l < copies) -gt {times} ]; then {BEGUN}; exec sleep 100; fi\n\
             {WHOLE}"
        ));
    }

    /// Has the workspace differ by `changed` between the second snapshot and a later one, and by
    /// nothing between any others.
    fn changes_from_the_second(&self, changed: &Value) {
        let answer = format!(
            r#"answers=
            for number in $(printf '%s' "$job" | grep -o '"before":"snapshot [0-9]*' | grep -o '[0-9]*$'); do
                changes=
                [ "$number" = 2 ] && changes='{changed}'
                answers="$answers${{answers:+,}}{{\"changes\":[$changes]}}"
            done
            echo "{{\"answer\":{{\"Ok\":[$answers]}}}}""#
        );
        fs::write(self.path("store/answers/compare"), answer).unwrap();
    }

    /// The store that a program with these `settings` opens.
    async fn store_on(&self, settings: &CheckpointSettings) -> CheckpointStore {
        match self.store(settings).await {
            CheckpointSetup::On(store) => *store,
            CheckpointSetup::Off(reason) => panic!("{reason:?}"),
        }
    }

    /// The jobs of the kind `kind`, in order.
    fn jobs_of(&self, kind: &str) -> Vec<Value> {
        let mut jobs = self.jobs();
        jobs.retain(|job| job["job"] == kind);
        jobs
    }

    /// What each snapshot was asked to look at under `part`.
    fn looked_at(&self, part: &str) -> Vec<Value> {
        let jobs = self.jobs_of("snapshot_on_copy").into_iter();
        jobs.map(|job| job["paths"][part].clone()).collect()
    }
}

/// Waits for the end of the prompt while the copy never gets whole.
async fn end_while_copying(running: Running, clock: &ManualClock) -> Vec<crate::Line> {
    let (ended, ()) = tokio::join!(
        running.end(),
        clock.advance_through_sleep(Duration::from_millis(500))
    );
    assert_eq!(ended.0, EndReason::Completed);
    ended.1
}

/// Waits for the end of the prompt while the copy never gets whole, and lets no time pass before the
/// store's program was asked for `copies` copies in all. On a busy machine it may start later than that.
async fn end_once_copying(scratch: &Scratch, copies: usize, running: Running, clock: &ManualClock) {
    let time_passes = async {
        while scratch.jobs_of("copy").len() < copies {
            tokio::task::yield_now().await;
        }
        clock
            .advance_through_sleep(Duration::from_millis(500))
            .await;
    };
    let (ended, ()) = tokio::join!(running.end(), time_passes);
    assert_eq!(ended.0, EndReason::Completed);
}

#[tokio::test]
async fn a_snapshot_looks_only_at_what_changed_since_the_last_one() {
    let scratch = Scratch::watched();
    let script = vec![vec![
        shell("call_1", "echo one > state.txt"),
        shell("call_2", "true"),
        edit("call_3", "one", "two"),
    ]];

    let (end, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            finished("call_1", DONE, Some(3)),
            started("call_2", Some(4)),
            finished("call_2", DONE, Some(5)),
            started("call_3", Some(6)),
            finished("call_3", DONE, Some(7)),
        ]
    );
    assert_eq!(scratch.jobs_of("copy").len(), 1);
    assert_eq!(scratch.jobs_of("snapshot"), Vec::<Value>::new());
    let (nothing, state) = (json!([]), json!(["state.txt"]));
    let changed = scratch.looked_at("changed");
    let last = changed.last().unwrap().as_array().unwrap();
    assert!(last.contains(&state[0]), "{last:?}");
    let expected = [&nothing, &nothing, &state, &nothing, &nothing];
    assert_eq!(changed[..5].iter().collect::<Vec<_>>(), expected);
    // The file that is about to be edited is named before the edit, copied or not.
    let wanted = scratch.looked_at("wanted");
    let expected = [
        &nothing, &nothing, &nothing, &nothing, &nothing, &state, &nothing,
    ];
    assert_eq!(wanted.iter().collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn a_command_does_not_wait_for_the_whole_copy() {
    let scratch = Scratch::watched();
    scratch.copying(&format!("{BEGUN}\nexec sleep 100"));
    let clock = clock();
    let script = vec![vec![shell("call_1", "true")]];
    let running = scratch.start(&clock, script).await;

    let lines = end_while_copying(running, &clock).await;

    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(1)),
            finished("call_1", DONE, Some(2))
        ]
    );
}

#[tokio::test]
async fn a_copy_hears_of_each_command_before_that_asks_for_the_store() {
    let scratch = Scratch::watched();
    scratch.copying(&format!("{BEGUN}\nexec sleep 100"));
    let noted = scratch.path("store/halter.lock");
    fs::write(&noted, "").unwrap();
    let clock = clock();
    let start = clock.now();
    let time = || {
        let modified = fs::metadata(&noted).unwrap().modified().unwrap();
        Timestamp::try_from(modified).unwrap()
    };
    let script = vec![vec![shell("call_1", "true")]];
    let running = scratch.start(&clock, script).await;
    assert_ne!(time(), start);

    end_while_copying(running, &clock).await;

    assert_eq!(time(), start + Duration::from_millis(500));
}

#[tokio::test]
async fn a_new_session_of_the_program_goes_on_with_the_copy() {
    let scratch = Scratch::watched();
    scratch.copying(&format!("{BEGUN}\nexec sleep 100"));
    let settings = CheckpointSettings::default();
    let first = scratch.store_on(&settings).await;
    let start = |store: CheckpointStore, clock: &ManualClock| {
        let script = vec![vec![shell("call_1", "true")]];
        let checkpoints = CheckpointSetup::On(Box::new(store));
        let policy = Policy::default();
        scratch.start_asking(clock, script, policy, checkpoints, WhenAsked::Refuse)
    };
    let time = clock();
    end_once_copying(&scratch, 1, start(first.clone(), &time), &time).await;
    fs::write(scratch.path("workspace/between"), "").unwrap();
    fs::remove_dir_all(scratch.path("sessions")).unwrap();

    let mut second = scratch.store_on(&settings).await;
    assert!(second.share_the_copy_of(&first));
    let time = clock();
    end_once_copying(&scratch, 2, start(second, &time), &time).await;

    let programs: Vec<_> = scratch.jobs_of("copy").iter().map(program).collect();
    assert_eq!(programs.len(), 2);
    assert_eq!(programs[0], programs[1]);
    // What changed while no session ran is told to the first snapshot after it.
    let changed = scratch.looked_at("changed");
    let nothing = json!([]);
    assert_eq!(
        changed,
        [&nothing, &nothing, &json!(["between"]), &nothing].map(Value::clone)
    );
    // One with other limits covers other files.
    let small = CheckpointSettings {
        max_file_mb: 1,
        ..settings
    };
    let mut other = scratch.store_on(&small).await;
    assert!(!other.share_the_copy_of(&first));
}

fn program(job: &Value) -> String {
    job["program"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_copy_that_is_gone_is_made_again_before_the_snapshot() {
    let scratch = Scratch::watched();
    scratch.answer(2, NO_COPY);
    let script = vec![vec![shell("call_1", "true")]];

    let (end, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(3)),
            finished("call_1", DONE, Some(4))
        ]
    );
    assert_eq!(scratch.jobs_of("copy").len(), 2);
}

#[tokio::test]
async fn what_a_failed_snapshot_missed_is_in_the_next_one() {
    let scratch = Scratch::watched();
    scratch.fail(3, &CheckpointFailure::LockBusy);
    let script = vec![vec![
        shell("call_1", "echo one > state.txt"),
        shell("call_2", "true"),
    ]];

    let (_, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            no_checkpoint(Some("call_1"), CheckpointFailure::LockBusy),
            finished("call_1", DONE, None),
            started("call_2", Some(4)),
            finished("call_2", DONE, Some(5)),
        ]
    );
    let state = json!(["state.txt"]);
    assert_eq!(scratch.looked_at("changed")[2..4], [state.clone(), state]);
}

#[tokio::test]
async fn a_snapshot_that_took_too_long_has_the_copy_made_again() {
    let scratch = Scratch::watched();
    scratch.fail(3, &CheckpointFailure::TimedOut);
    scratch.answer(4, NO_COPY);
    let script = vec![vec![shell("call_1", "true"), shell("call_2", "true")]];

    let (_, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(
        said(&lines)[1..3],
        [
            no_checkpoint(Some("call_1"), CheckpointFailure::TimedOut),
            finished("call_1", DONE, None),
        ]
    );
    let lost_track = scratch.looked_at("lost_track");
    assert_eq!(
        lost_track,
        [false, false, false, true, false, false].map(Value::from)
    );
    assert_eq!(scratch.jobs_of("copy").len(), 2);
}

/// Starts a prompt whose third snapshot takes too long, so that nobody can tell all that changed,
/// and whose fourth one finds the copy gone for that.
async fn start_losing_track(scratch: &Scratch, clock: &ManualClock) -> Running {
    scratch.fail(3, &CheckpointFailure::TimedOut);
    scratch.answer(4, NO_COPY);
    let script = vec![vec![shell("call_1", "true"), shell("call_2", "true")]];
    scratch.start(clock, script).await
}

#[tokio::test]
async fn a_snapshot_that_lost_track_waits_a_while_for_the_whole_copy() {
    let scratch = Scratch::watched();
    scratch.whole_at_most(1);
    let clock = clock();
    let running = start_losing_track(&scratch, &clock).await;
    let limit = Duration::from_mins(1);

    let (ended, ()) = tokio::join!(end_while_copying(running, &clock), async {
        within_3_seconds(clock.sleep_begins(limit)).await;
        assert_eq!(scratch.looked_at("lost_track").len(), 4);
        clock.advance(limit);
    });

    assert_eq!(
        said(&ended).last(),
        Some(&finished("call_2", DONE, Some(6)))
    );
}

#[tokio::test]
async fn the_wait_for_the_whole_copy_leaves_time_for_the_snapshot_and_goes_on_in_the_next_one() {
    let scratch = Scratch::watched();
    scratch.whole_at_most(1);
    scratch.fail(3, &CheckpointFailure::TimedOut);
    scratch.answer(4, NO_COPY);
    let clock = clock();
    let policy = Policy::default();
    let checkpoints = scratch.store(&policy.checkpoints).await;
    let mut setup = scratch.setup(&clock, policy, checkpoints, WhenAsked::Refuse);
    setup.limits.max_seconds = 44;
    let script = vec![vec![shell("call_1", "true"), shell("call_2", "true")]];
    let handle = start(setup, "change the state".to_owned(), model(script), None).unwrap();
    let running = Running {
        handle,
        lines: Vec::new(),
    };

    // Each waits for half of the prompt's time that is left.
    let ((end, lines), ()) = tokio::join!(running.end(), async {
        for left in [44, 22] {
            // The machine sleeps for an hour, which counts for neither wait.
            clock.advance_asleep(Duration::from_hours(1));
            let wait = clock.advance_through_sleep(Duration::from_secs(left / 2));
            within_3_seconds(wait).await;
        }
    });

    assert_eq!(end, EndReason::Completed);
    let expected = [
        started("call_2", Some(5)),
        finished("call_2", DONE, Some(6)),
    ];
    assert_eq!(said(&lines)[3..], expected);
}

#[tokio::test]
async fn a_wait_for_the_whole_copy_outlasts_new_ignore_rules() {
    let scratch = Scratch::watched();
    scratch.whole_at_most(2);
    scratch.answer(5, NO_COPY);
    let clock = clock();
    let running = start_losing_track(&scratch, &clock).await;
    let limit = Duration::from_mins(1);

    let (lines, ()) = tokio::join!(end_while_copying(running, &clock), async {
        within_3_seconds(async {
            while scratch.looked_at("lost_track").len() < 5 {
                tokio::task::yield_now().await;
            }
            clock.sleep_begins(limit).await;
        })
        .await;
        clock.advance(limit);
    });

    assert_eq!(
        said(&lines).last(),
        Some(&finished("call_2", DONE, Some(7)))
    );
}

#[tokio::test]
async fn no_snapshot_waits_for_the_whole_copy_once_one_went_on_top_of_it() {
    let scratch = Scratch::watched();
    scratch.whole_at_most(2);
    // The one before the second call is on the whole copy, and the one after it finds new rules.
    scratch.answer(6, NO_COPY);
    let clock = clock();
    let running = start_losing_track(&scratch, &clock).await;

    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::Completed);
    assert_eq!(
        said(&lines).last(),
        Some(&finished("call_2", DONE, Some(7)))
    );
}

#[tokio::test]
async fn a_snapshot_that_waits_for_the_whole_copy_fails_at_once_on_a_nearly_full_disk() {
    let scratch = Scratch::watched();
    scratch.copying(&format!(
        "if [ -f again ]; then {LOW_DISK}; exec sleep 100; fi\ntouch again\n{WHOLE}"
    ));
    let clock = clock();
    let running = start_losing_track(&scratch, &clock).await;

    let (end, lines) = running.end().await;

    assert_eq!(end, EndReason::Completed);
    let low = CheckpointFailure::LowDisk { free: 5 };
    let expected = [
        no_checkpoint(Some("call_2"), low.clone()),
        started("call_2", None),
        no_checkpoint(Some("call_2"), low),
        finished("call_2", DONE, None),
    ];
    assert_eq!(said(&lines)[3..], expected);
}

#[tokio::test]
async fn a_cancel_ends_only_the_wait_for_the_whole_copy() {
    let scratch = Scratch::watched();
    scratch.whole_at_most(1);
    scratch.fail(2, &CheckpointFailure::TimedOut);
    scratch.answer(3, NO_COPY);
    let clock = clock();
    let script = vec![vec![shell("call_1", "true")]];
    let running = scratch.start(&clock, script).await;
    let commands = running.handle.commands.clone();

    let ((end, lines), ()) = tokio::join!(running.end(), async {
        within_3_seconds(clock.sleep_begins(Duration::from_mins(1))).await;
        commands.send(Command::Cancel).await.unwrap();
        // The session goes on while somebody can still send it commands.
        drop(commands);
    });

    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(
        said(&lines).last(),
        Some(&finished("call_1", DONE, Some(4)))
    );
}

#[tokio::test]
async fn the_first_snapshot_waits_for_the_whole_copy_again_however_long_the_first_one_took() {
    let scratch = Scratch::watched();
    let gate = scratch.path("gate");
    let wait = format!("until [ -e {} ]; do :; done", gate.display());
    scratch.copying(&format!(
        "{BEGUN}\nif [ -f again ]; then exec sleep 100; fi\ntouch again\n{wait}\n{WHOLE}"
    ));
    scratch.fail(2, &CheckpointFailure::TimedOut);
    scratch.answer(3, NO_COPY);
    let clock = clock();
    let policy = Policy::default();
    let checkpoints = scratch.store(&policy.checkpoints).await;
    let setup = scratch.setup(&clock, policy, checkpoints, WhenAsked::Refuse);
    let call = |id| shell(id, "true");
    let end = reply(StopReason::EndTurn, vec![say("done")]);
    let replies = [vec![call("call_1")], vec![call("call_2"), call("call_3")]];
    let [first, second] = replies.map(|calls| reply(StopReason::ToolUse, calls));
    let replies = vec![first, end, second];
    let mut session = open(setup, ScriptedModel::new(replies), None).unwrap();
    send(&session, "run it").await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_millis(500))).await;
    loop {
        let event = within_3_seconds(session.events.recv()).await.unwrap();
        if matches!(event, Event::Recorded(line) if matches!(line.entry, Entry::PromptEnded { .. }))
        {
            break;
        }
    }

    clock.advance(Duration::from_mins(2));
    fs::write(gate, "").unwrap();
    let starts_over = async {
        while scratch.jobs_of("copy").len() < 2 {
            tokio::task::yield_now().await;
        }
    };
    within_3_seconds(starts_over).await;
    // A command waits beside it, but no longer than a minute. So the next ones are the commands'.
    send(&session, "run it").await;
    within_3_seconds(clock.advance_through_sleep(Duration::from_mins(1))).await;
    let mut lines = Vec::new();
    while said(&lines).len() < 4 {
        let event = within_3_seconds(session.events.recv()).await.unwrap();
        if let Event::Recorded(line) = event {
            lines.push(line);
        }
    }
    let expected = [
        started("call_2", Some(4)),
        finished("call_2", DONE, Some(5)),
        started("call_3", Some(6)),
        finished("call_3", DONE, Some(7)),
    ];
    assert_eq!(said(&lines), expected);
    close(session).await;
}

#[tokio::test]
async fn a_rewind_does_not_wait_long_for_the_whole_copy() {
    let scratch = Scratch::watched();
    let script = vec![vec![shell("call_1", "true")]];
    scratch.start(&clock(), script).await.end().await;
    let earlier = u32::try_from(scratch.looked_at("wanted").len()).unwrap();
    scratch.whole_at_most(1);
    let file = |contents: &str| json!({"at": "file", "contents": contents, "mode": 420});
    scratch.changes_from_the_second(
        &json!({"path": "state.txt", "before": file("a"), "after": file("b")}),
    );
    scratch.fail(earlier + 1, &CheckpointFailure::TimedOut);
    scratch.answer(earlier + 2, NO_COPY);

    let (stopped, setup) = stopped(&scratch, None).await;
    let clock = setup.clock.clone();
    let to = RewindTo {
        target: 0,
        kind: RewindKind::FilesAndConversation,
        include: Include::default(),
    };
    let mut rewinding = Box::pin(rewind(stopped, setup, to));
    // Each step has the time to itself, since a slow machine takes long to start all the programs.
    for _the_snapshot in ["before", "after"] {
        tokio::select! {
            rewound = &mut rewinding => panic!("it does not wait: {rewound:?}"),
            () = within_3_seconds(clock.advance_through_sleep(Duration::from_secs(5))) => {}
        }
    }
    let rewound = within_3_seconds(rewinding).await;

    assert!(matches!(
        rewound.unwrap().unwrap().entry,
        Entry::Rewound { .. }
    ));
}

#[tokio::test]
async fn a_snapshot_does_not_wait_for_a_copy_that_was_not_whole_before() {
    let scratch = Scratch::watched();
    // Once the snapshot finds it gone, it says that it begins until the next snapshot goes on top.
    // It can't know when Halter has heard of that, and saying it all along keeps a machine busy.
    let (_, wait) = hold(&scratch);
    scratch.copying(&format!(
        "{BEGUN}\n{wait}\nuntil [ -e on_top ]; do {BEGUN}; done\nexec sleep 100"
    ));
    let clock = clock();
    scratch.fail(3, &CheckpointFailure::TimedOut);
    scratch.answer(4, &format!("echo > hold\n{NO_COPY}"));
    scratch.answer(5, r#"touch on_top; echo '{"answer":{"Ok":"snapshot 5"}}'"#);
    let script = vec![vec![shell("call_1", "true"), shell("call_2", "true")]];
    let running = scratch.start(&clock, script).await;

    let lines = end_while_copying(running, &clock).await;

    assert_eq!(
        said(&lines).last(),
        Some(&finished("call_2", DONE, Some(5)))
    );
}

#[tokio::test]
async fn a_snapshot_does_not_wait_for_the_whole_copy_after_new_ignore_rules() {
    let scratch = Scratch::watched();
    scratch.whole_at_most(1);
    scratch.answer(3, NO_COPY);
    let clock = clock();
    let script = vec![vec![shell("call_1", "true")]];
    let running = scratch.start(&clock, script).await;

    let lines = end_while_copying(running, &clock).await;

    assert_eq!(
        said(&lines).last(),
        Some(&finished("call_1", DONE, Some(4)))
    );
}

#[tokio::test]
async fn a_nearly_full_disk_is_said_and_holds_no_command_up() {
    let scratch = Scratch::watched();
    scratch.copying(&format!("{LOW_DISK}\nexec sleep 100"));
    let script = vec![vec![shell("call_1", "true")]];

    let (end, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(end, EndReason::Completed);
    let failure = CheckpointFailure::LowDisk { free: 5 };
    assert_eq!(
        said(&lines),
        [
            no_checkpoint(None, failure.clone()),
            no_checkpoint(Some("call_1"), failure.clone()),
            started("call_1", None),
            no_checkpoint(Some("call_1"), failure),
            finished("call_1", DONE, None),
        ]
    );
}

/// How far the copy is, as an open session tells next.
async fn told_of_copy(session: &mut OpenSessionHandle) -> CopyState {
    newest_on_copy(session).await.expect("there is a copy")
}

/// The same, or none when there is no copy any more.
async fn newest_on_copy(session: &mut OpenSessionHandle) -> Option<CopyState> {
    loop {
        let event = within_3_seconds(session.events.recv()).await.unwrap();
        if let Event::WorkspaceCopy(state) = event {
            return state;
        }
    }
}

#[tokio::test]
async fn an_open_session_tells_how_far_the_copy_is_and_that_it_waits_for_room() {
    let scratch = Scratch::watched();
    let next = scratch.path("next");
    let wait = format!("until [ -e {} ]; do :; done", next.display());
    let low_disk = r#"echo '{"progress":{"low_disk":{"free":7}}}'"#;
    scratch.copying(&format!(
        "{BEGUN}\n{wait}\n{BEGUN}\n{low_disk}\nexec sleep 100"
    ));
    let clock = clock();
    let mut session = scratch.open_at(&clock, Vec::new()).await;
    let state = |stage, files| CopyState {
        stage,
        files,
        watches_to_allow: None,
    };

    // What comes in quick succession is told of once.
    let mut told = told_of_copy(&mut session).await;
    while told != state(CopyStage::Copying, 1) {
        assert_eq!(told, state(CopyStage::Starting, 0));
        clock
            .advance_through_sleep(Duration::from_millis(250))
            .await;
        told = told_of_copy(&mut session).await;
    }
    fs::write(next, "").unwrap();
    while told != state(CopyStage::LowDisk { free: 7 }, 2) {
        assert_eq!(told.stage, CopyStage::Copying);
        clock
            .advance_through_sleep(Duration::from_millis(250))
            .await;
        told = told_of_copy(&mut session).await;
    }
}

#[tokio::test]
async fn an_open_session_tells_that_there_is_no_copy_once_the_watch_ends() {
    let scratch = Scratch::watched();
    let clock = clock();
    let mut session = scratch.open_at(&clock, Vec::new()).await;
    while told_of_copy(&mut session).await.stage != CopyStage::Whole {
        clock
            .advance_through_sleep(Duration::from_millis(250))
            .await;
    }
    let workspace = scratch.path("workspace");
    fs::rename(&workspace, scratch.path("elsewhere")).unwrap();
    fs::create_dir(&workspace).unwrap();
    // How far it is can be told once more before the watch notices.
    let mut told = Some(CopyStage::Whole);
    while told.is_some() {
        assert_eq!(told, Some(CopyStage::Whole));
        clock
            .advance_through_sleep(Duration::from_millis(250))
            .await;
        told = newest_on_copy(&mut session).await.map(|copy| copy.stage);
    }
}

#[tokio::test]
async fn a_rewind_looks_at_what_the_session_changed_before_the_copy_gets_there() {
    let scratch = Scratch::watched();
    let script = vec![vec![shell("call_1", "echo one > state.txt")]];
    let (_, lines) = scratch.start(&clock(), script).await.end().await;
    let said = said(&lines);
    assert_eq!(
        said,
        [
            started("call_1", Some(2)),
            finished("call_1", DONE, Some(3))
        ]
    );
    let file = |contents: &str| json!({"at": "file", "contents": contents, "mode": 420});
    let changed = json!({"path": "state.txt", "before": file("a"), "after": file("b")});
    scratch.changes_from_the_second(&changed);
    let earlier = scratch.looked_at("wanted").len();

    let (stopped, setup) = stopped(&scratch, None).await;
    let to = RewindTo {
        target: 0,
        kind: RewindKind::FilesAndConversation,
        include: Include::default(),
    };
    let rewound = within_3_seconds(Box::pin(rewind(stopped, setup, to))).await;

    let Entry::Rewound { receipt, .. } = rewound.unwrap().unwrap().entry else {
        panic!("the rewind is done");
    };
    assert_eq!(receipt.restored.len() + receipt.left_alone.len(), 1);
    // The program's first snapshot, then the one before the rewind and the one after it.
    let state = json!(["state.txt"]);
    assert_eq!(
        scratch.looked_at("wanted")[earlier..],
        [json!([]), state.clone(), state]
    );
    // It can make room on a disk that is nearly full.
    let jobs = scratch.jobs_of("snapshot_on_copy");
    let least_free = jobs[earlier..].iter().map(|job| job["least_free"].clone());
    let least_free: Vec<_> = least_free.collect();
    assert_eq!(least_free, [json!(KEPT_FREE), json!(0), json!(0)]);
}

#[tokio::test]
async fn a_watch_that_fails_for_a_moment_ends_no_checkpoints_in_a_large_workspace() {
    let scratch = Scratch::watched();
    // The whole workspace is over the limit, which only a snapshot without the copy has.
    let over = CheckpointFailure::OverLimit { files: 9, bytes: 9 };
    scratch.fail(3, &over);
    scratch.fail(4, &over);
    let markers = scratch.path("store/markers");
    let moved = scratch.path("store/moved");
    let (markers, moved) = (markers.display(), moved.display());
    let script = vec![vec![
        shell("call_1", &format!("mv {markers} {moved}")),
        shell("call_2", &format!("mv {moved} {markers}")),
    ]];

    let (_, lines) = scratch.start(&clock(), script).await.end().await;

    assert_eq!(
        said(&lines),
        [
            started("call_1", Some(2)),
            no_checkpoint(Some("call_1"), over.clone()),
            finished("call_1", DONE, None),
            no_checkpoint(Some("call_2"), over),
            started("call_2", None),
            finished("call_2", DONE, Some(5)),
        ]
    );
}

#[tokio::test]
async fn a_new_session_does_not_fail_for_a_reason_that_is_gone() {
    let scratch = Scratch::watched();
    scratch.copying(&format!("{LOW_DISK}\nexec sleep 100"));
    let settings = CheckpointSettings::default();
    let first = scratch.store_on(&settings).await;
    let script = || vec![vec![shell("call_1", "true")]];
    let start = |store: CheckpointStore| {
        let checkpoints = CheckpointSetup::On(Box::new(store));
        let policy = Policy::default();
        scratch.start_asking(&clock(), script(), policy, checkpoints, WhenAsked::Refuse)
    };
    start(first.clone()).end().await;
    fs::remove_dir_all(scratch.path("sessions")).unwrap();
    fs::remove_file(scratch.path("store/answers/copy")).unwrap();

    let mut second = scratch.store_on(&settings).await;
    assert!(second.share_the_copy_of(&first));
    let (_, lines) = start(second).end().await;

    let expected = [
        started("call_1", Some(2)),
        finished("call_1", DONE, Some(3)),
    ];
    assert_eq!(said(&lines), expected);
}
