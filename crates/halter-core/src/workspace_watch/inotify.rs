//! Hears from Linux what changes in each folder of a workspace.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::iter;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

use crate::workspace_path::WorkspacePath;
use crate::workspace_watch::disks::Disks;
use crate::workspace_watch::reports::Reports;
use crate::workspace_watch::{FolderId, WORKSPACE_GONE, can_look_into};

/// How many bytes of events are read at once. One takes up to 272.
const READ_AT_ONCE: usize = 64 * 1024;

/// How many events may wait to be worked out. More are dropped, as Linux does when its own queue is
/// full, so that a program that never stops cannot fill the memory.
const MOST_WAITING: usize = 1_000_000;

/// The two threads that listen. Dropping it stops them and waits for them.
///
/// One only empties the queue in which Linux keeps the events, which holds few. The other works
/// out what they mean, which can take longer than the queue lasts.
pub(super) struct Watcher {
    /// Closing it ends the thread that reads.
    stop_reading: Option<io::PipeWriter>,
    is_stopped: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    /// How long after a marker an earlier change can still be told of. The queue holds the events
    /// of all disks in their order.
    pub(super) lag: Duration,
}

impl Watcher {
    pub(super) fn start(
        workspace: &Path,
        markers: &Path,
        reports: &Arc<Reports>,
    ) -> io::Result<Watcher> {
        let disks = Disks::of(workspace)?;
        if disks.is_remote(workspace) {
            return Err(io::Error::other(
                "it is on another machine's disk, which can change without this machine knowing",
            ));
        }
        let queue = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        let is_stopped = Arc::new(AtomicBool::new(false));
        let (sender, told) = mpsc::channel();
        let waiting = Arc::new(Waiting::default());
        let events = Events {
            sender,
            waiting: Arc::clone(&waiting),
        };
        let folders = Folders {
            queue: queue.try_clone()?,
            disks,
            workspace: workspace.to_owned(),
            folder: FolderId::of(workspace)?,
            markers: markers.to_owned(),
            workspace_watch: watch(&queue, workspace, WatchFlags::MOVE_SELF)?,
            markers_watch: watch(&queue, markers, WatchFlags::empty())?,
            by_watch: HashMap::new(),
            by_path: BTreeMap::new(),
            closed: BTreeSet::new(),
            is_open: true,
            not_watched: BTreeSet::new(),
            not_watched_is_new: false,
            ran_out: false,
            reports: Arc::clone(reports),
            waiting,
            is_stopped: Arc::clone(&is_stopped),
        };
        let (stop, stop_reading) = io::pipe()?;
        let mut watcher = Watcher {
            stop_reading: Some(stop_reading),
            is_stopped,
            threads: Vec::new(),
            lag: Duration::ZERO,
        };
        let reader = thread::Builder::new().name("workspace-events".to_owned());
        let reports = Arc::clone(reports);
        let reader = reader.spawn(move || {
            if let Err(error) = read(&queue, &stop, &events) {
                reports.failed(format!("the system's events cannot be read: {error}"));
            }
        })?;
        watcher.threads.push(reader);
        let listener = thread::Builder::new().name("workspace-watch".to_owned());
        watcher
            .threads
            .push(listener.spawn(move || folders.listen(&told))?);
        Ok(watcher)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.is_stopped.store(true, Ordering::Relaxed);
        self.stop_reading = None;
        for thread in self.threads.drain(..) {
            // One that panicked has ended too, and the panic was shown when it happened.
            let _ = thread.join();
        }
    }
}

/// What Linux told, as a value of its own.
#[derive(Debug)]
struct Event {
    watch: i32,
    kind: ReadFlags,
    /// What it happened to in the watched folder. None when it happened to the folder itself.
    name: Option<OsString>,
}

/// How far the one who works out the events is behind.
#[derive(Default)]
struct Waiting {
    events: AtomicUsize,
    /// Whether events are dropped until the one who listens watches everything anew.
    is_dropping: AtomicBool,
}

/// Where the thread that reads puts the events.
struct Events {
    sender: Sender<Event>,
    waiting: Arc<Waiting>,
}

