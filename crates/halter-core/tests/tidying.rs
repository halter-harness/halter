//! Tests of dropping old sessions' snapshots, of packing the store and of telling what it holds.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::serve_job::{StoreJob, StorePaths, serve_job};
use halter_core::checkpoint_store::snapshot::take_snapshot;
use halter_core::checkpoint_store::sorting::{Coverage, SnapshotLimits};
use halter_core::checkpoint_store::store_folder::{make_store_folder, prepare_store};
use halter_core::checkpoint_store::store_git::StoreGit;
use halter_core::checkpoint_store::tidying::{Tidied, tidy};
use halter_core::checkpoint_store::workspace_copy::{GroupSize, WorkspaceCopy};
use halter_core::checkpoint_store::workspace_git::WorkspaceGit;
use halter_core::checkpoints::CheckpointFailure;
use halter_core::clock::ManualClock;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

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

    /// Writes 1,000 files of almost the same contents, as many as share a pack.
    fn write_many(&self) {
        // Git stores an empty file and a link apart from the pack, before and after the others.
        self.write("many-0", "");
        let lines: Vec<_> = (0..200).map(|line| (line * line).to_string()).collect();
        let same = lines.join("\n");
        for number in 1..999 {
            self.write(&format!("many-{number}"), &format!("{number}\n{same}"));
        }
        let link = self.root.join("work/many-link");
        symlink("first", link).expect("the workspace is writable");
    }

    fn snapshot(&self, session: &str, now: Timestamp) -> String {
        self.snapshot_with(self.git.clone(), session, now)
    }

    fn snapshot_with(&self, git: PathBuf, session: &str, now: Timestamp) -> String {
        let lock = File::create(self.store().join("lock")).expect("the store is writable");
        let git = StoreGit::new(git, self.store(), lock);
        let git =
            WorkspaceGit::new(git, self.root.join("work")).expect("the ignore files are read");
        let coverage = Coverage {
            limits: SnapshotLimits::DEFAULT,
            hidden: Vec::new(),
        };
        take_snapshot(&git, session, &coverage, now, &mut |_| ()).expect("the snapshot is taken")
    }

    /// What the job that looks at the whole store from `snapshot` answers.
    fn summary(&self, snapshot: &str) -> Value {
        self.answer_to(&StoreJob::Summary {
            snapshot: snapshot.to_owned(),
        })
    }

    /// The files that the store says `snapshot` holds.
    fn files(&self, snapshot: &str) -> Value {
        self.answer_to(&StoreJob::Files {
            snapshot: snapshot.to_owned(),
        })
    }

    fn answer_to(&self, job: &StoreJob) -> Value {
        let paths = StorePaths {
            git: self.git.clone(),
            store: self.store(),
            workspace: self.root.join("work"),
        };
        let job = serde_json::to_vec(job).expect("the job can be written");
        let mut answer = Vec::new();
        let clock = ManualClock::new(day(0));
        let runtime = tokio::runtime::Builder::new_current_thread().build();
        let runtime = runtime.expect("the runtime starts");
        runtime
            .block_on(serve_job(&paths, &clock, &mut job.as_slice(), &mut answer))
            .expect("the job is served");
        let mut answer: Value = serde_json::from_slice(&answer).expect("the answer is one line");
        answer["answer"].take()
    }

    fn tidy(&self, keep_days: u32, now: Timestamp) -> Result<Tidied, CheckpointFailure> {
        self.tidy_with(self.git.clone(), keep_days, now)
    }

    fn tidy_with(
        &self,
        git: PathBuf,
        keep_days: u32,
        now: Timestamp,
    ) -> Result<Tidied, CheckpointFailure> {
        let paths = StorePaths {
            git,
            store: self.store(),
            workspace: self.root.join("work"),
        };
        let clock = ManualClock::new(now);
        let runtime = tokio::runtime::Builder::new_current_thread().build();
        let runtime = runtime.expect("the runtime starts");
        runtime.block_on(tidy(&paths, keep_days, &clock))
    }

    /// A git that fails when its arguments start with `step`.
    fn git_failing_at(&self, step: &str) -> PathBuf {
        let git = self.root.join(format!("git-{step}"));
        let real = self.git.display();
        let script =
            format!("#!/bin/sh\ncase \"$*\" in '{step}'*) exit 1;; esac\nexec '{real}' \"$@\"\n");
        write_program(&git, &script);
        git
    }

    /// How many sessions a tidying drops.
    fn dropped(&self, keep_days: u32, now: Timestamp) -> usize {
        let tidied = self.tidy(keep_days, now);
        tidied.expect("the store can be tidied").dropped_sessions
    }

    /// Has the next tidying pack what is new, as a snapshot of many files does.
    fn note_new_files(&self) {
        fs::write(self.store().join("to-pack"), "new").expect("the store is writable");
    }

    /// Whether a tidying that has no session to drop packs the store.
    fn packs_now(&self) -> bool {
        let tidied = self.tidy(1000, day(0)).expect("the store can be tidied");
        assert_eq!(tidied.dropped_sessions, 0);
        tidied.packed
    }

    /// Checks that the snapshot `id` is whole.
    fn check(&self, id: &str) {
        let mut command = self.store_git().command().expect("the lock can be copied");
        let checked = command.args(["fsck", "--full", "--strict", id]).output();
        let checked = checked.expect("git starts");
        assert!(checked.status.success(), "{checked:?}");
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

    /// How many bytes the files in `objects` hold.
    fn size(&self) -> u64 {
        let size = |file: &PathBuf| fs::metadata(file).expect("the file is there").len();
        self.objects().iter().map(size).sum()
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

/// The path of the loose object `id`.
fn loose(project: &Project, id: &str) -> PathBuf {
    let (folder, name) = id.split_at(2);
    project.store().join("objects").join(folder).join(name)
}

#[test]
fn a_session_is_dropped_once_its_last_snapshot_is_older_than_the_limit() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("old", day(0));
    let first = project.snapshot("busy", day(0));
    project.write("a", "2");
    let last = project.snapshot("busy", day(1));
    assert_eq!(project.dropped(30, day(30)), 0);
    assert_eq!(project.sessions(), ["busy", "old"]);

    assert_eq!(project.dropped(30, day(31)), 1);
    assert_eq!(project.sessions(), ["busy"]);
    project.check(&first);
    project.check(&last);
}

#[test]
fn an_old_programs_copy_goes_as_a_session_does_and_is_not_counted_as_one() {
    let project = Project::new();
    project.write("a", "1");
    let coverage = Coverage {
        limits: SnapshotLimits::DEFAULT,
        hidden: Vec::new(),
    };
    for (program, taken) in [("old", day(0)), ("new", day(1))] {
        let git = WorkspaceGit::new(project.store_git(), project.root.join("work"));
        let store = project.store();
        let mut copy = WorkspaceCopy::new(&store, program, &coverage, GroupSize::FIRST);
        copy.add_group(&git.unwrap(), taken).unwrap();
    }
    assert_eq!(project.dropped(30, day(31)), 0);
    let left = |program: &str| project.store().join("refs/programs").join(program).exists();
    assert!(!left("old") && left("new"));
}

#[test]
fn a_sweep_removes_the_markers_of_a_program_that_is_gone() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    let markers = project.store().join("markers/left-behind");
    fs::create_dir_all(&markers).unwrap();
    let folder = File::open(&markers).unwrap();
    folder.set_modified(UNIX_EPOCH).unwrap();
    assert_eq!(project.dropped(8, day(1)), 0);
    assert!(!markers.exists());
}

