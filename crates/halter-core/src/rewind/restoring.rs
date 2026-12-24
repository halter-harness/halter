//! Puts the paths of a rewind's plan back, with their contents from the store.

use crate::checkpoint_store::stored_contents::StoredContents;
use crate::clock::Clock;
use crate::receipt::{LeftAlonePath, LeftAloneReason, RestoredPath};
use crate::restore_files::{Expected, LeftAlone, RestoreStep, StepOutcome};
use crate::rewind::{PlannedFiles, Restored, left_alone};
use crate::rewind_plan::{PathToRestore, Stored};
use crate::sha256::sha256_hex;
use crate::tool::shell::restoration::Restoration;

/// Puts back each path of the plan, and says what became of it. `start` starts the restore that
/// takes the steps, and is called only when there is something to put back.
///
/// A path whose contents can't be read, and every path once the restore has failed, is left
/// alone with the reason. Doing the same plan again puts back only what is not in place yet.
pub(crate) async fn restore(
    PlannedFiles { plan, jobs }: &PlannedFiles,
    start: impl FnOnce() -> Result<Restoration, String>,
    clock: &impl Clock,
) -> Restored {
    // A file can only be written where nothing that goes away stands in its place any more.
    let (removals, writes): (Vec<_>, Vec<_>) =
        plan.restore.iter().partition(|path| path.then.is_none());
    let paths: Vec<&PathToRestore> = removals.into_iter().chain(writes).collect();
    if paths.is_empty() {
        return Restored::new();
    }
    let contents = paths
        .iter()
        .flat_map(|path| [&path.now, &path.then])
        .filter_map(|stored| stored.as_ref().map(contents_id))
        .collect();
    let mut contents = match jobs.read(contents, clock).await {
        Ok(contents) => contents,
        Err(failure) => return failed(&paths, &failure.to_string()),
    };
    let mut restoration = match start() {
        Ok(restoration) => restoration,
        Err(problem) => return failed(&paths, &problem),
    };

    let mut restored = Restored::new();
    for (at, path) in paths.iter().enumerate() {
        match put_back(path, &mut restoration, &mut contents, clock).await {
            Ok(done) => restored.push(done),
            Err(problem) => {
                restored.extend(failed(&paths[at..], &problem));
                // The receipt names why the restore stopped. It still has to end, or the files
                // the sandbox made in the workspace would stay.
                let _ = restoration.finish().await;
                return restored;
            }
        }
        #[cfg(feature = "crash-points")]
        crate::crash_point::after_restored_path(at + 1);
    }
    for folder in &plan.emptied_folders {
        let step = RestoreStep::RemoveEmptyFolder {
            path: folder.clone(),
        };
        // A folder that stays, since something is in it, is no path the receipt names. When
        // the restore has failed, `finish` says so.
        let _ = restoration.take(&step, &[]).await;
    }
    match restoration.finish().await {
        Ok(()) => restored,
        Err(problem) => restored
            .into_iter()
            .map(|path| path.and_then(|done| Err(not_written(done.path, &problem))))
            .collect(),
    }
}

