//! Tests of dropping old sessions' snapshots and of packing the store.

use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::snapshot::take_snapshot;
use halter_core::checkpoint_store::sorting::{Coverage, SnapshotLimits};
use halter_core::checkpoint_store::store_folder::{make_store_folder, prepare_store};
use halter_core::checkpoint_store::store_git::StoreGit;
use halter_core::checkpoint_store::tidying::{pack, sweep};
use halter_core::checkpoint_store::workspace_git::WorkspaceGit;
use halter_core::checkpoints::CheckpointFailure;
use jiff::{SignedDuration, Timestamp};

const DAY: i64 = 24 * 60 * 60;

/// The time `days` days after a made-up first one.
fn day(days: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + days * DAY).expect("the time is within bounds")
}

/// A made-up workspace with a store of its own, removed when the test ends.
struct Project {
    root: PathBuf,
    git: PathBuf,
}

impl Project {
    fn new() -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let temporary = std::env::temp_dir().canonicalize();
        let root = temporary.expect("the system has a temporary folder");
        let root = root.join(format!(
            "halter-tidying-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let git = find_git().expect("git is installed");
        let project = Project { root, git };
        fs::create_dir_all(project.root.join("work")).expect("the temporary folder is writable");
        make_store_folder(&project.store()).expect("the scratch folder is writable");
        prepare_store(&project.store_git()).expect("the store can be made");
        project
    }

    fn store(&self) -> PathBuf {
        self.root.join("store")
    }

    fn store_git(&self) -> StoreGit {
        let lock = File::create(self.store().join("lock")).expect("the store is writable");
        StoreGit::new(self.git.clone(), self.store(), lock)
    }

    fn write(&self, name: &str, contents: &str) {
        fs::write(self.root.join("work").join(name), contents).expect("the workspace is writable");
    }

    fn snapshot(&self, session: &str, now: Timestamp) -> String {
        let git = WorkspaceGit::new(self.store_git(), self.root.join("work"))
            .expect("the ignore files are read");
        let coverage = Coverage {
            limits: SnapshotLimits::DEFAULT,
            hidden: Vec::new(),
        };
        take_snapshot(&git, session, &coverage, now, &mut |_| ()).expect("the snapshot is taken")
    }

    fn sweep(&self, keep_days: i64, now: Timestamp) -> Result<usize, CheckpointFailure> {
        let keep = SignedDuration::from_secs(keep_days * DAY);
        sweep(&self.store_git(), keep, now)
    }

    fn pack(&self) -> Result<bool, CheckpointFailure> {
        pack(&self.git, &self.store())
    }

    fn has(&self, id: &str) -> bool {
        let mut command = self.store_git().command().expect("the lock can be copied");
        let ended = command.args(["cat-file", "-e", id]).output();
        ended.expect("git starts").status.success()
    }

    fn sessions(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.store().join("refs/sessions"))
            .expect("the store has sessions")
            .map(|entry| entry.expect("the folder can be read").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// The files in the store's `objects`, as a folder and a name.
    fn objects(&self) -> Vec<PathBuf> {
        let folders = fs::read_dir(self.store().join("objects")).expect("the store has objects");
        folders
            .flat_map(|folder| {
                let folder = folder.expect("the folder can be read").path();
                fs::read_dir(folder).expect("the folder can be read")
            })
            .map(|file| file.expect("the folder can be read").path())
            .collect()
    }

    fn packs(&self) -> usize {
        let files = self.objects();
        files
            .iter()
            .filter(|file| file.extension().is_some_and(|end| end == "pack"))
            .count()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Sets the time a file was changed last to `days` days ago.
fn age(file: &Path, days: u64) {
    let then = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
    // Git makes its objects read-only, and only the open file's own times are set.
    let file = File::open(file).expect("the file can be opened");
    file.set_times(FileTimes::new().set_modified(then))
        .expect("the file's times can be set");
}

#[test]
fn a_session_is_dropped_once_its_last_snapshot_is_older_than_the_limit() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("old", day(0));
    let first = project.snapshot("busy", day(0));
    project.write("a", "2");
    project.snapshot("busy", day(1));
    assert_eq!(project.sweep(30, day(30)), Ok(0));
    assert_eq!(project.sessions(), ["busy", "old"]);

    let just_after = day(31);
    assert_eq!(project.sweep(30, just_after), Ok(1));
    assert_eq!(project.sessions(), ["busy"]);
    assert!(project.has(&first));
}

#[test]
fn a_sweep_waits_a_day_after_the_last_one() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    assert_eq!(project.sweep(1, day(1)), Ok(0));
    let hour = SignedDuration::from_hours(1);
    assert_eq!(project.sweep(1, day(2) - hour), Ok(0));
    assert_eq!(project.sweep(1, day(2)), Ok(1));
}

#[test]
fn a_sweep_noted_in_the_future_or_not_readable_does_not_stop_the_next() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    assert_eq!(project.sweep(1000, day(500)), Ok(0));
    assert_eq!(project.sweep(1, day(2)), Ok(1));
    project.snapshot("s", day(0));
    fs::write(project.store().join("swept"), "x").unwrap();
    assert_eq!(project.sweep(1, day(2)), Ok(1));
}

#[test]
fn a_lock_a_killed_git_left_does_not_stop_a_sweep() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    for left in ["refs/sessions/s.lock", "packed-refs.lock"] {
        fs::write(project.store().join(left), "").unwrap();
    }
    assert_eq!(project.sweep(1, day(2)), Ok(1));
}

