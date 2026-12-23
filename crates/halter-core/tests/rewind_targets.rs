//! Lists the lines that made-up records can be taken back to.

use halter_core::event::{Entry, Line};
use halter_core::receipt::RewindKind;
use halter_core::rewind::RewindRefused;
use halter_core::rewind_targets::{RewindTarget, TargetPlace, rewind_targets};

/// A session of four prompts, rewound after the second and rewound again after the third.
const REWOUND_RECORD: &str = include_str!("fixtures/rewound_record.jsonl");

fn rewound_lines() -> Vec<Line> {
    REWOUND_RECORD
        .lines()
        .map(|text| serde_json::from_str(text).expect("the fixture's lines are valid"))
        .collect()
}

fn before_prompt(line: &Line) -> RewindTarget {
    let Entry::PromptStarted { prompt, text, .. } = line.entry.clone() else {
        panic!("no prompt starts at {line:?}");
    };
    let place = TargetPlace::BeforePrompt {
        prompt,
        text,
        sent: line.ts,
    };
    RewindTarget {
        seq: line.seq - 1,
        place,
    }
}

fn before_rewind(line: &Line, after_prompt: Option<u32>, kind: RewindKind) -> RewindTarget {
    let place = TargetPlace::BeforeRewind {
        after_prompt,
        kind,
        rewound: line.ts,
    };
    RewindTarget {
        seq: line.seq - 1,
        place,
    }
}

#[test]
fn the_targets_are_the_conversations_prompts_and_where_each_rewind_began() {
    let lines = rewound_lines();

    // Prompt 3 is on a branch that the second rewind left, and the rewind of it leads there.
    assert_eq!(
        rewind_targets(&lines).unwrap(),
        [
            before_prompt(&lines[26]),
            before_rewind(&lines[24], Some(3), RewindKind::Conversation),
            before_rewind(&lines[18], Some(2), RewindKind::FilesAndConversation),
            before_prompt(&lines[9]),
            before_prompt(&lines[1]),
        ]
    );
}

#[test]
fn a_rewind_that_was_cut_off_is_no_target_and_the_one_before_it_is() {
    let lines = rewound_lines();

    assert_eq!(
        rewind_targets(&lines[..=24]).unwrap(),
        [
            before_prompt(&lines[20]),
            before_rewind(&lines[18], Some(2), RewindKind::FilesAndConversation),
            before_prompt(&lines[1]),
        ]
    );
}

#[test]
fn a_record_of_an_older_version_has_no_targets() {
    let mut lines = rewound_lines();
    let Entry::SessionStarted(manifest) = &mut lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    manifest.schema_version = 2;

    assert_eq!(rewind_targets(&lines), Err(RewindRefused::OlderRecord));
}