impl Events {
    /// Hands on `event`, or drops it when too many wait. Returns whether anybody listens.
    fn hand_on(&self, event: Event) -> bool {
        if self.waiting.is_dropping.load(Ordering::SeqCst) {
            return true;
        }
        let event = if self.waiting.events.fetch_add(1, Ordering::SeqCst) < MOST_WAITING {
            event
        } else {
            self.waiting.is_dropping.store(true, Ordering::SeqCst);
            Event {
                watch: -1,
                kind: ReadFlags::QUEUE_OVERFLOW,
                name: None,
            }
        };
        self.sender.send(event).is_ok()
    }
}

/// Hands on each event as it comes, until `stop` is closed or nobody listens.
fn read(queue: &OwnedFd, stop: &io::PipeReader, events: &Events) -> io::Result<()> {
    let mut buffer = vec![MaybeUninit::uninit(); READ_AT_ONCE];
    let mut reader = inotify::Reader::new(queue, &mut buffer);
    loop {
        let event = match reader.next() {
            Ok(event) => Event {
                watch: event.wd(),
                kind: event.events(),
                name: event
                    .file_name()
                    .map(|name| OsStr::from_bytes(name.to_bytes()).to_owned()),
            },
            Err(Errno::AGAIN) => {
                let mut waited_for = [
                    PollFd::new(stop, PollFlags::IN),
                    PollFd::new(queue, PollFlags::IN),
                ];
                match poll(&mut waited_for, None) {
                    Ok(_) | Err(Errno::INTR) => {}
                    Err(error) => return Err(error.into()),
                }
                if !waited_for[0].revents().is_empty() {
                    return Ok(());
                }
                continue;
            }
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
        };
        if !events.hand_on(event) {
            return Ok(());
        }
    }
}

/// Which folders are watched, and what an event in one of them means.
struct Folders {
    queue: OwnedFd,
    disks: Disks,
    workspace: PathBuf,
    /// What the workspace is, whatever is at its path later.
    folder: FolderId,
    markers: PathBuf,
    workspace_watch: i32,
    markers_watch: i32,
    /// The folder of each watch, without the workspace itself.
    by_watch: HashMap<i32, WorkspacePath>,
    by_path: BTreeMap<WorkspacePath, i32>,
    /// The folders that this user may not look into, whose own permissions or those of a folder
    /// above them forbid it.
    closed: BTreeSet<WorkspacePath>,
    /// Whether this user may look into the workspace itself.
    is_open: bool,
    /// The folders that cannot be watched, with all below each.
    not_watched: BTreeSet<WorkspacePath>,
    /// Whether the reports hold other folders than `not_watched`. There can be tens of thousands,
    /// so they are handed over once for each marker and not for each event.
    not_watched_is_new: bool,
    /// Whether Linux refused to watch one of those because this user watches as many as it allows.
    ran_out: bool,
    reports: Arc<Reports>,
    waiting: Arc<Waiting>,
    is_stopped: Arc<AtomicBool>,
}

impl Folders {
    /// Watches every folder, then works through the events until no more come.
    fn listen(mut self, events: &Receiver<Event>) {
        self.is_open = can_look_into(&self.workspace);
        self.watch_all_below(None);
        self.hand_over_not_watched();
        self.reports.is_watching();
        while let Ok(event) = events.recv() {
            if self.is_stopped.load(Ordering::Relaxed) {
                return;
            }
            self.waiting.events.fetch_sub(1, Ordering::SeqCst);
            self.take_in(&event);
        }
    }

