//! What is told of the files and the checkboxes that a command changed when a credential of the session
//! is in them.

use std::fs;

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::sorting::SnapshotLimits;
use halter_core::clock::ManualClock;
use halter_core::event::Line;
use halter_core::parts::changed_by_command;
use halter_core::policy::CheckpointSettings;
use halter_core::rewind::checkbox_file::{ItemsAtTheEnd, checkbox_file, named_files};
use halter_core::rewind::part_changes::part_differences;
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::steps::Steps;
use serde_json::{Value, json};

use crate::cut_off_rewind::sandbox;
use crate::failed_snapshot::TOKEN;
use crate::store::{both_places, halter};
use crate::support::{Scratch, within_3_seconds};

const RECORD: &str = include_str!("../../../halter-core/tests/fixtures/record.jsonl");

/// The lines of a session whose command ran between the snapshots `before` and `after`.
fn record(before: &str, after: &str) -> Vec<Line> {
    let first = RECORD.lines().next().expect("the fixture has a first line");
    let lines = [
        serde_json::from_str(first).expect("the fixture's lines are JSON"),
        json!({"type": "prompt_started", "prompt": 1, "text": "save the setting, as in todo.md"}),
        json!({"type": "tool_call_started", "call_id": "call_1", "name": "shell",
            "input": {"command": "./save.sh"}, "before_sha256": null, "after_sha256": null,
            "workspace_before": before}),
        json!({"type": "tool_call_finished", "call_id": "call_1", "status": "completed",
            "output": "", "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0,
            "workspace_after": after}),
    ];
    let numbered = (0u64..).zip(lines).map(|(seq, mut line): (_, Value)| {
        line["seq"] = json!(seq);
        line["parent"] = json!(seq.checked_sub(1));
        line["ts"] = json!("2027-01-12T09:00:00.000Z");
        serde_json::from_value(line).expect("the made-up line is a valid line")
    });
    numbered.collect()
}

#[tokio::test]
async fn a_credential_in_a_file_that_a_command_changed_is_hidden() {
    let scratch = Scratch::new();
    let git = find_git().expect("the test machine has git");
    let [_, jobs] = both_places(&scratch, &git, halter());
    let clock = ManualClock::new("2027-01-12T10:00:00Z".parse().expect("the time is valid"));
    let settings = CheckpointSettings::default();
    let (name, program) = ("work-1".to_owned(), "program-1".to_owned());
    let store = CheckpointStore::open(jobs.clone(), name, program, &settings, &clock);
    let store = within_3_seconds(store).await.expect("the store opens");
    let setup = CheckpointSetup::On(Box::new(store));
    let limits = SnapshotLimits::DEFAULT;
    let mut snapshots = Vec::new();
    for text in ["token = none\n".to_owned(), format!("token = {TOKEN}\n")] {
        let list = format!("- [ ] Save {TOKEN}\n- [x] Read\n");
        for (path, text) in [("settings.ini", text), ("todo.md", list)] {
            let path = scratch.path("work").join(path);
            fs::write(path, text).expect("the folder is writable");
        }
        let mut progress = |_| ();
        let taken = jobs.snapshot("session-1", &limits, &clock, &mut progress);
        snapshots.push(
            within_3_seconds(taken)
                .await
                .expect("the snapshot is taken"),
        );
    }
    let lines = record(&snapshots[0], &snapshots[1]);
    let steps = Steps::of_prompt(&lines.iter().collect::<Vec<_>>(), 1);
    let changed = changed_by_command(&steps, 0).expect("the command changed a file");

    let sandbox = sandbox(&scratch);
    let read = part_differences(&changed, &setup, Some(&sandbox), &clock);

    let read = within_3_seconds(read).await.expect("the store reads");
    let told = format!("{:?}", read.expect("the store has both snapshots"));
    assert!(told.contains("token = [CI_TOKEN]"), "{told}");
    assert!(!told.contains(TOKEN), "{told}");

    let named = named_files("save the setting, as in todo.md", &steps).expect("it names a file");
    let read = checkbox_file(&named, &setup, Some(&sandbox), &clock);
    let read = within_3_seconds(read).await.expect("the store reads");
    let list = read.expect("the store has both snapshots");
    let ItemsAtTheEnd::Read(items) = list.items else {
        panic!("{list:?}");
    };
    assert_eq!(items[0].text, "Save [CI_TOKEN]");
}