#[test]
fn a_sweep_that_failed_is_tried_again_at_the_next_start() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    let reference = project.store().join("refs/sessions/s");
    let id = fs::read(&reference).unwrap();
    fs::write(&reference, "0123456789".repeat(4)).unwrap();
    assert!(project.sweep(1, day(2)).is_err());
    fs::write(&reference, id).unwrap();
    assert_eq!(project.sweep(1, day(2)), Ok(1));
}

#[test]
fn an_unchanged_workspace_gives_a_new_snapshot_once_a_day_so_its_session_stays() {
    let project = Project::new();
    project.write("a", "1");
    let first = project.snapshot("s", day(0));
    let hour = SignedDuration::from_hours(1);
    assert_eq!(project.snapshot("s", day(1) - hour), first);
    let second = project.snapshot("s", day(1));
    assert_ne!(second, first);
    assert_eq!(project.sweep(1, day(2)), Ok(0));
    assert_eq!(project.sessions(), ["s"]);
}

#[test]
fn a_store_is_packed_after_its_first_snapshot_and_then_only_with_many_loose_objects() {
    let project = Project::new();
    assert_eq!(project.pack(), Ok(false));
    project.write("a", "1");
    let first = project.snapshot("s", day(0));
    assert_eq!(project.pack(), Ok(true));
    assert_eq!(project.packs(), 1);
    assert!(project.has(&first));
    project.write("a", "2");
    let second = project.snapshot("s", day(0));
    assert_eq!(project.pack(), Ok(false));

    // Git takes only names of 38 digits for objects, so it leaves these alone.
    let folder = project.store().join("objects/00");
    fs::create_dir_all(&folder).unwrap();
    let there_already = project
        .objects()
        .iter()
        .filter(|file| file.parent().unwrap().file_name().unwrap().len() == 2)
        .count();
    for number in there_already..10_000 {
        File::create(folder.join(format!("made-up-{number}"))).unwrap();
    }
    assert_eq!(project.pack(), Ok(false));
    File::create(folder.join("one-more")).unwrap();
    assert_eq!(project.pack(), Ok(true));
    assert!(project.has(&first) && project.has(&second));
}

#[test]
fn packing_removes_what_no_snapshot_holds_after_two_days() {
    let project = Project::new();
    project.write("a", "gone");
    let dropped = project.snapshot("old", day(0));
    project.write("a", "kept");
    let kept = project.snapshot("new", day(40));
    assert_eq!(project.sweep(30, day(40)), Ok(1));
    let objects = project.objects();
    for file in &objects {
        age(file, 1);
    }
    assert_eq!(project.pack(), Ok(true));
    assert!(project.has(&dropped) && project.has(&kept));

    let project = Project::new();
    project.write("a", "gone");
    let dropped = project.snapshot("old", day(0));
    project.write("a", "kept");
    let kept = project.snapshot("new", day(40));
    assert_eq!(project.sweep(30, day(40)), Ok(1));
    for file in project.objects() {
        age(&file, 3);
    }
    assert_eq!(project.pack(), Ok(true));
    assert!(!project.has(&dropped) && project.has(&kept));
}

#[test]
fn what_the_next_snapshot_needs_outlives_a_packing() {
    let project = Project::new();
    project.write("a", "1");
    project.write("b", "2");
    project.snapshot("old", day(0));
    assert_eq!(project.sweep(1, day(9)), Ok(1));
    for file in project.objects() {
        age(&file, 9);
    }
    // No session holds these files now, but the index still does.
    assert_eq!(project.pack(), Ok(true));
    let next = project.snapshot("new", day(9));
    let mut check = project.store_git().command().unwrap();
    let checked = check
        .args(["fsck", "--full", "--strict", &next])
        .output()
        .unwrap();
    assert!(checked.status.success(), "{checked:?}");
}

#[test]
fn files_a_killed_packing_left_do_not_stop_the_next() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    // This test's own process runs, as another one with the killed git's number can.
    let left = format!("{} {}\n", std::process::id(), host_name());
    for file in ["gc.pid", "gc.pid.lock"] {
        fs::write(project.store().join(file), &left).unwrap();
    }
    assert_eq!(project.pack(), Ok(true));
}

/// This machine's name, as git writes it beside a process's number.
fn host_name() -> String {
    let said = Command::new("uname").arg("-n").output();
    let name = said.expect("the system has uname").stdout;
    String::from_utf8_lossy(&name).trim().to_owned()
}

#[test]
fn a_store_that_another_session_packs_is_left_to_it() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    let other = File::create(project.store().join("packing.lock")).unwrap();
    other.lock().unwrap();
    assert_eq!(project.pack(), Ok(false));
    assert_eq!(project.packs(), 0);
    other.unlock().unwrap();
    assert_eq!(project.pack(), Ok(true));
}

#[test]
fn a_damaged_store_says_why_it_cannot_be_packed() {
    let project = Project::new();
    project.write("a", "1");
    let id = project.snapshot("s", day(0));
    fs::remove_file(
        project
            .store()
            .join("objects")
            .join(&id[..2])
            .join(&id[2..]),
    )
    .unwrap();
    let Err(CheckpointFailure::GitFailed { problem }) = project.pack() else {
        panic!("git packs a store without its snapshot");
    };
    assert!(
        problem.starts_with("packing the store failed: "),
        "{problem}"
    );
}