    fn take_in(&mut self, event: &Event) {
        if event.kind.contains(ReadFlags::QUEUE_OVERFLOW) {
            // What is dropped until here is found by watching everything anew.
            self.waiting.is_dropping.store(false, Ordering::SeqCst);
            self.start_over();
            return;
        }
        if event.watch == self.markers_watch {
            if let Some(name) = &event.name {
                self.hand_over_not_watched();
                self.reports.marker(name);
            }
            return;
        }
        let folder = self.by_watch.get(&event.watch);
        if folder.is_none() && event.watch != self.workspace_watch {
            return;
        }
        if let Some(name) = &event.name {
            let path = WorkspacePath::below(folder, name);
            if event.kind.contains(ReadFlags::ISDIR) {
                self.folder_changed(path, event.kind);
            } else {
                self.reports.changed(path);
            }
        } else if event.watch == self.workspace_watch {
            if event
                .kind
                .intersects(ReadFlags::MOVE_SELF | ReadFlags::IGNORED)
            {
                self.reports.failed(WORKSPACE_GONE.to_owned());
            } else if can_look_into(&self.workspace) == self.is_open {
                self.watch_opened(None);
            } else {
                self.start_over();
            }
        } else if event.kind.contains(ReadFlags::UNMOUNT) {
            // The folder that the disk was mounted on is there again.
            if let Some(folder) = folder.cloned() {
                self.folder_changed(folder, event.kind);
            }
        } else if event.kind.contains(ReadFlags::IGNORED) {
            self.forget_watch(event.watch);
        }
    }

    /// Takes in what happened to the folder at `path`. It is told of only once it is watched, so
    /// that no change in it is missed between the two.
    fn folder_changed(&mut self, path: WorkspacePath, kind: ReadFlags) {
        if kind.contains(ReadFlags::ATTRIB) && self.by_path.contains_key(&path) {
            self.watch_opened(Some(&path));
            self.reports.permissions(path);
            return;
        }
        self.forget_all_at(&path);
        if path.folder().is_none_or(|folder| folder.name() != ".git") {
            self.watch_all_below(Some(path.clone()));
        }
        self.reports.changed(path);
    }

    /// Watches the folders in `top`, or in the workspace when that is none, that were closed and
    /// may be open now. One can have been open for a moment before, so it is told of also when it is closed again.
    fn watch_opened(&mut self, top: Option<&WorkspacePath>) {
        let closed = match top {
            Some(top) => all_in(top, self.closed.range(top.clone()..)),
            None => self.closed.iter().cloned().collect(),
        };
        for folder in closed {
            self.closed.remove(&folder);
            self.watch_all_below(Some(folder.clone()));
            self.reports.changed(folder);
        }
    }

    /// Watches everything anew, because Linux dropped events or the whole workspace opened or closed.
    fn start_over(&mut self) {
        let reports = Arc::clone(&self.reports);
        let markers = self.markers.clone();
        reports.lost_track(&markers, || self.watch_again());
    }

    fn watch_again(&mut self) {
        let before = std::mem::take(&mut self.by_watch);
        self.by_path.clear();
        self.closed.clear();
        self.not_watched.clear();
        self.not_watched_is_new = true;
        self.is_open = can_look_into(&self.workspace);
        self.ran_out = false;
        self.watch_all_below(None);
        for watch in before.keys() {
            if !self.by_watch.contains_key(watch) {
                self.end_watch(*watch);
            }
        }
        self.hand_over_not_watched();
    }

    fn hand_over_not_watched(&mut self) {
        if std::mem::take(&mut self.not_watched_is_new) {
            let ran_out = self.ran_out && !self.not_watched.is_empty();
            self.reports.cannot_watch(self.not_watched.clone(), ran_out);
        }
    }

    /// Watches `top`, or the workspace when that is none, and the folders below it.
    ///
    /// Each folder is watched before it is listed, so a folder that is made meanwhile is either in
    /// the list or in an event.
    fn watch_all_below(&mut self, top: Option<WorkspacePath>) {
        // Without a new list the one from before still says most of it.
        let _ = self.disks.look_again();
        self.name_not_watchable(top.as_ref());
        let mut left = vec![top];
        while let Some(folder) = left.pop() {
            if self.is_stopped.load(Ordering::Relaxed) {
                return;
            }
            let folders_in_it = match &folder {
                Some(folder) => self.watch_folder(folder),
                None => folders_in(&self.workspace),
            };
            match folders_in_it {
                Ok(names) => {
                    let below = names
                        .iter()
                        .map(|name| WorkspacePath::below(folder.as_ref(), name));
                    left.extend(below.map(Some));
                }
                Err(error) => self.not_listed(folder, &error),
            }
        }
    }