#[test]
fn a_sweep_waits_a_day_after_the_last_one() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    assert_eq!(project.dropped(1, day(1)), 0);
    let hour = SignedDuration::from_hours(1);
    assert_eq!(project.dropped(1, day(2) - hour), 0);
    assert_eq!(project.dropped(1, day(2)), 1);
}

#[test]
fn a_sweep_noted_in_the_future_or_not_readable_does_not_stop_the_next() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    assert_eq!(project.dropped(1000, day(500)), 0);
    assert_eq!(project.dropped(1, day(2)), 1);
    project.snapshot("s", day(0));
    fs::write(project.store().join("swept"), "x").unwrap();
    assert_eq!(project.dropped(1, day(2)), 1);
}

#[test]
fn a_lock_a_killed_git_left_does_not_stop_a_sweep() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    for left in ["refs/sessions/s.lock", "packed-refs.lock"] {
        fs::write(project.store().join(left), "").unwrap();
    }
    assert_eq!(project.dropped(1, day(2)), 1);
}

#[test]
fn a_sweep_that_failed_is_tried_again_at_the_next_start() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    // Not a file, so it is not removed as one a killed git left.
    let in_the_way = project.store().join("packed-refs.lock");
    fs::create_dir(&in_the_way).unwrap();
    assert!(project.tidy(1, day(2)).is_err());
    fs::remove_dir(&in_the_way).unwrap();
    assert_eq!(project.dropped(1, day(2)), 1);
}

