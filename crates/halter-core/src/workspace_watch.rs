//! Watches a workspace for changes, so that nobody has to look at all of it to find them.

#[cfg(target_os = "linux")]
mod disks;
#[cfg(target_os = "macos")]
mod fs_events;
#[cfg(target_os = "linux")]
mod inotify;
#[cfg(target_os = "macos")]
mod mounted_inside;
#[cfg(target_os = "macos")]
mod open_files;
mod reports;

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use nix::unistd::{AccessFlags, access};

use crate::clock::Clock;
use crate::workspace_path::WorkspacePath;
#[cfg(target_os = "linux")]
use crate::workspace_watch::disks::{Mounted, mounted_inside};
#[cfg(target_os = "macos")]
use crate::workspace_watch::fs_events::{Watcher, lies_deep_in_git};
#[cfg(target_os = "linux")]
use crate::workspace_watch::inotify::Watcher;
#[cfg(target_os = "macos")]
use crate::workspace_watch::mounted_inside::{Mounted, mounted_inside};
#[cfg(target_os = "macos")]
use crate::workspace_watch::open_files::OpenFiles;
pub use crate::workspace_watch::reports::WatchReader;
use crate::workspace_watch::reports::{Progress, Reports};

/// How long the system may take to tell of a change that was just made.
pub const REPORT_LIMIT: Duration = Duration::from_secs(10);

