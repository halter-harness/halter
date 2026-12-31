//! Keeps the work as it was while an inspector tries it: puts back what its commands changed, and
//! tells what could not be put back.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{Session, SessionError};
use crate::checkpoint_store::repository_state::{RepositoryState, repository_state};
use crate::checkpoints::CheckpointsOff;
use crate::clock::Clock;
use crate::event::{Entry, Line};
use crate::file_stamps::FileStamps;
use crate::model::ModelClient;
use crate::receipt::{Receipt, RewindKind};
use crate::rewind::RewindTo;
use crate::rewind_plan::Include;
use crate::rewind_plan::not_covered::repository_change;
use crate::rewind_targets::rewind_targets;
use crate::session_checkpoints::{CheckpointSetup, Snapshots};
use crate::staged_files::staged_files;

/// A workspace at one moment, as its files show it without a snapshot.
pub(super) struct WorkspaceState {
    files: FileStamps,
    repository: Option<RepositoryState>,
    staged: Option<String>,
}

impl WorkspaceState {
    pub(super) async fn of(workspace: &Path) -> WorkspaceState {
        let workspace: PathBuf = workspace.to_owned();
        let read = move || WorkspaceState {
            files: FileStamps::of(&workspace),
            repository: repository_state(&workspace),
            staged: staged_files(&workspace),
        };
        tokio::task::spawn_blocking(read)
            .await
            .expect("reading the workspace does not panic")
    }
}

/// What an inspector left of its changes to the workspace.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Left {
    /// The files it changed that are as they were.
    pub(super) put_back: Vec<String>,
    /// The files it changed that may not be, or the folder that no snapshot covers around them.
    pub(super) not_put_back: Vec<String>,
    /// Whether the project's repository or what is staged in it changed.
    pub(super) repository_moved: bool,
}

impl Left {
    /// What the inspector with the record `lines` left in `workspace`, which was as `before` when it
    /// started.
    ///
    /// Its snapshots tell its changes from anyone else's. Where one is missing or covers no such
    /// file, or where the receipt does not name every path, a file that changed meanwhile counts as
    /// changed by it.
    pub(super) async fn by(lines: &[Line], before: &WorkspaceState, workspace: &Path) -> Left {
        if !has_called(lines) {
            return Left::default();
        }
        let now = WorkspaceState::of(workspace).await;
        let receipt = lines.iter().find_map(|line| match &line.entry {
            Entry::Rewound { receipt, .. } => Some(Receipt::clone(receipt)),
            _ => None,
        });
        let names_all = receipt.as_ref().is_some_and(|receipt| {
            receipt.calls_without_checkpoint == 0
                && receipt.more_left_alone == 0
                && receipt.not_tracked.more_paths == 0
        });
        let receipt = receipt.unwrap_or_default();
        let not_tracked = receipt.not_tracked;
        let put_back: BTreeSet<String> = names(receipt.restored, |restored| restored.path);
        let mut not_put_back = names(receipt.left_alone, |left| left.path);
        for path in before.files.changed_in(&now.files) {
            let path = path.to_string();
            match not_tracked.place_of(&path) {
                Some(place) => not_put_back.insert(place.to_owned()),
                None => !names_all && !put_back.contains(&path) && not_put_back.insert(path),
            };
        }
        not_put_back.extend(not_tracked.changed_large_files);
        let moved = repository_change(before.repository.as_ref(), now.repository.as_ref());
        Left {
            put_back: put_back.into_iter().collect(),
            not_put_back: not_put_back.into_iter().collect(),
            repository_moved: moved.is_some() || before.staged != now.staged,
        }
    }
}

fn names<T>(paths: Vec<T>, name: impl Fn(T) -> String) -> BTreeSet<String> {
    paths.into_iter().map(name).collect()
}