#[test]
fn a_damaged_session_does_not_stop_the_others_from_being_dropped() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("old", day(0));
    project.write("a", "2");
    let gone = project.snapshot("gone", day(9));
    project.write("a", "3");
    let damaged = project.snapshot("damaged", day(9));
    project.write("a", "4");
    let kept = project.snapshot("kept", day(9));
    fs::remove_file(loose(&project, &gone)).unwrap();
    let damaged = loose(&project, &damaged);
    fs::remove_file(&damaged).unwrap();
    fs::write(&damaged, "").unwrap();
    // Git cannot pack a store without a snapshot's file, and says so.
    let Err(CheckpointFailure::GitFailed { problem }) = project.tidy(5, day(9)) else {
        panic!("git packs a store with a damaged snapshot");
    };
    assert!(
        problem.starts_with("packing the store failed: "),
        "{problem}"
    );
    assert_eq!(project.sessions(), ["damaged", "kept"]);

    // The damaged file went, and the session with it at the next sweep.
    assert!(!damaged.exists());
    assert_eq!(project.dropped(5, day(10)), 1);
    assert_eq!(project.sessions(), ["kept"]);
    project.check(&kept);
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
    assert_eq!(project.dropped(1, day(2)), 0);
    assert_eq!(project.sessions(), ["s"]);
}

#[test]
fn a_store_is_packed_after_its_first_snapshot_and_then_only_with_many_loose_objects() {
    let project = Project::new();
    assert!(!project.packs_now());
    project.write("a", "1");
    let first = project.snapshot("s", day(0));
    assert!(project.packs_now());
    assert_eq!(project.packs(), 1);
    project.check(&first);
    project.write("a", "2");
    let second = project.snapshot("s", day(0));
    assert!(!project.packs_now());

    // Every file in such a folder counts, whatever its name.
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
    assert!(!project.packs_now());
    File::create(folder.join("one-more")).unwrap();
    assert!(project.packs_now());
    assert_eq!(project.packs(), 1);
    project.check(&first);
    project.check(&second);
}

#[test]
fn many_files_stored_at_once_share_a_pack_until_the_next_tidying() {
    let project = Project::new();
    project.write("first", "1");
    project.snapshot("s", day(0));
    assert!(project.packs_now());

    for number in 0..10 {
        project.write(&format!("few-{number}"), &format!("few {number}"));
    }
    project.snapshot("s", day(0));
    assert_eq!(project.packs(), 1);
    assert!(!project.packs_now());

    project.write_many();
    let many = project.snapshot("s", day(0));
    assert_eq!(project.packs(), 2);
    project.check(&many);
    let size = project.size();
    assert!(project.packs_now());
    assert_eq!(project.packs(), 1);
    project.check(&many);
    // The files differ in a few bytes only, which the tidying makes use of.
    assert!(project.size() < size / 2, "{size} and {}", project.size());
}

