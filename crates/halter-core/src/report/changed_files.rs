//! The files that a session changed, by name.

use std::collections::BTreeSet;
use std::path::Path;

use crate::digest::in_workspace;
use crate::event::{Line, ToolStatus};
use crate::model::Block;
use crate::past_calls::past_calls;
use crate::receipt::NotTracked;
use crate::rewind::session_changes::SessionChanges;
use crate::tool_call::{Checked, check};

/// The files that a session changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFiles {
    /// Their paths in the workspace, sorted. One outside it has its whole path.
    pub files: Vec<String>,
    /// How many more there are.
    pub more: u64,
    /// What says so.
    pub from: ChangesFrom,
}

/// What tells which files a session changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangesFrom {
    /// The snapshots around the calls, up to the last one.
    Snapshots {
        /// How many calls ran without a snapshot on both sides, so what they changed may be
        /// missing.
        calls_without_one: u32,
    },
    /// The edit tool's calls. What commands changed is not known.
    Edits,
}

impl ChangedFiles {
    /// Those of the files with `test` or `spec` in their path, in any case.
    pub fn tests(&self) -> impl Iterator<Item = &String> {
        self.files.iter().filter(|file| {
            let file = file.to_lowercase();
            file.contains("test") || file.contains("spec")
        })
    }
}

/// The files that the session of `lines` changed, by `changes` when the snapshots could be read.
pub(super) fn changed_files(lines: &[Line], changes: Option<&SessionChanges>) -> ChangedFiles {
    let edited = edited_files(lines);
    let Some(changes) = changes else {
        return ChangedFiles {
            files: edited.into_iter().collect(),
            more: 0,
            from: ChangesFrom::Edits,
        };
    };
    let mut files: BTreeSet<String> = edited
        .into_iter()
        .filter(|file| !is_in_snapshots(file, &changes.not_tracked))
        .collect();
    files.extend(changes.files.files.iter().map(|file| file.path.clone()));
    files.extend(changes.no_difference.iter().map(|file| file.path.clone()));
    ChangedFiles {
        files: files.into_iter().collect(),
        more: changes.files.more + changes.more_no_difference,
        from: ChangesFrom::Snapshots {
            calls_without_one: changes.calls_without_checkpoint,
        },
    }
}

/// Whether the snapshots cover `file`, when they leave out what lies outside the workspace and in
/// the places of `not_tracked`.
fn is_in_snapshots(file: &str, not_tracked: &NotTracked) -> bool {
    let NotTracked {
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders: _,
        not_known,
        more_paths: _,
    } = not_tracked;
    let is_outside = file.starts_with('/') || file.starts_with("../");
    let is_left_out = [
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        not_known,
    ]
    .into_iter()
    .flatten()
    .any(|place| Path::new(file).starts_with(place));
    !is_outside && !is_left_out
}

/// The files of the edits that worked, on a branch that a rewind left too.
fn edited_files(lines: &[Line]) -> BTreeSet<String> {
    let all: Vec<&Line> = lines.iter().collect();
    let edits = past_calls(&all).into_values().filter_map(|call| {
        let Block::ToolCall { name, input, .. } = call.block else {
            return None;
        };
        match check(name, input) {
            Checked::Edit { edit, .. } if call.status == ToolStatus::Completed => {
                Some(in_workspace(&all, &edit.path))
            }
            _ => None,
        }
    });
    edits.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_where_nobody_had_looked_is_not_in_the_snapshots() {
        let not_tracked = NotTracked {
            not_known: vec!["src".to_owned()],
            ..NotTracked::default()
        };
        assert!(!is_in_snapshots("src/dates.py", &not_tracked));
        assert!(is_in_snapshots("tests/test_dates.py", &not_tracked));
    }
}
