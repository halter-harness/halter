//! Tests of the watch over a workspace: that it tells of each change, whoever made it, and says
//! what it cannot tell of.
#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::clock::{ManualClock, SystemClock};
use halter_core::workspace_path::WorkspacePath;
use halter_core::workspace_watch::{Changes, REPORT_LIMIT, WatchFailure, WorkspaceWatch};
use jiff::Timestamp;
use nix::fcntl::{AT_FDCWD, OFlag, openat};
use nix::sys::stat::{Mode, mkdirat};

/// A made-up workspace and the folder for its markers, removed when the test ends.
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn new() -> Workspace {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "watch-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let workspace = Workspace { root };
        fs::create_dir_all(workspace.at("")).expect("the scratch folder is writable");
        fs::create_dir(workspace.markers()).expect("the scratch folder is writable");
        workspace
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join("work").join(path)
    }

    fn markers(&self) -> PathBuf {
        self.root.join("markers")
    }

    fn make_folder(&self, path: &str) {
        fs::create_dir_all(self.at(path)).expect("the folder can be made");
    }

    fn write(&self, path: &str, contents: &str) {
        fs::write(self.at(path), contents).expect("the file can be written");
    }

    fn rename(&self, from: &str, to: &str) {
        fs::rename(self.at(from), self.at(to)).expect("the path can be moved");
    }

    fn set_mode(&self, path: &str, mode: u32) {
        let mode = Permissions::from_mode(mode);
        fs::set_permissions(self.at(path), mode).expect("the path is there");
    }

    async fn watch(&self) -> WorkspaceWatch {
        let watch = WorkspaceWatch::start(&self.at(""), &self.markers());
        let watch = watch.expect("the workspace can be watched");
        watch.is_watching().await.expect("the watch goes on");
        watch
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn paths(paths: &[&str]) -> Vec<WorkspacePath> {
    let paths = paths
        .iter()
        .map(|path| WorkspacePath::new(*path).expect("a path in the workspace"));
    paths.collect()
}

/// What `watch` tells of. The clock only ends a test in which the system tells of nothing.
async fn told(watch: &WorkspaceWatch) -> Changes {
    watch
        .changes(&SystemClock)
        .await
        .expect("the watch goes on")
}

/// Asserts that `watch` tells that `changed` changed, and of nothing else.
async fn assert_told(watch: &WorkspaceWatch, changed: &[&str]) {
    let expected = Changes {
        changed: paths(changed),
        ..Changes::default()
    };
    assert_eq!(told(watch).await, expected);
}

#[tokio::test]
async fn each_kind_of_change_to_a_file_is_told_once() {
    let workspace = Workspace::new();
    workspace.make_folder("src/deep");
    workspace.write("src/deep/main.txt", "one");
    let watch = workspace.watch().await;
    assert_told(&watch, &[]).await;

    workspace.write("src/deep/main.txt", "two");
    assert_told(&watch, &["src/deep/main.txt"]).await;
    assert_told(&watch, &[]).await;

    workspace.write("new.txt", "");
    assert_told(&watch, &["new.txt"]).await;

    workspace.set_mode("new.txt", 0o700);
    assert_told(&watch, &["new.txt"]).await;

    workspace.rename("new.txt", "src/old.txt");
    assert_told(&watch, &["new.txt", "src/old.txt"]).await;

    fs::remove_file(workspace.at("src/old.txt")).unwrap();
    assert_told(&watch, &["src/old.txt"]).await;

    symlink("nowhere", workspace.at("link")).unwrap();
    assert_told(&watch, &["link"]).await;
}

#[tokio::test]
async fn a_change_in_a_file_that_stays_open_is_told() {
    let workspace = Workspace::new();
    let mut file = File::create(workspace.at("log.txt")).unwrap();
    let watch = workspace.watch().await;

    std::io::Write::write_all(&mut file, b"a line").unwrap();

    assert_told(&watch, &["log.txt"]).await;
}

#[tokio::test]
async fn a_change_in_a_file_that_was_removed_is_not_told() {
    let workspace = Workspace::new();
    let mut file = File::create(workspace.at("log.txt")).unwrap();
    let watch = workspace.watch().await;
    fs::remove_file(workspace.at("log.txt")).unwrap();
    assert_told(&watch, &["log.txt"]).await;

    std::io::Write::write_all(&mut file, b"a line").unwrap();

    assert_told(&watch, &[]).await;
}

#[tokio::test]
async fn a_new_folder_is_watched_with_all_that_it_already_holds() {
    let workspace = Workspace::new();
    let watch = workspace.watch().await;

    workspace.make_folder("a/b/c");
    let changes = told(&watch).await;
    assert!(changes.changed.contains(&paths(&["a"])[0]), "{changes:?}");
    // What was told of the folders below it depends on which of them came before the watch.
    told(&watch).await;

    workspace.write("a/b/c/file.txt", "");
    assert_told(&watch, &["a/b/c/file.txt"]).await;
}

#[tokio::test]
async fn a_moved_folder_goes_on_under_its_new_name() {
    let workspace = Workspace::new();
    workspace.make_folder("a/b");
    workspace.make_folder("a-b");
    let watch = workspace.watch().await;

    workspace.rename("a", "z");
    assert_told(&watch, &["a", "z"]).await;

    workspace.write("z/b/file.txt", "");
    assert_told(&watch, &["z/b/file.txt"]).await;
    workspace.write("a-b/file.txt", "");
    assert_told(&watch, &["a-b/file.txt"]).await;

    fs::rename(workspace.at("z"), workspace.root.join("outside")).unwrap();
    assert_told(&watch, &["z"]).await;
    fs::write(workspace.root.join("outside/b/file.txt"), "more").unwrap();
    assert_told(&watch, &[]).await;
}

#[tokio::test]
async fn new_permissions_of_a_folder_are_told_apart_from_changes_in_it() {
    let workspace = Workspace::new();
    workspace.make_folder("src");
    let watch = workspace.watch().await;

    workspace.set_mode("src", 0o700);

    let expected = Changes {
        permissions: paths(&["src"]),
        ..Changes::default()
    };
    assert_eq!(told(&watch).await, expected);
}

#[tokio::test]
async fn a_folder_that_becomes_readable_is_watched_from_then_on() {
    let workspace = Workspace::new();
    workspace.make_folder("closed/inner");
    workspace.set_mode("closed", 0o000);
    if fs::read_dir(workspace.at("closed")).is_ok() {
        // This user reads every folder, so none is closed to them.
        return;
    }
    let watch = workspace.watch().await;
    assert_eq!(watch.not_watched(), []);

    workspace.set_mode("closed", 0o755);
    assert_told(&watch, &["closed"]).await;

    workspace.write("closed/inner/file.txt", "");
    assert_told(&watch, &["closed/inner/file.txt"]).await;
}

#[tokio::test]
async fn only_what_lies_directly_in_a_git_folder_is_told() {
    let workspace = Workspace::new();
    workspace.make_folder(".git/objects/aa");
    workspace.make_folder("part/.git/objects");
    let watch = workspace.watch().await;

    workspace.write(".git/objects/aa/bb", "");
    workspace.write("part/.git/objects/cc", "");
    assert_told(&watch, &[]).await;

    workspace.write("part/.git/HEAD", "");
    assert_told(&watch, &["part/.git/HEAD"]).await;
}

#[tokio::test]
async fn a_folder_of_a_new_git_folder_is_not_watched() {
    let workspace = Workspace::new();
    let watch = workspace.watch().await;
    workspace.make_folder(".git");
    told(&watch).await;

    workspace.make_folder(".git/objects");
    assert_told(&watch, &[".git/objects"]).await;
    workspace.write(".git/objects/aa", "");
    assert_told(&watch, &[]).await;

    workspace.set_mode(".git/objects", 0o700);
    assert_told(&watch, &[".git/objects"]).await;
    workspace.write(".git/objects/bb", "");
    assert_told(&watch, &[]).await;
}

#[tokio::test]
async fn folders_in_one_that_could_only_be_listed_are_watched_once_it_opens() {
    let workspace = Workspace::new();
    workspace.make_folder("listed/inner/deep");
    workspace.make_folder("other");
    workspace.set_mode("listed", 0o444);
    if fs::metadata(workspace.at("listed/inner")).is_ok() {
        // This user may enter every folder, so none is closed to them.
        return;
    }
    let watch = workspace.watch().await;
    assert_eq!(watch.not_watched(), []);

    // It can have been open in between.
    workspace.set_mode("other", 0o700);
    workspace.set_mode("listed", 0o440);
    let expected = Changes {
        changed: paths(&["listed/inner"]),
        permissions: paths(&["listed", "other"]),
        ..Changes::default()
    };
    assert_eq!(told(&watch).await, expected);

    workspace.set_mode("listed", 0o755);
    let expected = Changes {
        changed: paths(&["listed/inner"]),
        permissions: paths(&["listed"]),
        ..Changes::default()
    };
    assert_eq!(told(&watch).await, expected);
    workspace.write("listed/inner/deep/file.txt", "");
    assert_told(&watch, &["listed/inner/deep/file.txt"]).await;
}

#[tokio::test]
async fn anything_can_have_changed_when_the_workspace_itself_opens_or_closes() {
    let workspace = Workspace::new();
    workspace.make_folder("src");
    workspace.set_mode("", 0o444);
    if fs::metadata(workspace.at("src")).is_ok() {
        // This user may enter every folder, so none is closed to them.
        return;
    }
    let watch = workspace.watch().await;
    let anything = Changes {
        lost_track: true,
        ..Changes::default()
    };

    workspace.set_mode("", 0o755);
    assert_eq!(told(&watch).await, anything);
    workspace.write("src/file.txt", "");
    assert_told(&watch, &["src/file.txt"]).await;

    workspace.set_mode("", 0o700);
    assert_told(&watch, &[]).await;

    workspace.set_mode("", 0o444);
    assert_eq!(told(&watch).await, anything);
    workspace.set_mode("", 0o755);
}

#[tokio::test]
async fn a_link_to_a_folder_is_not_followed() {
    let workspace = Workspace::new();
    fs::create_dir(workspace.root.join("outside")).unwrap();
    symlink("../outside", workspace.at("before")).unwrap();
    let watch = workspace.watch().await;
    symlink("../outside", workspace.at("after")).unwrap();
    assert_told(&watch, &["after"]).await;

    fs::write(workspace.root.join("outside/file.txt"), "").unwrap();

    assert_told(&watch, &[]).await;
    assert_eq!(watch.not_watched(), []);
}

/// Makes `count` folders, one in the other, below `top`. Their path gets too long to be used.
fn nest_folders(top: &Path, name: &str, count: usize) {
    let mut folder =
        openat(AT_FDCWD, top, OFlag::O_DIRECTORY, Mode::empty()).expect("the folder is there");
    for _ in 0..count {
        mkdirat(&folder, name, Mode::S_IRWXU).expect("the folder can be made");
        folder =
            openat(&folder, name, OFlag::O_DIRECTORY, Mode::empty()).expect("it was just made");
    }
}

#[tokio::test]
async fn a_folder_that_cannot_be_watched_is_named_until_it_is_gone() {
    let workspace = Workspace::new();
    workspace.make_folder("top/other");
    let name = "n".repeat(250);
    nest_folders(&workspace.at("top"), &name, 20);
    let watch = workspace.watch().await;

    let not_watched = watch.not_watched();
    assert_eq!(not_watched.len(), 1, "{not_watched:?}");
    assert!(not_watched[0].is_in(&paths(&["top"])[0]));
    assert_eq!(not_watched[0].as_path().file_name().unwrap(), name.as_str());
    workspace.write("top/other/file.txt", "");
    assert_told(&watch, &["top/other/file.txt"]).await;

    fs::remove_dir_all(workspace.at("top")).unwrap();
    told(&watch).await;
    assert_eq!(watch.not_watched(), []);
}

#[tokio::test]
async fn a_workspace_that_is_gone_ends_the_watch() {
    let workspace = Workspace::new();
    let watch = workspace.watch().await;

    workspace.rename("", "../elsewhere");

    assert_ended(&watch).await;
}

/// Asserts that `watch` has ended because the workspace is gone, and stays so.
async fn assert_ended(watch: &WorkspaceWatch) {
    for _ in 0..2 {
        let failure = watch
            .changes(&SystemClock)
            .await
            .expect_err("the workspace is gone");
        let WatchFailure::Failed { problem } = failure else {
            panic!("{failure:?}");
        };
        assert_eq!(problem, "the workspace was moved, removed or unmounted");
    }
}

#[tokio::test]
async fn a_workspace_that_is_replaced_while_a_program_is_in_it_ends_the_watch() {
    let workspace = Workspace::new();
    let watch = workspace.watch().await;
    // As a program would whose current folder it is. Linux tells of its end only after that.
    let _in_use = File::open(workspace.at("")).unwrap();

    fs::remove_dir(workspace.at("")).unwrap();
    fs::create_dir(workspace.at("")).unwrap();

    assert_ended(&watch).await;
}

#[tokio::test]
async fn a_workspace_below_a_folder_that_is_moved_ends_the_watch() {
    let workspace = Workspace::new();
    workspace.make_folder("part/work");
    let watch = WorkspaceWatch::start(&workspace.at("part/work"), &workspace.markers()).unwrap();
    watch.is_watching().await.unwrap();

    workspace.rename("part", "moved");
    let failed = watch.changes(&SystemClock).await;
    assert!(matches!(failed, Err(WatchFailure::Failed { .. })));

    // What was made meanwhile may not be watched, so it does not go on.
    workspace.rename("moved", "part");
    assert_ended(&watch).await;
}

#[tokio::test]
async fn a_workspace_that_was_away_for_a_moment_does_not_go_on_as_before() {
    let workspace = Workspace::new();
    let watch = workspace.watch().await;

    let elsewhere = workspace.root.join("elsewhere");
    fs::rename(workspace.at(""), &elsewhere).unwrap();
    fs::rename(&elsewhere, workspace.at("")).unwrap();

    let told = watch.changes(&SystemClock).await;
    let is_noticed = told.as_ref().map_or(true, |changes| changes.lost_track);
    assert!(is_noticed, "{told:?}");
}

#[tokio::test]
async fn a_workspace_that_is_no_folder_is_not_watched() {
    let workspace = Workspace::new();
    workspace.make_folder("src");
    workspace.write("file.txt", "");
    symlink("src", workspace.at("link")).unwrap();
    for name in ["missing", "file.txt", "link"] {
        let watch = WorkspaceWatch::start(&workspace.at(name), &workspace.markers());
        assert!(matches!(watch, Err(WatchFailure::Failed { .. })), "{name}");
    }
}

#[tokio::test]
async fn changes_that_could_not_be_asked_for_are_told_the_next_time() {
    let workspace = Workspace::new();
    let watch = workspace.watch().await;
    workspace.write("file.txt", "");
    // The markers now go to a folder that nobody watches.
    let aside = workspace.root.join("aside");
    fs::rename(workspace.markers(), &aside).unwrap();
    fs::create_dir(workspace.markers()).unwrap();

    let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
    let (failed, ()) = tokio::join!(
        watch.changes(&clock),
        clock.advance_through_sleep(REPORT_LIMIT)
    );
    assert_eq!(failed, Err(WatchFailure::NothingReported));
    assert_eq!(fs::read_dir(workspace.markers()).unwrap().count(), 0);

    fs::remove_dir(workspace.markers()).unwrap();
    fs::rename(&aside, workspace.markers()).unwrap();
    assert_told(&watch, &["file.txt"]).await;
    assert_eq!(fs::read_dir(workspace.markers()).unwrap().count(), 0);
}

/// Numbers that look random and are the same for the same seed.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let limit = u64::try_from(limit).expect("a small number");
        usize::try_from(self.0 % limit).expect("a small number")
    }

    /// A path of one to three short names.
    fn path(&mut self) -> String {
        let names: Vec<&str> = (0..=self.below(3))
            .map(|_| ["a", "b", "a-b", "c"][self.below(4)])
            .collect();
        names.join("/")
    }
}