#[test]
fn a_large_pack_is_left_as_it_is_until_the_new_files_add_up_to_half_of_it() {
    let project = Project::new();
    project.write_many();
    let many = project.snapshot("s", day(0));
    assert!(project.packs_now());
    let packs = |project: &Project| -> BTreeSet<PathBuf> {
        let is_pack = |file: &PathBuf| file.extension().is_some_and(|end| end == "pack");
        project.objects().into_iter().filter(is_pack).collect()
    };
    let large = packs(&project);
    assert_eq!(large.len(), 1);
    let mut snapshots = vec![many];
    for (round, expected) in [(1, 2), (2, 2), (3, 3), (4, 1)] {
        for number in 0..150 {
            project.write(&format!("some-{number}"), &format!("{round} {number}"));
        }
        snapshots.push(project.snapshot("s", day(0)));
        project.note_new_files();
        assert!(project.packs_now());
        assert!(!project.packs_now());
        let now = packs(&project);
        assert_eq!(now.len(), expected, "{round}");
        assert_eq!(now.is_superset(&large), round < 4, "{round}");
    }
    for snapshot in &snapshots {
        project.check(snapshot);
    }
}

#[test]
fn a_joining_that_was_killed_loses_nothing_and_is_done_again() {
    let project = Project::new();
    project.write_many();
    let first = project.snapshot("s", day(0));
    assert!(project.packs_now());
    project.write("many-1", "changed");
    for number in 0..150 {
        project.write(&format!("some-{number}"), &number.to_string());
    }
    let second = project.snapshot("s", day(0));
    project.note_new_files();
    for step in ["pack-objects", "show-index"] {
        let stops = project.git_failing_at(step);
        assert!(project.tidy_with(stops, 1000, day(0)).is_err());
        project.check(&first);
        project.check(&second);
    }
    assert!(project.packs_now());
    assert!(!project.packs_now());
    assert_eq!(project.packs(), 1);
    project.check(&first);
    project.check(&second);
}

#[test]
fn many_files_that_cannot_share_a_pack_are_stored_apart() {
    let project = Project::new();
    for number in 0..1_000 {
        project.write(&format!("many-{number}"), "alike, so git stores one");
    }
    // As when a file shrinks while it is read: git stops, and names it in words of its own.
    let git = project.root.join("git");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *core.bigFileThreshold=1*)\n\
         echo half > \"$GIT_DIR/objects/pack/tmp_pack_AbCdEf\"\n\
         echo \"fatal: failed to read 9 bytes from 'many-1'\" >&2; exit 128;; esac\n\
         exec '{}' \"$@\"\n",
        project.git.display()
    );
    write_program(&git, &script);
    let id = project.snapshot_with(git, "s", day(0));
    project.check(&id);
    assert_eq!(project.packs(), 0);
    let half = project.store().join("objects/pack/tmp_pack_AbCdEf");
    assert!(!half.exists());
    assert_eq!(project.snapshot("s", day(0)), id);
}

#[test]
fn a_half_written_pack_goes_with_the_next_snapshot_unless_it_is_being_written() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    assert!(project.packs_now());
    let half = project.store().join("objects/pack/tmp_pack_AbCdEf");
    fs::write(&half, "half").unwrap();
    let other = File::create(project.store().join("tidying.lock")).unwrap();
    other.lock().unwrap();
    project.check(&project.snapshot("s", day(0)));
    assert!(half.exists());
    other.unlock().unwrap();
    project.check(&project.snapshot("s", day(0)));
    assert!(!half.exists());
    assert_eq!(project.packs(), 1);
}

