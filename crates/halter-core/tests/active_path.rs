//! Finds the active path of made-up records with and without rewinds.

use halter_core::active_path::active_path;
use halter_core::event::Line;
use serde_json::Value;

/// A session of four prompts, rewound after the second and rewound again after the third.
const REWOUND_RECORD: &str = include_str!("fixtures/rewound_record.jsonl");
/// The path after some number of that record's lines. The Python package's reader is tested
/// against the same file.
const ACTIVE_PATHS: &str = include_str!("fixtures/active_paths.json");

fn rewound_lines() -> Vec<Line> {
    REWOUND_RECORD
        .lines()
        .map(|text| serde_json::from_str(text).expect("the fixture's lines are valid"))
        .collect()
}

fn seqs(path: &[&Line]) -> Vec<u64> {
    path.iter().map(|line| line.seq).collect()
}

#[test]
fn the_path_leaves_out_the_branches_that_rewinds_left() {
    let lines = rewound_lines();
    let cases: Value = serde_json::from_str(ACTIVE_PATHS).unwrap();
    let cases = cases.as_object().unwrap();
    assert_eq!(cases.len(), 3);
    for (name, case) in cases {
        let count = usize::try_from(case["lines"].as_u64().unwrap()).unwrap();
        let expected: Vec<u64> = serde_json::from_value(case["path"].clone()).unwrap();
        assert_eq!(seqs(&active_path(&lines[..count])), expected, "{name}");
    }
}

#[test]
fn a_line_whose_parent_is_not_an_earlier_line_starts_the_path() {
    let mut lines = rewound_lines();
    lines.truncate(6);
    // Itself, a line after the end, and the largest number there is.
    for parent in [3, 100, u64::MAX] {
        lines[3].parent = Some(parent);
        assert_eq!(seqs(&active_path(&lines)), [3, 4, 5], "parent {parent}");
    }
}

#[test]
fn a_part_of_a_record_has_no_path_through_the_lines_it_lacks() {
    let lines = rewound_lines();
    assert_eq!(seqs(&active_path(&lines[2..5])), [4]);
    assert_eq!(active_path(&[]).len(), 0);
}
