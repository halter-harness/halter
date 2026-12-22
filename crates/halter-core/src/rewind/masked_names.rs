//! Hides granted credentials in the names that a rewind records and tells the model.

use crate::grant::Mask;
use crate::receipt::{LeftAloneReason, NotTracked, Receipt, RepositoryChange};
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
            | LeftAloneReason::OtherSession { .. }
            | LeftAloneReason::RefusedByBoundary
            | LeftAloneReason::ChangedDuringRewind => {}
        }
    }
    mask_not_tracked(&mut receipt.not_tracked, mask);
    mask_repository(receipt.repository.as_mut(), mask);
    receipt
}

/// The same for what a session changed.
pub(super) fn masked_changes(mut changed: ChangedBySession, mask: &Mask) -> ChangedBySession {
    for path in &mut changed.paths {
        if let Some(masked) = WorkspacePath::new(mask.whole(path.as_bytes())) {
            *path = masked;
        }
    }
    mask_not_tracked(&mut changed.not_tracked, mask);
    mask_repository(changed.repository.as_mut(), mask);
    changed
}

fn mask_not_tracked(not_tracked: &mut NotTracked, mask: &Mask) {
    let NotTracked {
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders,
        more_paths: _,
    } = not_tracked;
    for name in [
        ignored_folders,
        changed_large_files,
        unreadable_files,
        nested_repositories,
        outside_folders,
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
    use std::collections::BTreeMap;
    use std::ffi::OsString;

    use super::*;
    use crate::grant::Grants;
    use crate::receipt::{LeftAlonePath, RepositoryPlace, RestoreAction, RestoredPath};

    const TOKEN: &str = "made-up-token-0123456789";

    fn mask() -> Mask {
        let names = ["CI_TOKEN".to_owned()];
        let environment = vec![(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
        let grants = Grants::new(&names, environment, &BTreeMap::new(), &[], &[]);
        grants.expect("the credential can be granted").mask()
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
            more_paths: 1,
        };
        let repository = RepositoryChange {
            before: place(),
            now: place(),
            other_references_changed: true,
        };
        (not_tracked, repository)
    }

    fn receipt(name: &str) -> Receipt {
        let (not_tracked, repository) = not_covered(name);
        let left = |reason| LeftAlonePath {
            path: format!("left/{name}"),
            reason,
        };
        Receipt {
            restored: vec![RestoredPath {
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
            ..Receipt::default()
        }
    }

    #[test]
    fn a_credential_is_hidden_in_every_name_of_a_receipt() {
        let masked = masked_receipt(receipt(TOKEN), &mask());
        assert_eq!(masked, receipt("[CI_TOKEN]"));
    }

    #[test]
    fn a_credential_is_hidden_in_every_name_a_session_changed() {
        let changes = |name: &str| {
            let (not_tracked, repository) = not_covered(name);
            // The last byte makes the name no text.
            let path = [b"out/", name.as_bytes(), b"\xff"].concat();
            ChangedBySession {
                paths: vec![WorkspacePath::new(path).unwrap()],
                calls_without_checkpoint: 0,
                not_tracked,
                repository: Some(repository),
            }
        };
        assert_eq!(
            masked_changes(changes(TOKEN), &mask()),
            changes("[CI_TOKEN]")
        );
    }
}