#[test]
fn what_only_a_dropped_session_held_leaves_the_store() {
    let project = Project::new();
    project.write("a", "gone");
    let dropped = project.snapshot("old", day(0));
    // It lies in a pack from now on.
    assert!(project.packs_now());
    project.write("a", "gone too");
    let dropped_too = project.snapshot("old", day(1));
    project.write("a", "kept");
    let kept = project.snapshot("new", day(40));
    let tidied = project.tidy(30, day(40));
    let expected = Tidied {
        dropped_sessions: 1,
        packed: true,
    };
    assert_eq!(tidied, Ok(expected));
    assert!(!project.has(&dropped) && !project.has(&dropped_too));
    project.check(&kept);
}

#[test]
fn what_the_next_snapshot_counts_on_outlives_a_packing() {
    let project = Project::new();
    project.write("a", "1");
    project.write("b", "2");
    project.snapshot("old", day(0));
    // No session holds these files afterwards, but the index still does.
    assert_eq!(project.dropped(1, day(9)), 1);
    project.check(&project.snapshot("new", day(9)));
}

#[test]
fn a_packing_that_was_killed_is_done_again_and_its_half_written_files_go() {
    let project = Project::new();
    project.write("a", "gone");
    let dropped = project.snapshot("old", day(0));
    project.write("a", "kept");
    let kept = project.snapshot("new", day(40));
    let packs = project.store().join("objects/pack");
    // What is no file leaves something to look for at the last step.
    fs::create_dir_all(project.store().join("objects/00/no-object")).unwrap();
    for step in ["pack-objects", "show-index", "repack", "rev-list"] {
        assert!(
            project
                .tidy_with(project.git_failing_at(step), 30, day(40))
                .is_err()
        );
        project.check(&kept);
    }
    for left in ["tmp_pack_AbCdEf", ".tmp-7-pack-1.idx", "pack-1.pack"] {
        fs::write(packs.join(left), "half").unwrap();
    }
    // The session was dropped before, and its files are still removed.
    let tidied = project.tidy(30, day(40)).unwrap();
    assert_eq!((tidied.dropped_sessions, tidied.packed), (0, true));
    assert!(!project.has(&dropped));
    project.check(&kept);
    assert!(!packs.join("tmp_pack_AbCdEf").exists());
    assert!(!packs.join(".tmp-7-pack-1.idx").exists());
    assert_eq!(project.packs(), 1);
    assert!(!project.packs_now());
}

/// Writes a program from a process of its own. Another test starting a process at the same
/// moment would keep a file written here open, and an open program cannot be started.
fn write_program(at: &Path, script: &str) {
    let mut writes = Command::new("/bin/sh");
    writes.args(["-c", "printf %s \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh"]);
    let written = writes.arg(script).arg(at).status();
    assert!(written.expect("the shell starts").success());
}

/// Git moves the files of a snapshot into these folders, and loses one whose folder goes away
/// meanwhile.
#[test]
fn packing_beside_snapshots_leaves_the_folders_of_the_files_it_removes() {
    let project = Project::new();
    project.write("a", "1");
    let snapshot = project.snapshot("live", day(0));
    let folder = loose(&project, &snapshot).parent().unwrap().to_owned();
    assert!(folder.is_dir());

    assert!(project.packs_now());
    assert!(
        project
            .objects()
            .iter()
            .all(|file| file.parent().unwrap().ends_with("pack"))
    );
    assert!(folder.is_dir());
    project.check(&snapshot);
}

#[test]
fn a_loose_file_that_cannot_be_removed_does_not_stop_the_tidying() {
    let project = Project::new();
    project.write("a", "1");
    let snapshot = project.snapshot("live", day(0));
    assert!(project.packs_now());
    // Nobody can remove a folder as a file, not even root.
    let stays = loose(&project, &snapshot);
    fs::create_dir_all(&stays).unwrap();
    project.write("a", "2");
    let dropped = project.snapshot("old", day(0));
    project.write("a", "3");
    let kept = project.snapshot("live", day(40));

    assert_eq!(project.dropped(30, day(40)), 1);

    assert!(!project.has(&dropped));
    fs::remove_dir(stays).unwrap();
    project.check(&snapshot);
    project.check(&kept);
}