    /// Names what is mounted in `top`, or in the workspace when that is none, and cannot be watched.
    fn name_not_watchable(&mut self, top: Option<&WorkspacePath>) {
        let places = self.disks.not_watchable();
        let paths = places.filter_map(|place| {
            let path = place.strip_prefix(&self.workspace).ok()?;
            WorkspacePath::new(path.as_os_str().as_bytes())
        });
        let paths = paths.filter(|path| top.is_none_or(|top| path.is_in(top)));
        for path in paths.collect::<Vec<_>>() {
            self.cannot_watch(path);
        }
    }

    /// Remembers that `folder`, or the workspace when that is none, could not be watched or listed.
    fn not_listed(&mut self, folder: Option<WorkspacePath>, error: &io::Error) {
        match (error.kind(), folder) {
            // It is gone, and there is an event for that. But when a folder above the workspace was
            // moved, all of it seems to be gone.
            (io::ErrorKind::NotFound | io::ErrorKind::NotADirectory, _) => {
                if FolderId::of(&self.workspace).ok() != Some(self.folder) {
                    self.reports.failed(WORKSPACE_GONE.to_owned());
                }
            }
            // There is an event when the workspace opens again.
            (io::ErrorKind::PermissionDenied, None) => {}
            (io::ErrorKind::PermissionDenied, Some(folder)) => {
                self.closed.insert(folder);
            }
            (kind, Some(folder)) => {
                self.ran_out |= kind == io::ErrorKind::StorageFull;
                self.cannot_watch(folder);
            }
            (_, None) => {
                let problem = format!("the workspace cannot be listed: {error}");
                self.reports.failed(problem);
            }
        }
    }

    fn cannot_watch(&mut self, folder: WorkspacePath) {
        let mut and_above = iter::successors(Some(folder.clone()), WorkspacePath::folder);
        if !and_above.any(|folder| self.not_watched.contains(&folder)) {
            self.not_watched.insert(folder);
            self.not_watched_is_new = true;
        }
    }

    /// Watches `folder` and lists the folders in it. In a `.git`, no other folder matters.
    fn watch_folder(&mut self, folder: &WorkspacePath) -> io::Result<Vec<OsString>> {
        let place = self.workspace.join(folder.as_path());
        if self.disks.is_remote(&place) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let watch = watch(&self.queue, &place, WatchFlags::empty())?;
        if watch == self.workspace_watch {
            // The workspace is mounted in itself, and it has one watch, which was just changed.
            self.watch_workspace()?;
            return Err(io::ErrorKind::Unsupported.into());
        }
        if let Err(error) = is_no_link(&place, fs::canonicalize(&place)) {
            // Then this can be the watch of another folder, which goes on.
            if watch != self.markers_watch && !self.by_watch.contains_key(&watch) {
                self.end_watch(watch);
            }
            return Err(error);
        }
        let id = FolderId::of(&place).ok();
        let workspace = self.workspace.clone();
        self.keep_watch(folder, watch, |earlier| {
            id.is_some() && FolderId::of(&workspace.join(earlier.as_path())).ok() == id
        });
        if folder.name() == ".git" {
            return Ok(Vec::new());
        }
        folders_in(&place)
    }

    /// Remembers that `watch` is on `folder`. It can have been on another path until now, and
    /// `is_there_too` tells whether the folder is still at that one.
    fn keep_watch(
        &mut self,
        folder: &WorkspacePath,
        watch: i32,
        is_there_too: impl Fn(&WorkspacePath) -> bool,
    ) {
        let earlier = self.by_watch.insert(watch, folder.clone());
        self.by_path.insert(folder.clone(), watch);
        let Some(earlier) = earlier.filter(|earlier| earlier != folder) else {
            return;
        };
        self.by_path.remove(&earlier);
        if is_there_too(&earlier) {
            // One that is mounted at two places has one watch, which tells of one of them.
            self.cannot_watch(earlier);
        } else {
            // It was moved here. What is still to be told of it was done at its earlier place.
            self.reports.changed(earlier);
        }
    }

    fn watch_workspace(&self) -> io::Result<i32> {
        watch(&self.queue, &self.workspace, WatchFlags::MOVE_SELF)
    }