/// What happened in a workspace since somebody last asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// Where something was made, changed or removed, sorted. Of a folder in it, everything below
    /// can have changed too, and need not be named.
    ///
    /// On macOS, a file that a program of this user has open for writing is here each time, whether
    /// it changed or not.
    pub changed: Vec<WorkspacePath>,
    /// Folders whose own permissions changed, sorted. What is in them did not change by it, but it
    /// may have become readable or stopped being so. On macOS, one that was made a moment before can
    /// be among `changed` as well.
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
    /// The system did not tell in time what changed until now.
    #[error(
        "the system did not say within {} seconds what changed",
        REPORT_LIMIT.as_secs()
    )]
    NothingReported,
    /// The workspace cannot be watched, not any more or not at this moment.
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
/// or when a folder that is mounted from elsewhere on this machine is unmounted. Some of that is
/// told of on macOS, but not what a program writes there before it closes the file when it is another
/// user's program or the file has a second name outside the workspace.
///
/// Dropping it ends the watch and waits for its threads, which takes a moment.
pub struct WorkspaceWatch {
    reports: Arc<Reports>,
    workspace: PathBuf,
    folder: FolderId,
    markers: PathBuf,
    next_marker: AtomicU64,
    watcher: Watcher,
    /// What was mounted in the workspace when the watch started.
    mounted: Vec<Mounted>,
    #[cfg(target_os = "macos")]
    open_files: OpenFiles,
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
        let mounted = mounted_inside(workspace).map_err(|error| cannot_watch(&error))?;
        let watcher = Watcher::start(workspace, markers, &reports);
        let watcher = watcher.map_err(|error| cannot_watch(&error))?;
        Ok(WorkspaceWatch {
            reports,
            workspace: workspace.to_owned(),
            folder,
            markers: markers.to_owned(),
            next_marker: AtomicU64::new(1),
            watcher,
            mounted,
            #[cfg(target_os = "macos")]
            open_files: OpenFiles::new(workspace),
        })
    }

    /// Returns once every folder is watched. In a workspace with tens of thousands of folders that
    /// takes seconds. A folder that was looked at after this and does not turn up in the
    /// [`Changes`] is as it was.
    pub async fn is_watching(&self) -> Result<(), WatchFailure> {
        self.reports.until(|progress| progress.is_watching).await
    }

    /// Returns once the watch has ended, after which every call fails. A failure that can pass, such
    /// as [`WatchFailure::NothingReported`], does not end it.
    pub(crate) async fn has_ended(&self) {
        let ended = self.reports.until(|_| false).await;
        ended.expect_err("only the end of the watch ends the wait");
    }

    /// What changed since the last call, or since the start. Every change that was finished before
    /// this call is among it.
    ///
    /// It makes a file in the folder for markers and waits until the system tells of it, since the
    /// system tells of changes in the order in which they were made. That takes milliseconds, and
    /// at most [`REPORT_LIMIT`]. Before every folder is watched, it waits for that too.
    ///
    /// On macOS it also lists the running programs and looks at the files that they have open, and
    /// it fails when it can't.
    ///
    /// There, a change on another disk than the one with the markers has no such order. This waits
    /// a tenth of a second more for those, and the next call tells of one that takes longer.
    ///
    /// When it fails or is dropped, the next call tells of the same changes. Once the workspace was
    /// moved, removed or replaced, or a folder above it was, every call fails.
    pub async fn changes(&self, clock: &impl Clock) -> Result<Changes, WatchFailure> {
        self.all_is_told(clock).await?;
        Ok(self.reports.take())
    }

    /// Somebody else who can ask what changes from here on. It can be told of a change that was
    /// made just before, too.
    pub fn reader(&self) -> WatchReader {
        WatchReader::new(&self.reports)
    }

    /// What changed since the last call for `reader`, which is one of this watch, or since there is
    /// that reader. Everything else is as with [`WorkspaceWatch::changes`], and neither call
    /// takes anything from the other.
    pub async fn changes_for(
        &self,
        reader: &WatchReader,
        clock: &impl Clock,
    ) -> Result<Changes, WatchFailure> {
        self.all_is_told(clock).await?;
        Ok(reader.take())
    }

    /// Returns once every change that was finished before this call is among the reports.
    async fn all_is_told(&self, clock: &impl Clock) -> Result<(), WatchFailure> {
        self.is_watching().await?;
        tokio::select! {
            biased;
            told = self.marker_is_told() => told?,
            () = clock.sleep(REPORT_LIMIT) => return Err(WatchFailure::NothingReported),
        }
        if !self.watcher.lag.is_zero() {
            clock.sleep(self.watcher.lag).await;
        }
        if FolderId::of(&self.workspace).ok() != Some(self.folder) {
            self.reports.failed(WORKSPACE_GONE.to_owned());
            self.is_watching().await?;
        }
        Ok(())
    }

    /// Returns once the system told of a marker that is made now.
    async fn marker_is_told(&self) -> Result<(), WatchFailure> {
        // Before the marker, since the system tells of a file that is closed after this look.
        #[cfg(target_os = "macos")]
        self.tell_of_open_files().await?;
        let number = self.next_marker.fetch_add(1, Ordering::Relaxed);
        let marker = Marker::make(self.markers.join(number.to_string()));
        let _marker = marker.map_err(|error| WatchFailure::Failed {
            problem: format!("a file to test the watch with could not be made: {error}"),
        })?;
        let is_told = |progress: &Progress| progress.last_marker >= number;
        self.reports.until(is_told).await
    }

    /// Counts each file that can be written to right now as changed.
    #[cfg(target_os = "macos")]
    async fn tell_of_open_files(&self) -> Result<(), WatchFailure> {
        let open = self.open_files.for_writing().await;
        let open = open.map_err(|error| WatchFailure::Failed {
            problem: format!("the files that programs have open could not be listed: {error}"),
        })?;
        for file in open.into_iter().filter(|file| !lies_deep_in_git(file)) {
            self.reports.changed(file);
        }
        Ok(())
    }

    /// The folders that could not be watched, sorted: the system watches no more, they are on another
    /// machine's disk, or the same folder is in the workspace at a second place. A single file that
    /// is mounted into the workspace is among them too. A change in one of them, or below it, is not told of. A folder that
    /// this user cannot read is not among them, and [`Changes`] tells when that changes.
    pub fn not_watched(&self) -> Vec<WorkspacePath> {
        self.reports.not_watched()
    }

    /// Whether an answer tells of every change that there is an event for. That is so when each folder
    /// is watched, nothing in the workspace was mounted or unmounted since the start, and no change
    /// can be told of late, as one on another disk than the markers can on macOS.
    pub(crate) async fn tells_of_all(&self) -> bool {
        let workspace = self.workspace.clone();
        let mounted = tokio::task::spawn_blocking(move || mounted_inside(&workspace));
        self.watches_all() && matches!(mounted.await, Ok(Ok(mounted)) if mounted == self.mounted)
    }

    /// Whether [`WorkspaceWatch::tells_of_all`] holds but for what was mounted or unmounted since the
    /// start, which takes longer to find out.
    pub(crate) fn watches_all(&self) -> bool {
        self.watcher.lag.is_zero() && self.not_watched().is_empty()
    }

    /// How many folders the system should let each user watch, when some folder is not watched
    /// because it lets this one watch no more. It is meant for the setting
    /// `fs.inotify.max_user_watches`, since only Linux has such a limit.
    pub fn watches_to_allow(&self) -> Option<u64> {
        self.reports
            .ran_out()
            .then(|| twice_the_limit(fs::read_to_string(WATCH_LIMIT).ok().as_deref()))
    }
}