/// A power cut can leave a file empty that git had just written.
#[test]
fn a_damaged_loose_file_that_nothing_holds_goes_and_does_not_stop_the_tidying() {
    let project = Project::new();
    project.write("a", "1");
    let kept = project.snapshot("live", day(0));
    let [empty, half, stays] = ["0", "1", "2"].map(|digit| loose(&project, &digit.repeat(40)));
    let unfinished = empty.with_file_name("tmp_obj_AbCdEf");
    for (file, text) in [(&empty, ""), (&half, "half"), (&unfinished, "half")] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    // Nobody can remove a folder as a file, not even root.
    fs::create_dir_all(&stays).unwrap();

    // Not every version of git stops at a damaged file. This one does.
    assert!(
        project
            .tidy_with(project.git_failing_at("prune "), 30, day(0))
            .unwrap()
            .packed
    );

    assert!(![empty, half, unfinished].iter().any(|file| file.exists()));
    // Git's own check stops at the folder.
    fs::remove_dir(stays).unwrap();
    project.check(&kept);
    assert!(!project.packs_now());
}

#[test]
fn a_damaged_loose_file_goes_when_only_what_is_new_is_packed() {
    let project = Project::new();
    project.write("a", "1");
    let kept = project.snapshot("live", day(0));
    assert!(project.packs_now());
    let [empty, half] = ["0", "1"].map(|digit| loose(&project, &digit.repeat(40)));
    let unfinished = empty.with_file_name("tmp_obj_AbCdEf");
    for (file, text) in [(&empty, ""), (&half, "half"), (&unfinished, "half")] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    project.write("a", "2");
    let next = project.snapshot("live", day(0));
    project.note_new_files();
    // Packing everything would take a second git with this argument.
    let git = project.git_failing_at("pack-objects --quiet --non-empty --delta-base-offset --all");
    assert!(project.tidy_with(git, 1000, day(0)).unwrap().packed);
    assert!(![empty, half, unfinished].iter().any(|file| file.exists()));
    project.check(&kept);
    project.check(&next);
}

#[test]
fn files_that_no_joining_took_are_still_compared_with_each_other() {
    let project = Project::new();
    project.write_many();
    let id = project.snapshot("s", day(0));
    let size = project.size();
    // A git that cannot take the new packs alone.
    let git = project
        .git_failing_at("pack-objects --quiet --non-empty --delta-base-offset --stdin-packs");
    assert!(project.tidy_with(git, 1000, day(0)).unwrap().packed);
    assert!(project.size() < size / 2, "{size} and {}", project.size());
    project.check(&id);
}

#[test]
fn a_full_disk_ends_a_tidying_before_it_packs_everything() {
    let project = Project::new();
    project.write("a", "1");
    let id = project.snapshot("s", day(0));
    let git = project.root.join("git");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *--stdin-packs*) echo 'No space left on device' >&2; exit 128;; esac\nexec '{}' \"$@\"\n",
        project.git.display()
    );
    write_program(&git, &script);
    let tidied = project.tidy_with(git, 1000, day(0));
    assert_eq!(tidied, Err(CheckpointFailure::DiskFull));
    assert_eq!(project.packs(), 0);
    project.check(&id);
    assert!(project.packs_now());
}

