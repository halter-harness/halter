//! Watches a workspace for changes, so that nobody has to look at all of it to find them.

mod disks;
mod inotify;
mod reports;

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::clock::Clock;
use crate::workspace_path::WorkspacePath;
use crate::workspace_watch::inotify::Watcher;
use crate::workspace_watch::reports::Reports;

/// How long the system may take to tell of a change that was just made.
pub const REPORT_LIMIT: Duration = Duration::from_secs(10);

/// What happened in a workspace since somebody last asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// Where something was made, changed or removed, sorted. Of a folder in it, everything below
    /// can have changed too, and need not be named.
    pub changed: Vec<WorkspacePath>,
    /// Folders whose own permissions changed, sorted. What is in them did not change by it, but it
    /// may have become readable or stopped being so.
    pub permissions: Vec<WorkspacePath>,
    /// Whether track was lost, so that anything else can have changed too. The system drops some of
    /// what it has to tell when there is too much, and past a million changes so does this.
    pub lost_track: bool,
}

/// What ends the watch when the folder it watches is not the workspace any more.
const WORKSPACE_GONE: &str = "the workspace was moved, removed or unmounted";

/// Why nobody can tell what changed in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WatchFailure {
    /// The system did not tell of a file that was just made.
    #[error(
        "the system did not report a new file within {} seconds",
        REPORT_LIMIT.as_secs()
    )]
    NothingReported,
    /// The workspace cannot be watched, or not any more.
    #[error("{problem}")]
    Failed {
        /// What went wrong, for a person.
        problem: String,
    },
}

/// A watch over all the folders of a workspace.
///
/// It tells of a change whoever made it, and knows nothing of ignore rules or hidden paths. It does
/// not tell of a change in a folder of a `.git` or in one that this user may enter but not list, of
/// a change to a file through another name it has (a hard link), or of one through memory before
/// the program closes the file. Nor does it tell when something is mounted in the workspace later,
/// or when a folder that is mounted from elsewhere on this machine is unmounted.
///
/// Dropping it ends the watch and waits for its threads, which takes a moment.
pub struct WorkspaceWatch {
    reports: Arc<Reports>,
    workspace: PathBuf,
    folder: FolderId,
    markers: PathBuf,
    next_marker: AtomicU64,
    _watcher: Watcher,
}

impl WorkspaceWatch {
    /// Starts to watch `workspace`, which is an absolute path with no link in it. `markers` is an
    /// empty folder outside it that nothing else uses, and it has no link in its path either.
    ///
    /// It returns at once, and fails for a workspace on another machine's disk. Changes are told of
    /// from when [`WorkspaceWatch::is_watching`] returns.
    pub fn start(workspace: &Path, markers: &Path) -> Result<WorkspaceWatch, WatchFailure> {
        let reports = Arc::new(Reports::default());
        // One that is put in its place from here on is noticed as another.
        let folder = FolderId::of(workspace).map_err(|error| cannot_watch(&error))?;
        let watcher = Watcher::start(workspace, markers, &reports);
        let watcher = watcher.map_err(|error| cannot_watch(&error))?;
        Ok(WorkspaceWatch {
            reports,
            workspace: workspace.to_owned(),
            folder,
            markers: markers.to_owned(),
            next_marker: AtomicU64::new(1),
            _watcher: watcher,
        })
    }

    /// Returns once every folder is watched. In a workspace with tens of thousands of folders that
    /// takes seconds. A folder that was looked at after this and does not turn up in the
    /// [`Changes`] is as it was.
    pub async fn is_watching(&self) -> Result<(), WatchFailure> {
        self.reports.until(|progress| progress.is_watching).await
    }

    /// What changed since the last call, or since the start. Every change that was finished before
    /// this call is among it.
    ///
    /// It makes a file in the folder for markers and waits until the system tells of it, since the
    /// system tells of changes in the order in which they were made. That takes milliseconds, and
    /// at most [`REPORT_LIMIT`]. Before every folder is watched, it waits for that too.
    ///
    /// When it fails or is dropped, the next call tells of the same changes. Once the workspace was
    /// moved, removed or replaced, or a folder above it was, every call fails.
    pub async fn changes(&self, clock: &impl Clock) -> Result<Changes, WatchFailure> {
        self.is_watching().await?;
        let number = self.next_marker.fetch_add(1, Ordering::Relaxed);
        let marker = Marker::make(self.markers.join(number.to_string()));
        let marker = marker.map_err(|error| WatchFailure::Failed {
            problem: format!("a file to test the watch with could not be made: {error}"),
        })?;
        tokio::select! {
            biased;
            seen = self.reports.until(|progress| progress.last_marker >= number) => seen?,
            () = clock.sleep(REPORT_LIMIT) => return Err(WatchFailure::NothingReported),
        }
        drop(marker);
        if FolderId::of(&self.workspace).ok() != Some(self.folder) {
            self.reports.failed(WORKSPACE_GONE.to_owned());
            self.is_watching().await?;
        }
        Ok(self.reports.take())
    }

    /// The folders that could not be watched, sorted: the system watches no more, they are on another
    /// machine's disk, or the same folder is in the workspace at a second place. A single file that
    /// is mounted into the workspace is among them too. A change in one of them, or below it, is not told of. A folder that
    /// this user cannot read is not among them, and [`Changes`] tells when that changes.
    pub fn not_watched(&self) -> Vec<WorkspacePath> {
        self.reports.not_watched()
    }
}

/// What tells one folder from every other that is there at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FolderId {
    disk: u64,
    number: u64,
}

impl FolderId {
    fn of(folder: &Path) -> io::Result<FolderId> {
        let about = fs::symlink_metadata(folder)?;
        Ok(FolderId {
            disk: about.dev(),
            number: about.ino(),
        })
    }
}

/// A file that is made to see it reported, and removed when this is dropped.
struct Marker(PathBuf);

impl Marker {
    fn make(place: PathBuf) -> io::Result<Marker> {
        fs::File::create_new(&place)?;
        Ok(Marker(place))
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        // One that stays costs a name in a folder that goes with the program.
        let _ = fs::remove_file(&self.0);
    }
}

fn cannot_watch(error: &io::Error) -> WatchFailure {
    WatchFailure::Failed {
        problem: format!("the workspace cannot be watched: {error}"),
    }
}