    /// Stops to watch what was at `path`, which is not there any more.
    fn forget_all_at(&mut self, path: &WorkspacePath) {
        let watched = self.by_path.range(path.clone()..).map(|(folder, _)| folder);
        for folder in all_in(path, watched) {
            if let Some(watch) = self.by_path.get(&folder).copied() {
                self.forget_watch(watch);
                self.end_watch(watch);
            }
        }
        for folder in all_in(path, self.closed.range(path.clone()..)) {
            self.closed.remove(&folder);
        }
        for folder in all_in(path, self.not_watched.range(path.clone()..)) {
            self.not_watched.remove(&folder);
            self.not_watched_is_new = true;
        }
    }

    fn forget_watch(&mut self, watch: i32) {
        if let Some(path) = self.by_watch.remove(&watch) {
            self.by_path.remove(&path);
        }
    }

    fn end_watch(&self, watch: i32) {
        // It fails when the folder is gone, and then the watch has ended by itself.
        let _ = inotify::remove_watch(&self.queue, watch);
    }
}

/// Those of `folders` that are `top` or lie in it. They are sorted and start at `top`.
fn all_in<'a>(
    top: &WorkspacePath,
    folders: impl Iterator<Item = &'a WorkspacePath>,
) -> Vec<WorkspacePath> {
    // What sorts between a folder and a path in it can be a name of its own, such as `a-b` between
    // `a` and `a/b`.
    let alike = folders.take_while(|folder| folder.as_bytes().starts_with(top.as_bytes()));
    alike.filter(|folder| folder.is_in(top)).cloned().collect()
}

/// Adds a watch for `place`, a folder and no link to one, or finds the one it has.
fn watch(queue: impl AsFd, place: &Path, more: WatchFlags) -> io::Result<i32> {
    let kinds = WatchFlags::CREATE
        | WatchFlags::DELETE
        | WatchFlags::MOVE
        | WatchFlags::MODIFY
        // The end of a write through memory sends nothing else.
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::ATTRIB;
    let how = WatchFlags::ONLYDIR | WatchFlags::DONT_FOLLOW | WatchFlags::EXCL_UNLINK;
    Ok(inotify::add_watch(queue, place, kinds | how | more)?)
}

/// Whether the folder at `place` is in the workspace, which it is not when a folder above it became a
/// link. `real` is where the path leads. When nobody can tell, the reason is passed on, since it says
/// when to try again.
fn is_no_link(place: &Path, real: io::Result<PathBuf>) -> io::Result<()> {
    if real? == place {
        Ok(())
    } else {
        Err(io::ErrorKind::NotFound.into())
    }
}

fn folders_in(place: &Path) -> io::Result<Vec<OsString>> {
    let mut folders = Vec::new();
    for entry in fs::read_dir(place)? {
        let entry = entry?;
        if is_folder(entry.file_type())? {
            folders.push(entry.file_name());
        }
    }
    Ok(folders)
}