/// Git can report success for a pack it did not write, as on a full disk.
#[test]
fn a_loose_file_that_a_snapshot_or_the_index_holds_stays_when_no_pack_has_it() {
    let project = Project::new();
    project.write("a", "1");
    let dropped = project.snapshot("old", day(0));
    project.write("a", "2");
    let kept = project.snapshot("live", day(40));
    let git = project.root.join("git-packs-nothing");
    let packs_nothing = |days| project.tidy_with(git.clone(), 30, day(days)).unwrap();
    let real = project.git.display();
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in pack-objects|repack) exit 0;; esac\nexec '{real}' \"$@\"\n"
    );
    write_program(&git, &script);

    assert!(packs_nothing(40).packed);
    assert!(!project.has(&dropped));
    project.check(&kept);

    // No session holds the files of the last snapshot now, and the next one counts on them.
    assert_eq!(packs_nothing(80).dropped_sessions, 1);
    assert!(!project.has(&kept));
    project.check(&project.snapshot("new", day(80)));
    assert_eq!(project.packs(), 0);
}

#[test]
fn packs_that_come_while_new_ones_are_joined_are_joined_next() {
    let project = Project::new();
    project.write_many();
    let first = project.snapshot("s", day(0));
    // A git that takes a snapshot of many files once it has written the pack.
    let git = project.root.join("git");
    let later = project.root.join("later");
    let script = format!(
        "#!/bin/sh\n'{}' \"$@\" || exit\ncase \"$*\" in *--stdin-packs*) cp '{}'/* \"$GIT_DIR/objects/pack/\";; esac\n",
        project.git.display(),
        later.display()
    );
    write_program(&git, &script);
    fs::create_dir(&later).unwrap();
    let other = Project::new();
    for number in 0..1_100 {
        other.write(&format!("other-{number}"), &format!("other {number}"));
    }
    other.snapshot("s", day(0));
    for file in other.objects() {
        if file.parent().unwrap().ends_with("pack") {
            fs::copy(&file, later.join(file.file_name().unwrap())).unwrap();
        }
    }
    assert!(project.tidy_with(git, 1000, day(0)).unwrap().packed);
    assert_eq!(project.packs(), 2);
    assert!(project.packs_now());
    assert!(!project.packs_now());
    project.check(&first);
}

#[test]
fn a_snapshot_taken_while_the_store_is_packed_keeps_its_files() {
    let project = Project::new();
    project.write("a", "back");
    project.snapshot("old", day(0));
    assert!(project.packs_now());
    project.write("a", "new");
    project.snapshot("live", day(40));

    // A git that says it has written the pack, and waits for the test before it ends.
    let [packed, go_on] = ["packed", "go-on"].map(|name| project.root.join(name));
    let made = Command::new("mkfifo").args([&packed, &go_on]).status();
    assert!(made.unwrap().success());
    let git = project.root.join("git");
    let script = format!(
        "#!/bin/sh\n'{}' \"$@\" || exit\ncase \"$*\" in pack-objects*--all*) echo > '{}'; cat '{}' >&2;; esac\n",
        project.git.display(),
        packed.display(),
        go_on.display()
    );
    write_program(&git, &script);
    let (sender, receiver) = mpsc::channel();
    let snapshot = thread::scope(|scope| {
        let tidying = scope.spawn(|| project.tidy_with(git, 30, day(40)));
        thread::spawn(move || sender.send(fs::read(packed)));
        let written = receiver.recv_timeout(Duration::from_secs(3));
        written.expect("the store is packed").unwrap();
        // Its contents lie in the pack that is about to go, so nothing is written for them.
        project.write("a", "back");
        let snapshot = project.snapshot("live", day(40));
        fs::write(go_on, "").unwrap();
        assert_eq!(tidying.join().unwrap().unwrap().dropped_sessions, 1);
        snapshot
    });
    project.check(&snapshot);
    // The large pack was kept as it was, so only what came after it was written under the lock.
    assert_eq!(project.packs(), 2);
}

#[test]
fn a_store_that_another_session_tidies_is_left_to_it() {
    let project = Project::new();
    project.write("a", "1");
    project.snapshot("s", day(0));
    let other = File::create(project.store().join("tidying.lock")).unwrap();
    other.lock().unwrap();
    assert_eq!(project.tidy(1, day(9)), Ok(Tidied::default()));
    assert_eq!(project.packs(), 0);
    other.unlock().unwrap();
    assert_eq!(project.dropped(1, day(9)), 1);
}

