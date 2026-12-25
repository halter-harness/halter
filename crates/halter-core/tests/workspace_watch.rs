//! Tests of the watch over a workspace: that it tells of each change, whoever made it, and says
//! what it cannot tell of.

#[cfg(target_os = "linux")]
#[path = "workspace_watch/linux.rs"]
mod linux;

use std::collections::BTreeMap;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::clock::SystemClock;
use halter_core::workspace_path::WorkspacePath;
use halter_core::workspace_watch::{Changes, WatchFailure, WorkspaceWatch};

/// A made-up workspace and the folder for its markers, removed when the test ends.
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn new() -> Workspace {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        #[cfg(target_os = "macos")]
        allow_many_watches();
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

    /// A watch that has told of all that was done before. macOS can tell of that at the start.
    async fn watch(&self) -> WorkspaceWatch {
        let watch = WorkspaceWatch::start(&self.at(""), &self.markers());
        let watch = watch.expect("the workspace can be watched");
        watch.is_watching().await.expect("the watch goes on");
        told(&watch).await;
        watch
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// macOS allows a program fewer watches than there are tests here when it may open few files.
#[cfg(target_os = "macos")]
fn allow_many_watches() {
    use nix::sys::resource::{Resource, getrlimit, setrlimit};
    let (soft, hard) = getrlimit(Resource::RLIMIT_NOFILE).expect("the limit can be read");
    let enough = hard.min(4096);
    if soft < enough {
        setrlimit(Resource::RLIMIT_NOFILE, enough, hard).expect("the limit can be raised");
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
async fn each_reader_is_told_of_every_change_whatever_others_were_told() {
    let workspace = Workspace::new();
    workspace.make_folder("folder");
    let watch = workspace.watch().await;
    let reader = watch.reader();
    let read = async |reader| {
        let changes = watch.changes_for(reader, &SystemClock).await;
        changes.expect("the watch goes on").changed
    };
    workspace.write("folder/one", "1");
    assert_told(&watch, &["folder/one"]).await;
    let late = watch.reader();
    workspace.write("two", "2");

    assert_eq!(read(&reader).await, paths(&["folder/one", "two"]));
    assert_eq!(read(&reader).await, []);
    assert_eq!(read(&late).await, paths(&["two"]));
    assert_told(&watch, &["two"]).await;

    workspace.set_mode("folder", 0o700);
    let changes = watch.changes_for(&reader, &SystemClock).await;
    let permissions = changes.expect("the watch goes on").permissions;
    assert_eq!(permissions, paths(&["folder"]));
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

    for _ in 0..2 {
        std::io::Write::write_all(&mut file, b"a line").unwrap();
        assert_told(&watch, &["log.txt"]).await;
    }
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
async fn new_permissions_of_a_folder_are_told() {
    let workspace = Workspace::new();
    workspace.make_folder("src");
    let watch = workspace.watch().await;

    workspace.set_mode("src", 0o700);

    assert_eq!(told(&watch).await.permissions, paths(&["src"]));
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
    let changes = told(&watch).await;
    let mut told_of = [changes.changed, changes.permissions].concat();
    // macOS tells of a folder that is this new in both.
    told_of.dedup();
    assert_eq!(told_of, paths(&["closed"]));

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

/// How often the test below looks, and how many changes there are before a look at most. On macOS
/// each look starts a program, so there are fewer of them for as many changes.
const LOOKS: (usize, usize) = if cfg!(target_os = "macos") {
    (40, 96)
} else {
    (300, 12)
};

#[tokio::test]
async fn whatever_differs_after_random_changes_was_told() {
    let mut numbers = Numbers(7);
    let workspace = Workspace::new();
    let watch = workspace.watch().await;
    let mut before = BTreeMap::new();
    let (looks, most_changes) = LOOKS;
    for round in 0..looks {
        let done: Vec<String> = (0..=numbers.below(most_changes))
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

#[tokio::test]
async fn two_folders_that_trade_places_are_told_of_and_watched_on() {
    let workspace = Workspace::new();
    workspace.make_folder("one/deep");
    workspace.make_folder("other/below");
    let watch = workspace.watch().await;
    let folder = File::open(workspace.at("")).unwrap();
    rustix::fs::renameat_with(
        &folder,
        "one",
        &folder,
        "other",
        rustix::fs::RenameFlags::EXCHANGE,
    )
    .unwrap();
    let tells_of = async |expected: &[&str]| {
        let changed = told(&watch).await.changed;
        let are_told = paths(expected).iter().all(|path| changed.contains(path));
        assert!(are_told, "{changed:?}");
    };
    tells_of(&["one", "other"]).await;
    workspace.write("other/deep/file", "new");
    workspace.write("one/below/file", "new");
    tells_of(&["one/below/file", "other/deep/file"]).await;
}