/// Whether an entry of this kind is a folder. Some disks do not list the kind, so it is looked up,
/// and an entry that is gone by then must not end the list.
fn is_folder(kind: io::Result<fs::FileType>) -> io::Result<bool> {
    match kind {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        kind => Ok(kind?.is_dir()),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::workspace_watch::Changes;

    /// A made-up workspace with a folder `a`, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let root = std::env::temp_dir();
            let root = root.join(format!("halter-inotify-{name}-{}", std::process::id()));
            fs::create_dir_all(root.join("work/a")).unwrap();
            fs::create_dir(root.join("markers")).unwrap();
            Scratch(root)
        }

        fn at(&self, path: &str) -> PathBuf {
            self.0.join(path)
        }

        /// The folders of the workspace, watched, with nobody who reads the events.
        fn folders(&self, reports: &Arc<Reports>) -> Folders {
            let queue = inotify::init(CreateFlags::NONBLOCK).unwrap();
            let mut folders = Folders {
                workspace: self.at("work"),
                folder: FolderId::of(&self.at("work")).unwrap(),
                markers: self.at("markers"),
                workspace_watch: watch(&queue, &self.at("work"), WatchFlags::MOVE_SELF).unwrap(),
                markers_watch: watch(&queue, &self.at("markers"), WatchFlags::empty()).unwrap(),
                queue,
                disks: Disks::of(&self.at("work")).unwrap(),
                by_watch: HashMap::new(),
                by_path: BTreeMap::new(),
                closed: BTreeSet::new(),
                is_open: true,
                not_watched: BTreeSet::new(),
                not_watched_is_new: false,
                ran_out: false,
                reports: Arc::clone(reports),
                waiting: Arc::default(),
                is_stopped: Arc::default(),
            };
            folders.watch_all_below(None);
            folders
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn path(path: &str) -> WorkspacePath {
        WorkspacePath::new(path).unwrap()
    }

    #[test]
    fn only_a_refusal_for_too_many_watches_says_that_the_system_ran_out() {
        let scratch = Scratch::new("ran-out");
        let reports = Arc::new(Reports::default());
        let mut folders = scratch.folders(&reports);
        let mut ran_out_after = |name: &str, kind: io::ErrorKind| {
            folders.not_listed(Some(path(name)), &kind.into());
            folders.hand_over_not_watched();
            reports.ran_out()
        };
        assert!(!ran_out_after("a", io::ErrorKind::Other));
        assert!(ran_out_after("b", io::ErrorKind::StorageFull));
        assert!(ran_out_after("c", io::ErrorKind::Other));
    }

    #[tokio::test]
    async fn dropped_events_are_told_and_the_folders_of_now_are_watched() {
        let scratch = Scratch::new("overflow");
        let reports = Arc::new(Reports::default());
        let mut folders = scratch.folders(&reports);
        let gone = folders.by_path[&path("a")];
        fs::rename(scratch.at("work/a"), scratch.at("a")).unwrap();
        fs::create_dir(scratch.at("work/b")).unwrap();
        for number in ["3", "12"] {
            fs::write(scratch.at("markers").join(number), "").unwrap();
        }

        folders.take_in(&Event {
            watch: -1,
            kind: ReadFlags::QUEUE_OVERFLOW,
            name: None,
        });

        let expected = Changes {
            lost_track: true,
            ..Changes::default()
        };
        assert_eq!(reports.take(), expected);
        reports
            .until(|progress| progress.last_marker == 12)
            .await
            .unwrap();
        assert_eq!(folders.by_path.keys().collect::<Vec<_>>(), [&path("b")]);
        assert_eq!(folders.by_watch.len(), 1);
        // Its watch was ended, so there is none to end.
        assert!(inotify::remove_watch(&folders.queue, gone).is_err());
    }

    #[test]
    fn nothing_is_kept_of_a_folder_that_is_gone() {
        let scratch = Scratch::new("gone");
        let reports = Arc::new(Reports::default());
        for is_told_by_its_own_watch in [true, false] {
            let mut folders = scratch.folders(&reports);
            let event = if is_told_by_its_own_watch {
                Event {
                    watch: folders.by_path[&path("a")],
                    kind: ReadFlags::IGNORED,
                    name: None,
                }
            } else {
                fs::remove_dir(scratch.at("work/a")).unwrap();
                Event {
                    watch: folders.workspace_watch,
                    kind: ReadFlags::DELETE | ReadFlags::ISDIR,
                    name: Some("a".into()),
                }
            };

            folders.take_in(&event);

            assert_eq!(folders.by_path, BTreeMap::new());
            assert_eq!(folders.by_watch, HashMap::new());
        }
    }

    #[test]
    fn a_folder_whose_disk_is_unmounted_is_told_and_watched_as_it_is_then() {
        let scratch = Scratch::new("unmount");
        let reports = Arc::new(Reports::default());
        let mut folders = scratch.folders(&reports);
        let disk = folders.by_path[&path("a")];
        fs::create_dir(scratch.at("work/a/below")).unwrap();

        for kind in [ReadFlags::UNMOUNT, ReadFlags::IGNORED] {
            folders.take_in(&Event {
                watch: disk,
                kind,
                name: None,
            });
        }

        let expected = Changes {
            changed: vec![path("a")],
            ..Changes::default()
        };
        assert_eq!(reports.take(), expected);
        let watched: Vec<_> = folders.by_path.keys().cloned().collect();
        assert_eq!(watched, [path("a"), path("a/below")]);
        assert_ne!(folders.by_path[&path("a")], disk);
    }

    #[test]
    fn a_folder_that_is_mounted_twice_is_named_as_not_watched_at_one_place() {
        let scratch = Scratch::new("twice");
        let reports = Arc::new(Reports::default());
        let mut folders = scratch.folders(&reports);
        let watch = folders.by_path[&path("a")];

        folders.keep_watch(&path("twin"), watch, |earlier| *earlier == path("a"));
        folders.keep_watch(&path("twin"), watch, |_| panic!("it was there before"));

        assert_eq!(folders.not_watched, BTreeSet::from([path("a")]));
        assert_eq!(folders.by_path, BTreeMap::from([(path("twin"), watch)]));
        assert_eq!(folders.by_watch, HashMap::from([(watch, path("twin"))]));
        assert_eq!(reports.take(), Changes::default());
    }

    #[test]
    fn what_is_mounted_and_cannot_be_watched_is_named_where_it_is_looked_for() {
        let scratch = Scratch::new("mounted");
        let mut folders = scratch.folders(&Arc::default());
        let work = scratch.at("work");
        let nfs = |number, name| {
            let place = work.join(name);
            format!(
                "{number} 1 0:40 / {} rw - nfs server:/ rw\n",
                place.display()
            )
        };
        folders.disks = Disks::listed(&work, &[nfs(2, "a/far"), nfs(3, "b")].concat());

        folders.watch_all_below(Some(path("a")));
        assert_eq!(folders.not_watched, BTreeSet::from([path("a/far")]));
        folders.watch_all_below(None);

        let expected = BTreeSet::from([path("a/far"), path("b")]);
        assert_eq!(folders.not_watched, expected);
    }

    #[test]
    fn a_folder_found_at_a_new_place_is_told_at_its_earlier_one() {
        let scratch = Scratch::new("moved");
        let reports = Arc::new(Reports::default());
        let mut folders = scratch.folders(&reports);
        fs::rename(scratch.at("work/a"), scratch.at("work/z")).unwrap();

        folders.watch_all_below(Some(path("z")));

        assert_eq!(reports.take().changed, [path("a")]);
        assert_eq!(folders.not_watched, BTreeSet::new());
        let watched: Vec<_> = folders.by_path.keys().cloned().collect();
        assert_eq!(watched, [path("z")]);
    }

    #[test]
    fn a_folder_below_what_became_a_link_is_left_alone() {
        let scratch = Scratch::new("links");
        fs::create_dir(scratch.at("outside")).unwrap();
        symlink(".", scratch.at("work/here")).unwrap();
        symlink("..", scratch.at("work/above")).unwrap();
        let reports = Arc::new(Reports::default());
        let mut folders = scratch.folders(&reports);
        let before = folders.by_path.clone();

        folders.watch_all_below(Some(path("here/a")));
        folders.watch_all_below(Some(path("above/outside")));

        assert_eq!(folders.by_path, before);
        assert_eq!(folders.by_watch.len(), 1);
        assert_eq!(folders.not_watched, BTreeSet::new());
        let a = folders.by_path[&path("a")];
        assert!(inotify::remove_watch(&folders.queue, a).is_ok());
        // The one outside got the next number, and has none any more.
        assert!(inotify::remove_watch(&folders.queue, a + 1).is_err());
    }

    #[test]
    fn a_link_to_the_markers_does_not_end_their_watch() {
        let scratch = Scratch::new("to-markers");
        symlink("..", scratch.at("work/up")).unwrap();
        let mut folders = scratch.folders(&Arc::default());

        folders.watch_all_below(Some(path("up/markers")));

        assert!(inotify::remove_watch(&folders.queue, folders.markers_watch).is_ok());
    }

    #[test]
    fn a_folder_that_closed_while_it_was_looked_at_is_no_link() {
        let place = Path::new("/made-up/work/src");
        assert!(is_no_link(place, Ok(place.to_owned())).is_ok());
        let link = is_no_link(place, Ok("/made-up/other/src".into()));
        assert_eq!(link.unwrap_err().kind(), io::ErrorKind::NotFound);
        let closed = is_no_link(place, Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(closed.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }

    #[tokio::test]
    async fn a_folder_that_seems_gone_because_the_workspace_was_moved_ends_the_watch() {
        let scratch = Scratch::new("away");
        let reports = Arc::new(Reports::default());
        let mut folders = scratch.folders(&reports);
        folders.watch_all_below(Some(path("gone")));
        reports.until(|_| true).await.unwrap();

        fs::rename(scratch.at("work"), scratch.at("elsewhere")).unwrap();
        folders.watch_all_below(Some(path("a")));

        reports.until(|_| true).await.unwrap_err();
    }

    #[test]
    fn a_workspace_that_is_there_again_inside_itself_goes_on_as_itself() {
        let scratch = Scratch::new("inside");
        // A link above the folder leads to the workspace, as a second mount of it would.
        symlink("..", scratch.at("work/up")).unwrap();
        let reports = Arc::new(Reports::default());
        let mut folders = scratch.folders(&reports);

        folders.watch_all_below(Some(path("up/work")));

        assert_eq!(folders.not_watched, BTreeSet::from([path("up/work")]));
        assert!(!folders.by_watch.contains_key(&folders.workspace_watch));
        fs::rename(scratch.at("work"), scratch.at("elsewhere")).unwrap();
        let mut buffer = [MaybeUninit::uninit(); 1024];
        let mut events = inotify::Reader::new(&folders.queue, &mut buffer);
        assert_eq!(events.next().unwrap().events(), ReadFlags::MOVE_SELF);
    }

    #[test]
    fn events_are_dropped_while_too_many_wait() {
        let scratch = Scratch::new("waiting");
        let mut folders = scratch.folders(&Arc::default());
        let (sender, told) = mpsc::channel();
        let waiting = Arc::clone(&folders.waiting);
        let events = Events { sender, waiting };
        let event = |watch| Event {
            watch,
            kind: ReadFlags::MODIFY,
            name: None,
        };
        folders
            .waiting
            .events
            .store(MOST_WAITING - 1, Ordering::SeqCst);

        for watch in [1, 2, 3] {
            assert!(events.hand_on(event(watch)));
        }

        assert_eq!(told.try_recv().unwrap().watch, 1);
        let dropped = told.try_recv().unwrap();
        assert_eq!(dropped.kind, ReadFlags::QUEUE_OVERFLOW);
        assert!(told.try_recv().is_err());
        folders.waiting.events.store(0, Ordering::SeqCst);
        folders.take_in(&dropped);
        assert!(events.hand_on(event(4)));
        assert_eq!(told.try_recv().unwrap().watch, 4);
        drop(told);
        assert!(!events.hand_on(event(5)));
    }

    #[test]
    fn a_listener_counts_the_events_that_it_took_in() {
        let scratch = Scratch::new("counts");
        let folders = scratch.folders(&Arc::default());
        let waiting = Arc::clone(&folders.waiting);
        let (sender, told) = mpsc::channel();
        let events = Events {
            sender,
            waiting: Arc::clone(&waiting),
        };
        for _ in 0..3 {
            events.hand_on(Event {
                watch: -1,
                kind: ReadFlags::MODIFY,
                name: None,
            });
        }
        assert_eq!(waiting.events.load(Ordering::SeqCst), 3);
        drop(events);

        folders.listen(&told);

        assert_eq!(waiting.events.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_entry_that_is_gone_before_its_kind_is_known_is_no_folder() {
        let gone = || io::Error::from(io::ErrorKind::NotFound);
        assert!(!is_folder(Err(gone())).unwrap());
        let closed = is_folder(Err(io::ErrorKind::PermissionDenied.into()));
        assert_eq!(closed.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn dropping_the_watcher_ends_its_threads() {
        let scratch = Scratch::new("drop");
        let reports = Arc::new(Reports::default());
        let watcher = Watcher::start(&scratch.at("work"), &scratch.at("markers"), &reports);

        drop(watcher.unwrap());

        assert_eq!(Arc::strong_count(&reports), 1);
    }
}