#[test]
fn a_summary_counts_the_snapshots_files_and_names_what_it_leaves_out() {
    let project = Project::new();
    project.write(".gitignore", "/build/\n");
    fs::create_dir_all(project.root.join("work/build")).expect("the workspace is writable");
    project.write("build/output", "made");
    fs::create_dir_all(project.root.join("work/src")).expect("the workspace is writable");
    project.write("src/first line\nsecond line", "one file whatever its name");
    project.write("notes", "text");
    let first = project.snapshot("s1", day(3));
    project.write("more", "text");
    let second = project.snapshot("s2", day(5));

    let summary = project.summary(&first)["Ok"].take();
    assert_eq!(summary["files"], 3);
    assert_eq!(
        summary["left_out"],
        json!([{"path": "build", "reason": "ignored_folder"}])
    );
    assert_eq!(summary["unnamed"], 0);
    assert_eq!(project.summary(&second)["Ok"]["files"], 4);
}

#[test]
fn a_summary_tells_the_size_of_the_store_and_the_time_of_its_oldest_snapshot() {
    let project = Project::new();
    project.write("notes", "text");
    project.snapshot("s1", day(3));
    project.write("notes", "changed");
    project.snapshot("s1", day(4));
    let newest = project.snapshot("s2", day(5));

    let before = project.summary(&newest)["Ok"].take();
    assert_eq!(before["oldest_second"], day(3).as_second());
    let padding = project.store().join("objects/padding");
    fs::write(padding, [0; 1000]).expect("the store is writable");
    let after = project.summary(&newest)["Ok"].take();
    let bytes = |summary: &Value| summary["bytes"].as_u64().expect("the size is a number");
    assert_eq!(bytes(&after), bytes(&before) + 1000);
}

#[test]
fn damage_to_another_sessions_snapshot_takes_only_the_age_from_a_summary() {
    let project = Project::new();
    project.write("notes", "text");
    let damaged = project.snapshot("s1", day(3));
    let newest = project.snapshot("s2", day(5));
    let (folder, name) = damaged.split_at(2);
    let damaged = project.store().join("objects").join(folder).join(name);
    fs::remove_file(&damaged).expect("the store is writable");
    fs::write(&damaged, "not an object").expect("the store is writable");

    let summary = project.summary(&newest)["Ok"].take();
    assert_eq!(summary["files"], 1);
    assert_eq!(summary["oldest_second"], Value::Null);
}

#[test]
fn a_summary_from_a_snapshot_that_is_gone_is_empty() {
    let project = Project::new();
    project.write("notes", "text");
    project.snapshot("s1", day(3));

    assert_eq!(project.summary(&"1".repeat(40)), json!({"Ok": null}));
    let refused = project.summary("--all");
    assert_eq!(
        refused["Err"]["problem"],
        "a snapshot to look at has no usable id"
    );
}

#[test]
fn the_files_of_a_snapshot_are_those_it_holds_whatever_the_workspace_has_now() {
    let project = Project::new();
    project.write(".gitignore", "/build/\n");
    fs::create_dir_all(project.root.join("work/build")).expect("the workspace is writable");
    project.write("build/output", "made");
    fs::create_dir_all(project.root.join("work/src")).expect("the workspace is writable");
    project.write("src/zwei\nZeilen, größer", "one file whatever its name");
    let first = project.snapshot("s1", day(3));
    project.write("later", "text");

    let files = project.files(&first);
    assert_eq!(
        files,
        json!({"Ok": [".gitignore", "src/zwei\nZeilen, größer"]})
    );
    assert!(project.files(&"1".repeat(40)).get("Err").is_some());
    let refused = project.files("--all");
    assert_eq!(
        refused["Err"]["problem"],
        "a snapshot to look at has no usable id"
    );
}
