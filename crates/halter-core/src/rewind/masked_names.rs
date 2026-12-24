//! Hides granted credentials in the names that a rewind and the checkpoint store tell of.

use crate::checkpoint_store::store_summary::StoreSummary;
use crate::checkpoints::CheckpointFailure;
use crate::grant::Mask;
use crate::receipt::{FilesUntouched, LeftAloneReason, NotTracked, Receipt, RepositoryChange};
use crate::rewind_plan::ChangedBySession;
use crate::workspace_path::WorkspacePath;

/// The receipt with every credential that `mask` knows hidden in the names it holds. A command
/// can have made a file or a branch of that name.
pub(crate) fn masked_receipt(mut receipt: Receipt, mask: &Mask) -> Receipt {
    for path in &mut receipt.restored {
        path.path = mask.text(&path.path);
    }
    for left in &mut receipt.left_alone {
        left.path = mask.text(&left.path);
        match &mut left.reason {
            LeftAloneReason::Blocked { by } => *by = mask.text(by),
            LeftAloneReason::WriteFailed { problem } => *problem = mask.text(problem),
            LeftAloneReason::ChangedOutsideHalter
            | LeftAloneReason::CoverageChanged
            | LeftAloneReason::CutOff
            | LeftAloneReason::ChangedBesideJobs { .. }
            | LeftAloneReason::OtherSession { .. }
            | LeftAloneReason::RefusedByBoundary
            | LeftAloneReason::ChangedDuringRewind => {}
        }
    }
    mask_not_tracked(&mut receipt.not_tracked, mask);
    mask_repository(receipt.repository.as_mut(), mask);
    receipt.files_untouched = receipt.files_untouched.map(|why| masked_reason(why, mask));
    receipt.files_unfinished = receipt.files_unfinished.map(|why| masked_reason(why, mask));
    receipt
}

/// The same for why no file was touched. What git says can name a file.
pub(super) fn masked_reason(reason: FilesUntouched, mask: &Mask) -> FilesUntouched {
    match reason {
        FilesUntouched::CheckpointsOff | FilesUntouched::SnapshotGone => reason,
        FilesUntouched::RecordsUnread { problem } => FilesUntouched::RecordsUnread {
            problem: mask.text(&problem),
        },
        FilesUntouched::SnapshotFailed { failure } => FilesUntouched::SnapshotFailed {
            failure: masked_failure(failure, mask),
        },
        FilesUntouched::StoreFailed { failure } => FilesUntouched::StoreFailed {
            failure: masked_failure(failure, mask),
        },
    }
}

/// The same for why a snapshot failed.
pub(crate) fn masked_failure(failure: CheckpointFailure, mask: &Mask) -> CheckpointFailure {
    match failure {
        CheckpointFailure::GitFailed { problem } => CheckpointFailure::GitFailed {
            problem: mask.text(&problem),
        },
        CheckpointFailure::DiskFull
        | CheckpointFailure::LowDisk { .. }
        | CheckpointFailure::LockBusy
        | CheckpointFailure::TimedOut
        | CheckpointFailure::Stopped
        | CheckpointFailure::OverLimit { .. } => failure,
    }
}

/// The same for what a session changed.
pub(super) fn masked_changes(mut changed: ChangedBySession, mask: &Mask) -> ChangedBySession {
    for path in changed.paths.iter_mut().chain(&mut changed.beside_jobs) {
        mask_path(path, mask);
    }
    mask_not_tracked(&mut changed.not_tracked, mask);
    mask_repository(changed.repository.as_mut(), mask);
    changed
}

/// The same for what the checkpoint store does not cover.
pub(crate) fn masked_summary(mut store: StoreSummary, mask: &Mask) -> StoreSummary {
    for left in &mut store.left_out {
        mask_path(&mut left.path, mask);
    }
    store
}

fn mask_path(path: &mut WorkspacePath, mask: &Mask) {
    if let Some(masked) = WorkspacePath::new(mask.whole(path.as_bytes())) {
        *path = masked;
    }
}

fn mask_not_tracked(not_tracked: &mut NotTracked, mask: &Mask) {
    let NotTracked {
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders,
        not_known,
        more_paths: _,
    } = not_tracked;
    for name in [
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders,
        not_known,
    ]
    .into_iter()
    .flatten()
    {
        *name = mask.text(name);
    }
}