/// Puts one path back. Fails when neither this path nor any later one can be.
async fn put_back(
    path: &PathToRestore,
    restoration: &mut Restoration,
    contents: &mut StoredContents,
    clock: &impl Clock,
) -> Result<Result<RestoredPath, LeftAlonePath>, String> {
    let mut held = Vec::new();
    for stored in [&path.now, &path.then] {
        let bytes = match stored {
            Some(_) => contents
                .next(clock)
                .await
                .map_err(|error| error.to_string())?,
            None => Some(Vec::new()),
        };
        held.push(bytes);
    }
    let (Some(then), Some(now)) = (held.pop().flatten(), held.pop().flatten()) else {
        let problem = "the checkpoint store no longer has its contents";
        return Ok(Err(not_written(path.path.to_string(), problem)));
    };
    let expected = match &path.now {
        None => Expected::Nothing,
        Some(Stored::File { .. }) => Expected::File {
            sha256: sha256_hex(&now),
        },
        Some(Stored::Link { .. }) => Expected::Link { target: now },
    };
    let to = path.path.clone();
    let (step, contents) = match &path.then {
        None => {
            let stays = path.stays.clone();
            let step = RestoreStep::Remove {
                path: to,
                expected,
                stays,
            };
            (step, Vec::new())
        }
        Some(Stored::File { mode, .. }) => {
            let mode = *mode;
            let step = RestoreStep::WriteFile {
                path: to,
                expected,
                mode,
            };
            (step, then)
        }
        Some(Stored::Link { .. }) => {
            let step = RestoreStep::WriteLink {
                path: to,
                expected,
                target: then,
            };
            (step, Vec::new())
        }
    };
    let reason = match restoration.take(&step, &contents).await? {
        // A restore that was cut off had put it in place already.
        StepOutcome::Done | StepOutcome::AlreadyInPlace => {
            return Ok(Ok(path.put_back()));
        }
        StepOutcome::LeftAlone(why) => match why {
            LeftAlone::Changed => LeftAloneReason::ChangedDuringRewind,
            LeftAlone::SameFile { stays: by } | LeftAlone::InTheWay { path: by } => {
                LeftAloneReason::Blocked { by: by.to_string() }
            }
            LeftAlone::Refused { reason: _ } => LeftAloneReason::RefusedByBoundary,
            LeftAlone::Failed { reason: problem } => LeftAloneReason::WriteFailed { problem },
        },
    };
    Ok(Err(left_alone(&path.path, reason)))
}

/// The id under which the store holds a file's contents or a link's target.
pub(super) fn contents_id(stored: &Stored) -> String {
    match stored {
        Stored::File { contents: id, .. } | Stored::Link { target: id } => id.clone(),
    }
}

/// Every one of `paths` left alone, for the same `problem`.
fn failed(paths: &[&PathToRestore], problem: &str) -> Restored {
    let paths = paths.iter();
    paths
        .map(|path| Err(not_written(path.path.to_string(), problem)))
        .collect()
}

fn not_written(path: String, problem: &str) -> LeftAlonePath {
    LeftAlonePath {
        path,
        reason: LeftAloneReason::WriteFailed {
            problem: problem.to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkpoint_store::serve_job::StorePaths;
    use crate::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
    use crate::clock::ManualClock;
    use crate::rewind_plan::RewindPlan;
    use crate::workspace_path::WorkspacePath;

    fn planned(restore: Vec<PathToRestore>) -> PlannedFiles {
        let nowhere = StorePaths {
            git: "/nowhere/git".into(),
            store: "/nowhere/store".into(),
            workspace: "/nowhere/workspace".into(),
        };
        PlannedFiles {
            plan: RewindPlan {
                restore,
                ..RewindPlan::default()
            },
            jobs: StoreJobs::new(StorePlace::Outside("/nowhere/halter".into()), nowhere),
        }
    }

    #[tokio::test]
    async fn no_restore_is_started_for_a_plan_with_nothing_to_put_back() {
        let start = || panic!("a restore was started");
        let clock = ManualClock::new(jiff::Timestamp::UNIX_EPOCH);

        assert_eq!(restore(&planned(Vec::new()), start, &clock).await, []);
    }

    #[tokio::test]
    async fn every_path_is_told_as_not_written_when_the_store_cannot_be_read() {
        let path = |name: &str| PathToRestore {
            beside_jobs: Vec::new(),
            path: WorkspacePath::new(name).unwrap(),
            now: None,
            then: None,
            stays: Vec::new(),
        };
        let start = || panic!("a restore was started");
        let clock = ManualClock::new(jiff::Timestamp::UNIX_EPOCH);

        let restored = restore(&planned(vec![path("a"), path("b")]), start, &clock).await;

        let not_written: Vec<_> = restored
            .iter()
            .map(|path| match path {
                Err(LeftAlonePath {
                    path,
                    reason: LeftAloneReason::WriteFailed { .. },
                }) => path.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(not_written, ["a", "b"]);
    }
}