fn has_called(lines: &[Line]) -> bool {
    let called = |line: &Line| matches!(line.entry, Entry::ToolCallStarted { .. });
    lines.iter().any(called)
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// The snapshots of an inspector that starts now: in the session's own store when that `works`,
    /// which a snapshot just before it shows.
    pub(super) fn checkpoints_of_inspector(&self, works: bool) -> CheckpointSetup {
        let snapshots = self.checkpoints.snapshots().filter(|_| works);
        snapshots.map_or_else(
            // Not a reason of the user's own, so that the gate refuses what would lose files.
            || {
                CheckpointSetup::Off(CheckpointsOff::StoreFailed {
                    problem: "the inspected session has no snapshot of the work".to_owned(),
                })
            },
            Snapshots::setup,
        )
    }

    /// Puts the workspace's files back as they were before the first call of this session, but for
    /// what someone else changed. When that can't be done, the record has no line of it and the
    /// files stay as they are.
    pub(super) async fn put_files_back(&mut self) -> Result<(), SessionError> {
        if !has_called(&self.log.lines) {
            return Ok(());
        }
        let targets = rewind_targets(&self.log.lines).unwrap_or_default();
        let first = targets
            .last()
            .expect("a session that made a call had a prompt");
        let to = RewindTo {
            target: first.seq,
            kind: RewindKind::Files,
            include: Include::default(),
        };
        // A refusal says why, and the session that started this one names the files instead.
        let _ = self.rewind(to).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receipt::{LeftAlonePath, LeftAloneReason, NotTracked, RestoreAction, RestoredPath};

    /// The lines of an inspector that made a call, and was rewound with `receipt`.
    fn lines(receipt: Option<Receipt>) -> Vec<Line> {
        let line = |entry| Line {
            seq: 0,
            parent: None,
            ts: jiff::Timestamp::UNIX_EPOCH,
            entry,
        };
        let called = Entry::ToolCallStarted {
            call_id: "h1".to_owned(),
            name: "shell".to_owned(),
            input: Box::default(),
            before_sha256: None,
            after_sha256: None,
            workspace_before: None,
            server: None,
            cannot_write_workspace: false,
            settled_by: None,
        };
        let rewound = receipt.map(|receipt| Entry::Rewound {
            target: 0,
            kind: RewindKind::Files,
            receipt: Box::new(receipt),
            message: None,
            workspace_after: None,
            closed_late: false,
        });
        [called].into_iter().chain(rewound).map(line).collect()
    }

    /// A receipt that put `restored` back and left `alone` and `large`.
    fn receipt(calls_without_checkpoint: u32) -> Receipt {
        Receipt {
            restored: vec![RestoredPath {
                path: "restored".to_owned(),
                action: RestoreAction::Removed,
                beside_jobs: Vec::new(),
            }],
            left_alone: vec![LeftAlonePath {
                path: "alone".to_owned(),
                reason: LeftAloneReason::ChangedOutsideHalter,
            }],
            not_tracked: NotTracked {
                ignored_folders: vec!["ignored".to_owned(), "untouched".to_owned()],
                changed_large_files: vec!["large".to_owned()],
                ..NotTracked::default()
            },
            calls_without_checkpoint,
            ..Receipt::default()
        }
    }

    #[tokio::test]
    async fn a_changed_file_is_named_where_the_receipt_can_not_tell_of_it() {
        let folder = std::env::temp_dir().join(format!("halter-left-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("ignored")).unwrap();
        let before = WorkspaceState::of(&folder).await;
        for name in ["alone", "ignored/a", "ignored/b", "restored", "seen"] {
            std::fs::write(folder.join(name), "").unwrap();
        }
        let by = async |lines: Vec<Line>| {
            let left = Left::by(&lines, &before, &folder).await;
            (left.put_back, left.not_put_back)
        };
        let known = by(lines(Some(receipt(0)))).await;
        let in_part = by(lines(Some(receipt(1)))).await;
        let cut_short = Receipt {
            more_left_alone: 1,
            ..receipt(0)
        };
        let cut_short = by(lines(Some(cut_short))).await;
        let store_full = Receipt {
            not_tracked: NotTracked {
                more_paths: 1,
                ..receipt(0).not_tracked
            },
            ..receipt(0)
        };
        let store_full = by(lines(Some(store_full))).await;
        let refused = by(lines(None)).await;
        let no_call = by(Vec::new()).await;
        std::fs::remove_dir_all(&folder).unwrap();

        let named = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
        let restored: Vec<String> = named(&["restored"]);
        assert_eq!(
            known,
            (restored.clone(), named(&["alone", "ignored", "large"]))
        );
        let all = named(&["alone", "ignored", "large", "seen"]);
        assert_eq!(in_part, (restored, all));
        assert_eq!(cut_short, in_part);
        assert_eq!(store_full, in_part);
        let changed = ["alone", "ignored/a", "ignored/b", "restored", "seen"];
        assert_eq!(refused, (Vec::new(), named(&changed)));
        assert_eq!(no_call, (Vec::new(), Vec::new()));
    }
}