/// Does something to the workspace. Most of it fails now and then, which changes nothing.
fn change_something(workspace: &Workspace, numbers: &mut Numbers) -> String {
    let path = numbers.path();
    let place = workspace.at(&path);
    match numbers.below(7) {
        0 | 1 => format!("make folder {path}: {:?}", fs::create_dir_all(place)),
        2 | 3 => {
            let contents = "x".repeat(numbers.below(1000));
            format!("write {path}: {:?}", fs::write(place, contents))
        }
        4 => {
            let to = numbers.path();
            let done = fs::rename(place, workspace.at(&to));
            format!("rename {path} to {to}: {done:?}")
        }
        5 => format!("remove file {path}: {:?}", fs::remove_file(place)),
        _ => format!("remove all {path}: {:?}", fs::remove_dir_all(place)),
    }
}

/// What tells one state of a file or folder from the next: its number, size and time of change.
type State = (u64, u64, i64, i64);

/// Each file and folder below `folder`.
fn all_below(folder: &Path, name: &str, found: &mut BTreeMap<WorkspacePath, State>) {
    for entry in fs::read_dir(folder).expect("the folder is there") {
        let entry = entry.expect("the folder can be read");
        let name = format!("{name}{}", entry.file_name().display());
        let about = entry.metadata().expect("nobody changes it now");
        let state = if about.is_dir() {
            all_below(&entry.path(), &format!("{name}/"), found);
            // A folder's time changes with what is in it, and that is told by itself.
            (about.ino(), 0, 0, 0)
        } else {
            (about.ino(), about.len(), about.ctime(), about.ctime_nsec())
        };
        found.insert(
            WorkspacePath::new(name).expect("a path in the workspace"),
            state,
        );
    }
}

#[tokio::test]
async fn whatever_differs_after_random_changes_was_told() {
    let mut numbers = Numbers(7);
    let workspace = Workspace::new();
    let watch = workspace.watch().await;
    let mut before = BTreeMap::new();
    for round in 0..300 {
        let done: Vec<String> = (0..=numbers.below(12))
            .map(|_| change_something(&workspace, &mut numbers))
            .collect();

        let changes = told(&watch).await;

        assert!(!changes.lost_track);
        let mut after = BTreeMap::new();
        all_below(&workspace.at(""), "", &mut after);
        let gone_or_other = before
            .iter()
            .filter(|(path, was)| after.get(path) != Some(was));
        let new = after.iter().filter(|(path, _)| !before.contains_key(path));
        for (path, _) in gone_or_other.chain(new) {
            assert!(
                changes.changed.iter().any(|told| path.is_in(told)),
                "round {round}, {path} is not in {changes:?} after {done:#?}"
            );
        }
        before = after;
    }
}