fn mask_repository(repository: Option<&mut RepositoryChange>, mask: &Mask) {
    if let Some(repository) = repository {
        for place in [&mut repository.before, &mut repository.now] {
            for name in [&mut place.branch, &mut place.commit].into_iter().flatten() {
                *name = mask.text(name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason};
    use crate::grant::mask_for;
    use crate::receipt::{LeftAlonePath, RepositoryPlace, RestoreAction, RestoredPath};

    const TOKEN: &str = "made-up-token-0123456789";

    fn mask() -> Mask {
        let names = ["CI_TOKEN".to_owned()];
        mask_for(&names, &[("CI_TOKEN".into(), TOKEN.into())])
    }

    /// A list of one name for each of its kinds, and both places of a repository.
    fn not_covered(name: &str) -> (NotTracked, RepositoryChange) {
        let names = || vec![format!("{name}/x")];
        let place = || RepositoryPlace {
            branch: Some(name.to_owned()),
            commit: Some(name.to_owned()),
        };
        let not_tracked = NotTracked {
            ignored_folders: names(),
            changed_large_files: names(),
            unreadable_files: names(),
            nested_repositories: names(),
            outside_folders: names(),
            not_known: names(),
            more_paths: 1,
        };
        let repository = RepositoryChange {
            before: place(),
            now: place(),
            other_references_changed: true,
        };
        (not_tracked, repository)
    }

    fn git_failed(name: &str) -> CheckpointFailure {
        CheckpointFailure::GitFailed {
            problem: format!("git cannot forget {name}"),
        }
    }

    fn receipt(name: &str) -> Receipt {
        let (not_tracked, repository) = not_covered(name);
        let left = |reason| LeftAlonePath {
            path: format!("left/{name}"),
            reason,
        };
        Receipt {
            restored: vec![RestoredPath {
                beside_jobs: Vec::new(),
                path: format!("back/{name}.txt"),
                action: RestoreAction::Removed,
            }],
            left_alone: vec![
                left(LeftAloneReason::CutOff),
                left(LeftAloneReason::Blocked {
                    by: name.to_owned(),
                }),
                left(LeftAloneReason::WriteFailed {
                    problem: format!("{name}: no space"),
                }),
            ],
            not_tracked,
            repository: Some(repository),
            files_untouched: Some(FilesUntouched::SnapshotFailed {
                failure: git_failed(name),
            }),
            files_unfinished: Some(FilesUntouched::StoreFailed {
                failure: git_failed(name),
            }),
            ..Receipt::default()
        }
    }

    #[test]
    fn a_credential_is_hidden_in_every_name_of_a_receipt() {
        let masked = masked_receipt(receipt(TOKEN), &mask());
        assert_eq!(masked, receipt("[CI_TOKEN]"));
    }

    #[test]
    fn a_credential_is_hidden_in_what_the_store_does_not_cover() {
        let store = |name: &str| StoreSummary {
            files: 2,
            left_out: vec![LeftOut {
                path: WorkspacePath::new(format!("{name}/big.bin").into_bytes()).unwrap(),
                reason: LeftOutReason::IgnoredFolder,
            }],
            unnamed: 1,
            not_watched: 0,
            bytes: 5,
            oldest_second: None,
        };
        assert_eq!(masked_summary(store(TOKEN), &mask()), store("[CI_TOKEN]"));
    }

    #[test]
    fn a_credential_is_hidden_in_why_the_records_could_not_be_read() {
        let unread = |name: &str| FilesUntouched::RecordsUnread {
            problem: format!("{name}: no such folder"),
        };
        assert_eq!(masked_reason(unread(TOKEN), &mask()), unread("[CI_TOKEN]"));
    }

    #[test]
    fn a_credential_is_hidden_in_every_name_a_session_changed() {
        let changes = |name: &str| {
            let (not_tracked, repository) = not_covered(name);
            // The last byte makes the name no text.
            let path = |folder: &[u8]| {
                WorkspacePath::new([folder, name.as_bytes(), b"\xff"].concat()).unwrap()
            };
            ChangedBySession {
                paths: vec![path(b"out/")],
                beside_jobs: vec![path(b"log/")],
                calls_without_checkpoint: 0,
                not_tracked,
                repository: Some(repository),
                not_covered_unread: true,
            }
        };
        assert_eq!(
            masked_changes(changes(TOKEN), &mask()),
            changes("[CI_TOKEN]")
        );
    }
}
