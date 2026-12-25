//! Collects what the system tells of a workspace until somebody asks for it.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{fmt, fs};

use tokio::sync::watch;

use crate::workspace_path::WorkspacePath;
use crate::workspace_watch::{Changes, WatchFailure};

/// How many changes are kept until a reader asks for them. They take about 80 MB for each reader.
const MOST_CHANGES: usize = 1_000_000;

/// What was told and not asked for yet. The thread that hears the system writes it.
#[derive(Default)]
pub(super) struct Reports {
    told: Mutex<Told>,
    progress: watch::Sender<Progress>,
}

/// How far the watch is.
#[derive(Default)]
pub(super) struct Progress {
    /// Whether every folder is watched that can be.
    pub(super) is_watching: bool,
    /// The number of the last marker that the system told of.
    pub(super) last_marker: u64,
    /// Why the watch has ended.
    failure: Option<WatchFailure>,
}

#[derive(Default)]
struct Told {
    /// For whoever has no reader of their own.
    unread: Unread,
    /// For each [`WatchReader`], by its number.
    for_readers: HashMap<u64, Unread>,
    /// The number of the newest reader.
    last_reader: u64,
    not_watched: BTreeSet<WorkspacePath>,
    ran_out: bool,
}

/// What somebody has not asked for yet.
#[derive(Default)]
struct Unread {
    changed: BTreeSet<WorkspacePath>,
    permissions: BTreeSet<WorkspacePath>,
    lost_track: bool,
    /// Whether there were too many changes to name, so that no more are kept.
    is_full: bool,
}

impl Unread {
    fn changed(&mut self, path: WorkspacePath) {
        if self.is_full {
            return;
        }
        self.changed.insert(path);
        if self.changed.len() > MOST_CHANGES {
            self.changed.clear();
            self.is_full = true;
            self.lost_track = true;
        }
    }
}

impl From<Unread> for Changes {
    fn from(unread: Unread) -> Changes {
        Changes {
            changed: unread.changed.into_iter().collect(),
            permissions: unread.permissions.into_iter().collect(),
            lost_track: unread.lost_track,
        }
    }
}

/// Somebody who asks a [`WorkspaceWatch`](super::WorkspaceWatch) what changed and has a list of
/// their own there, so that what others were told does not matter. Dropping it ends the list.
pub struct WatchReader {
    number: u64,
    reports: Arc<Reports>,
}

impl fmt::Debug for WatchReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("WatchReader").field(&self.number).finish()
    }
}

impl WatchReader {
    /// One that is told of what `reports` hear from here on.
    pub(super) fn new(reports: &Arc<Reports>) -> WatchReader {
        let mut told = reports.told();
        told.last_reader += 1;
        let number = told.last_reader;
        told.for_readers.insert(number, Unread::default());
        WatchReader {
            number,
            reports: reports.clone(),
        }
    }

    /// What was told since the last call.
    pub(super) fn take(&self) -> Changes {
        let mut told = self.reports.told();
        let unread = told.for_readers.insert(self.number, Unread::default());
        drop(told);
        unread
            .expect("the list is there for as long as its reader")
            .into()
    }
}

impl Drop for WatchReader {
    fn drop(&mut self) {
        self.reports.told().for_readers.remove(&self.number);
    }
}

impl Reports {
    /// Something was made, changed or removed at `path`.
    pub(super) fn changed(&self, path: WorkspacePath) {
        let mut told = self.told();
        for unread in told.for_readers.values_mut() {
            unread.changed(path.clone());
        }
        told.unread.changed(path);
    }

    /// The permissions of the folder at `path` changed, and nothing else.
    pub(super) fn permissions(&self, path: WorkspacePath) {
        let mut told = self.told();
        for unread in told.for_readers.values_mut() {
            unread.permissions.insert(path.clone());
        }
        told.unread.permissions.insert(path);
    }

    /// The system dropped some of what it had to tell, so anything can have changed, and
    /// `watch_again` watches what is there now. What was dropped can be a marker that is waited for,
    /// so those in the folder `markers` count as told.
    pub(super) fn lost_track(&self, markers: &Path, watch_again: impl FnOnce()) {
        // One that is made from here on does not count. Whoever made it can have heard already that
        // track was lost, and would not be told of what changed since.
        let last_marker = newest_marker(markers);
        watch_again();
        let mut told = self.told();
        told.unread.lost_track = true;
        for unread in told.for_readers.values_mut() {
            unread.lost_track = true;
        }
        drop(told);
        self.markers_up_to(last_marker);
    }