#[cfg(all(test, target_os = "linux"))]
impl WorkspaceWatch {
    /// Has the watch go by it that something was unmounted since the start.
    pub(crate) fn miss_a_mounted_disk(&mut self) {
        // The root has something mounted in it on every Linux.
        self.mounted = mounted_inside(Path::new("/")).expect("the disks can be read");
    }

    /// Has the watch go by it that what is mounted now was so at the start.
    pub(crate) fn miss_no_disk(&mut self) {
        self.mounted = mounted_inside(&self.workspace).expect("the disks can be read");
    }

    /// Has the watch go by it that a folder is not watched.
    pub(crate) fn miss_a_folder(&self) {
        let folder = WorkspacePath::new("a").expect("the path is plain");
        self.reports.cannot_watch([folder].into(), false);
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
        if !about.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(FolderId {
            disk: about.dev(),
            number: about.ino(),
        })
    }
}

/// Whether this user may list `folder` and use what is in it.
fn can_look_into(folder: &Path) -> bool {
    access(folder, AccessFlags::R_OK | AccessFlags::X_OK).is_ok()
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

/// The file in which Linux tells how many folders each user can watch.
const WATCH_LIMIT: &str = "/proc/sys/fs/inotify/max_user_watches";

/// The most that Linux allows by itself, on a computer with much memory.
const HIGHEST_DEFAULT: u64 = 1_048_576;

/// Twice the `limit` that the system has, but not less than the highest one that Linux picks.
fn twice_the_limit(limit: Option<&str>) -> u64 {
    let limit = limit.and_then(|limit| limit.trim().parse::<u64>().ok());
    limit.map_or(HIGHEST_DEFAULT, |limit| {
        limit.saturating_mul(2).max(HIGHEST_DEFAULT)
    })
}

fn cannot_watch(error: &io::Error) -> WatchFailure {
    WatchFailure::Failed {
        problem: format!("the workspace cannot be watched: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_limit_to_ask_for_is_higher_than_the_one_there_is() {
        assert_eq!(twice_the_limit(Some("8192\n")), 1_048_576);
        assert_eq!(twice_the_limit(Some("1048576\n")), 2_097_152);
        assert_eq!(twice_the_limit(None), 1_048_576);
    }

    #[tokio::test]
    async fn more_watches_are_asked_for_only_once_the_system_let_no_more_through() {
        let (watch, scratch) = watch_over("watches-to-allow");
        watch.is_watching().await.unwrap();
        assert_eq!(watch.watches_to_allow(), None);
        let folders = BTreeSet::from([WorkspacePath::new("a").unwrap()]);
        watch.reports.cannot_watch(folders.clone(), false);
        assert_eq!(watch.watches_to_allow(), None);
        watch.reports.cannot_watch(folders, true);
        assert!(watch.watches_to_allow() >= Some(1_048_576));
        fs::remove_dir_all(&scratch).unwrap();
    }

    /// A watch over a new folder in the build's own one, and that folder.
    fn watch_over(name: &str) -> (WorkspaceWatch, PathBuf) {
        let scratch = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("{name}-{}", std::process::id()));
        for folder in ["work", "markers"] {
            fs::create_dir_all(scratch.join(folder)).expect("the build's folder is writable");
        }
        let scratch = scratch.canonicalize().expect("it was just made");
        let watch = WorkspaceWatch::start(&scratch.join("work"), &scratch.join("markers"));
        (watch.expect("the system watches the folder"), scratch)
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_watch_tells_of_all_until_something_is_mounted_or_not_watched() {
        let (mut watch, scratch) = watch_over("tells-of-all");
        watch.is_watching().await.unwrap();
        assert!(watch.tells_of_all().await);
        assert_eq!(watch.mounted, []);
        watch.miss_a_mounted_disk();
        assert!(!watch.tells_of_all().await);
        watch.miss_no_disk();
        watch.watcher.lag = Duration::from_millis(1);
        assert!(!watch.tells_of_all().await);
        watch.watcher.lag = Duration::ZERO;
        assert!(watch.tells_of_all().await);
        watch.miss_a_folder();
        assert!(!watch.tells_of_all().await);
        fs::remove_dir_all(&scratch).unwrap();
    }
}