    /// These are all the folders that cannot be watched now, some of them because the system
    /// `ran_out` of watches.
    pub(super) fn cannot_watch(&self, folders: BTreeSet<WorkspacePath>, ran_out: bool) {
        let mut told = self.told();
        told.not_watched = folders;
        told.ran_out = ran_out;
    }

    /// Every folder is watched that can be.
    pub(super) fn is_watching(&self) {
        self.progress
            .send_modify(|progress| progress.is_watching = true);
    }

    /// The system told of the marker with this name, and before it of every earlier change. Any
    /// other name in the folder for markers says nothing.
    pub(super) fn marker(&self, name: &OsStr) {
        if let Some(number) = number_of(name) {
            self.markers_up_to(number);
        }
    }

    /// The markers up to `number` count as told.
    fn markers_up_to(&self, number: u64) {
        self.progress
            .send_modify(|progress| progress.last_marker = progress.last_marker.max(number));
    }

    /// The watch has ended.
    pub(super) fn failed(&self, problem: String) {
        self.progress.send_modify(|progress| {
            progress
                .failure
                .get_or_insert(WatchFailure::Failed { problem });
        });
    }

    /// Waits until the watch is as far as `is_there` asks, or has ended.
    pub(super) async fn until(
        &self,
        is_there: impl Fn(&Progress) -> bool,
    ) -> Result<(), WatchFailure> {
        let mut progress = self.progress.subscribe();
        let there = progress.wait_for(|progress| progress.failure.is_some() || is_there(progress));
        let there = there.await.expect("the sender lives as long as this");
        there.failure.clone().map_or(Ok(()), Err)
    }

    /// What was told since the last call, whatever the readers have asked for.
    pub(super) fn take(&self) -> Changes {
        let unread = std::mem::take(&mut self.told().unread);
        unread.into()
    }

    pub(super) fn not_watched(&self) -> Vec<WorkspacePath> {
        self.told().not_watched.iter().cloned().collect()
    }

    pub(super) fn ran_out(&self) -> bool {
        self.told().ran_out
    }

    fn told(&self) -> MutexGuard<'_, Told> {
        // Each change of it is whole, also when the thread that made it ended badly later.
        self.told.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The number of the newest marker in the folder `markers`, or 0.
fn newest_marker(markers: &Path) -> u64 {
    // Without a list, whoever waits for a marker is told that nothing was reported.
    let there = fs::read_dir(markers).into_iter().flatten().flatten();
    let numbers = there.filter_map(|marker| number_of(&marker.file_name()));
    numbers.max().unwrap_or_default()
}

fn number_of(marker: &OsStr) -> Option<u64> {
    marker.to_str()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_many_changes_to_keep_are_told_as_lost_track() {
        let reports = Reports::default();
        let path = |number: usize| WorkspacePath::new(number.to_string()).unwrap();
        for number in 0..MOST_CHANGES {
            reports.changed(path(number));
        }
        assert_eq!(reports.told().unread.changed.len(), MOST_CHANGES);
        for number in 0..10 {
            reports.changed(path(MOST_CHANGES + number));
        }

        let expected = Changes {
            lost_track: true,
            ..Changes::default()
        };
        assert_eq!(reports.take(), expected);
        reports.changed(path(1));
        assert_eq!(reports.take().changed, [path(1)]);
    }

    #[test]
    fn a_reader_hears_that_track_was_lost_and_nothing_is_kept_for_one_that_is_gone() {
        let reports = Arc::new(Reports::default());
        let (reader, gone) = (WatchReader::new(&reports), WatchReader::new(&reports));
        drop(gone);
        reports.lost_track(Path::new("/nowhere"), || {});
        assert_eq!(reports.told().for_readers.len(), 1);
        assert!(reports.take().lost_track);
        assert!(reader.take().lost_track);
        assert!(!reader.take().lost_track);
    }

    #[test]
    fn a_marker_made_while_the_folders_are_watched_again_is_not_told_yet() {
        let markers = std::env::temp_dir();
        let markers = markers.join(format!("halter-markers-{}", std::process::id()));
        fs::create_dir(&markers).unwrap();
        for name in ["3", "12", "other"] {
            fs::write(markers.join(name), "").unwrap();
        }
        let reports = Reports::default();

        reports.lost_track(&markers, || fs::write(markers.join("13"), "").unwrap());

        fs::remove_dir_all(&markers).unwrap();
        assert_eq!(reports.progress.borrow().last_marker, 12);
        assert!(reports.take().lost_track);
    }
}
