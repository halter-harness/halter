//! Tests of a snapshot: what it holds, what it leaves out and says so, and that an unchanged
//! workspace gives the same one.

#[path = "snapshot/changed_files.rs"]
mod changed_files;
#[path = "snapshot/killed.rs"]
mod killed;
#[path = "snapshot/workspace_copy.rs"]
mod workspace_copy;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, FileTimes};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::snapshot::{SnapshotProgress, take_snapshot};
use halter_core::checkpoint_store::snapshot_note::{LeftOutReason, SnapshotNote};
use halter_core::checkpoint_store::sorting::{Coverage, SnapshotLimits};
use halter_core::checkpoint_store::store_folder::{make_store_folder, prepare_store};
use halter_core::checkpoint_store::store_git::StoreGit;
use halter_core::checkpoint_store::workspace_git::WorkspaceGit;
use halter_core::checkpoints::CheckpointFailure;
use halter_core::workspace_path::WorkspacePath;
use jiff::Timestamp;

const SESSION: &str = "session-1";

/// A made-up project with a store of its own, removed when the test ends.
struct Project {
    root: PathBuf,
    /// The workspace, in the root.
    work: PathBuf,
    coverage: Coverage,
    git: PathBuf,
}

impl Project {
    fn new() -> Project {
        Project::at("work")
    }

    /// A project whose workspace is the folder `inside` the scratch folder.
    fn at(inside: &str) -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        // The build's temporary folder lies in Halter's own repository, which these tests would
        // find around the workspace. Here a Mac puts a link on the way, so it is followed.
        let temporary = std::env::temp_dir().canonicalize();
        let temporary = temporary.expect("the system has a temporary folder");
        let root = temporary.join(format!(
            "halter-snapshot-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let project = Project {
            work: root.join(inside),
            root,
            coverage: Coverage {
                limits: SnapshotLimits::DEFAULT,
                hidden: Vec::new(),
            },
            git: find_git().expect("git is installed"),
        };
        fs::create_dir_all(&project.work).expect("the temporary folder is writable");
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

    fn on_work(&self) -> WorkspaceGit {
        WorkspaceGit::new(self.store_git(), self.work.clone()).expect("the ignore files are read")
    }

    fn write(&self, name: impl AsRef<OsStr>, contents: impl AsRef<[u8]>) {
        let file = self.work.join(name.as_ref());
        let folder = file.parent().expect("a file in the workspace has a parent");
        fs::create_dir_all(folder).expect("the workspace is writable");
        fs::write(file, contents).expect("the workspace is writable");
    }

    fn try_snapshot(&self, session: &str) -> Result<String, CheckpointFailure> {
        let now = Timestamp::UNIX_EPOCH;
        take_snapshot(&self.on_work(), session, &self.coverage, now, &mut |_| ())
    }

    fn snapshot(&self) -> String {
        self.try_snapshot(SESSION).expect("the snapshot is taken")
    }

    fn read(&self, arguments: &[&str]) -> Vec<u8> {
        let mut command = self.store_git().command().expect("the lock can be copied");
        let ended = command.args(arguments).output().expect("git starts");
        let said = String::from_utf8_lossy(&ended.stderr);
        assert!(ended.status.success(), "git {arguments:?}: {said}");
        ended.stdout
    }

    /// What the snapshot `id` holds: git's mode and the contents for each path.
    fn held(&self, id: &str) -> BTreeMap<Vec<u8>, (String, Vec<u8>)> {
        let listed = self.read(&["ls-tree", "-r", "-z", id]);
        let entries = listed
            .split(|&byte| byte == 0)
            .filter(|entry| !entry.is_empty());
        let (mut names, mut blobs) = (Vec::new(), Vec::new());
        for entry in entries {
            let tab = entry
                .iter()
                .position(|&byte| byte == b'\t')
                .expect("git puts a tab before the name");
            let about = String::from_utf8_lossy(&entry[..tab]).into_owned();
            let [mode, _, blob] = about
                .split(' ')
                .collect::<Vec<_>>()
                .try_into()
                .expect("git prints three words");
            names.push((entry[tab + 1..].to_vec(), mode.to_owned()));
            blobs.push(blob.to_owned());
        }
        let contents = self.contents_of(&blobs);
        let held = names.into_iter().zip(contents);
        held.map(|((name, mode), contents)| (name, (mode, contents)))
            .collect()
    }

    /// What each of `blobs` holds, read by one git, since starting one for each takes seconds.
    fn contents_of(&self, blobs: &[String]) -> Vec<Vec<u8>> {
        let mut command = self.store_git().command().expect("the lock can be copied");
        let mut git = command
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("git starts");
        let mut ids = git.stdin.take().expect("its input is a pipe");
        let mut answers = BufReader::new(git.stdout.take().expect("its output is a pipe"));
        let contents = blobs.iter().map(|blob| {
            writeln!(ids, "{blob}").expect("git reads the ids");
            let mut about = String::new();
            answers.read_line(&mut about).expect("git answers");
            let size = about.trim_end().rsplit(' ').next();
            let size = size.and_then(|size| size.parse().ok());
            let mut contents = vec![0; size.expect("the store has the contents")];
            answers.read_exact(&mut contents).expect("git answers");
            answers.read_exact(&mut [0]).expect("a line break follows");
            contents
        });
        let contents = contents.collect();
        drop(ids);
        assert!(git.wait().expect("git ends").success());
        contents
    }

    fn names(&self, id: &str) -> Vec<String> {
        let names = self.held(id).into_keys();
        names
            .map(|name| String::from_utf8_lossy(&name).into_owned())
            .collect()
    }

    fn note(&self, id: &str) -> SnapshotNote {
        let commit = String::from_utf8(self.read(&["cat-file", "commit", id]));
        let commit = commit.expect("a note is text");
        let (_, message) = commit.split_once("\n\n").expect("a commit has a message");
        serde_json::from_str(message).expect("the message is a note")
    }

    fn left_out(&self, id: &str) -> Vec<(String, LeftOutReason)> {
        let entries = self.note(id).left_out.into_iter();
        entries
            .map(|entry| (entry.path.to_string(), entry.reason))
            .collect()
    }

    /// Every file and link of the workspace, in the form [`Project::held`] gives.
    fn on_disk(&self) -> BTreeMap<Vec<u8>, (String, Vec<u8>)> {
        let mut found = BTreeMap::new();
        let mut folders = vec![self.work.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).expect("the workspace can be read") {
                let path = entry.expect("the workspace can be read").path();
                let about = path.symlink_metadata().expect("the file is there");
                let name = path
                    .strip_prefix(&self.work)
                    .expect("it lies in the workspace");
                let name = name.as_os_str().as_bytes().to_vec();
                if about.is_dir() {
                    folders.push(path);
                } else if about.is_symlink() {
                    let target = fs::read_link(&path).expect("the link can be read");
                    found.insert(
                        name,
                        ("120000".to_owned(), target.into_os_string().into_vec()),
                    );
                } else {
                    let can_execute = about.permissions().mode() & 0o100 != 0;
                    let mode = if can_execute { "100755" } else { "100644" };
                    let contents = fs::read(&path).expect("the file can be read");
                    found.insert(name, (mode.to_owned(), contents));
                }
            }
        }
        found
    }

    /// Git as the user runs it, in `folder`.
    fn users_git(&self, folder: &Path, arguments: &[&str]) {
        let ended = Command::new(&self.git)
            .args(arguments)
            .current_dir(folder)
            .env_clear()
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .envs(["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_NAME"), "Someone")))
            .envs(["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_EMAIL"), "s@example.com")))
            .output()
            .expect("git starts");
        let said = String::from_utf8_lossy(&ended.stderr);
        assert!(ended.status.success(), "git {arguments:?}: {said}");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // A folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn set_mode(file: PathBuf, mode: u32) {
    fs::set_permissions(file, fs::Permissions::from_mode(mode)).expect("the file is ours");
}

/// Makes the file `at` a program with this `script`. Another process writes it: the system starts no
/// program that is open for writing, and a child of a test beside this one can hold it open.
fn write_program(at: &Path, script: &str) {
    let mut write = Command::new("sh");
    write.args(["-c", r#"printf '%s' "$2" > "$1" && chmod 755 "$1""#, "sh"]);
    let written = write.arg(at).arg(script).status();
    assert!(written.expect("sh starts").success());
}

fn make_pipe(at: &Path) {
    let made = Command::new("mkfifo").arg(at).status();
    assert!(made.expect("mkfifo starts").success());
}

fn path(text: &str) -> WorkspacePath {
    WorkspacePath::new(text).expect("the made-up path is sound")
}

#[test]
fn a_snapshot_holds_what_the_workspace_holds_after_every_kind_of_change() {
    let project = Project::new();
    project.write("a.txt", "one\n");
    project.write("folder/b.txt", "two\n");
    project.write("folder/deep/c.txt", "three\n");
    project.write("moves.txt", "moved\n");
    project.write("becomes-folder", "a file\n");
    project.write("becomes-file/inside.txt", "in a folder\n");
    project.write("name with space", "");
    project.write("two\nlines", "x");
    project.write("-n", "a name like an option");
    project.write("run.sh", "#!/bin/sh\n");
    set_mode(project.work.join("run.sh"), 0o755);
    symlink("a.txt", project.work.join("link")).unwrap();
    symlink("/nowhere/at all", project.work.join("folder/broken")).unwrap();
    // A Mac's disk refuses this name.
    #[cfg(target_os = "linux")]
    project.write(OsStr::from_bytes(b"not-\xff-text"), "y");
    let first = project.snapshot();
    assert_eq!(project.held(&first), project.on_disk());
    assert_eq!(project.note(&first).left_out, []);

    let work = &project.work;
    project.write("a.txt", "changed\n");
    project.write("new.txt", "new\n");
    fs::rename(work.join("moves.txt"), work.join("folder/moved.txt")).unwrap();
    fs::remove_file(work.join("becomes-folder")).unwrap();
    project.write("becomes-folder/inside.txt", "now a folder\n");
    fs::remove_dir_all(work.join("becomes-file")).unwrap();
    project.write("becomes-file", "now a file\n");
    fs::remove_file(work.join("two\nlines")).unwrap();
    fs::remove_file(work.join("link")).unwrap();
    symlink("folder", work.join("link")).unwrap();
    set_mode(work.join("run.sh"), 0o644);
    let second = project.snapshot();
    assert_eq!(project.held(&second), project.on_disk());

    fs::remove_dir_all(work.join("folder")).unwrap();
    symlink("becomes-folder", work.join("folder")).unwrap();
    let third = project.snapshot();
    assert_eq!(project.held(&third), project.on_disk());
}

#[test]
fn an_unchanged_workspace_gives_the_same_snapshot_even_when_file_times_move() {
    let project = Project::new();
    project.write(".gitignore", "*.env\nout/\n");
    project.write("a.txt", "one");
    project.write("local.env", "KEY=1");
    project.write("out/built", "x");
    let first = project.snapshot();
    assert_eq!(project.snapshot(), first);

    let later = FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(5));
    for name in ["a.txt", "local.env"] {
        let file = File::options().write(true).open(project.work.join(name));
        file.unwrap().set_times(later).unwrap();
    }
    assert_eq!(project.snapshot(), first);
    project.write("a.txt", "two");
    assert_ne!(project.snapshot(), first);
}

#[test]
fn a_sessions_snapshots_form_one_chain_apart_from_other_sessions() {
    let project = Project::new();
    project.write("a.txt", "one");
    let first = project.snapshot();
    let others = project.try_snapshot("session-2").unwrap();
    project.write("a.txt", "two");
    let second = project.snapshot();
    let read = |what: &str| String::from_utf8(project.read(&["rev-parse", what])).unwrap();
    assert_eq!(read(&format!("{second}^")).trim(), first);
    assert_eq!(read("refs/sessions/session-1").trim(), second);
    assert_eq!(read("refs/sessions/session-2").trim(), others);
    let commit = String::from_utf8(project.read(&["cat-file", "commit", &others])).unwrap();
    assert!(!commit.contains("parent "), "{commit}");
    assert!(commit.contains("\nauthor Halter <> 0 +0000\n"), "{commit}");
}

#[test]
fn small_ignored_files_are_held_and_ignored_folders_are_listed() {
    let mut project = Project::new();
    project.coverage.limits.ignored_file_bytes = Some(10);
    project.write(".gitignore", "node_modules/\n*.env\n*.log\n");
    project.write("node_modules/x/index.js", "x");
    project.write("packages/a/node_modules/y.js", "y");
    project.write(".env", "KEY=1");
    // No rule names this folder, only what is in it.
    project.write("settings/local.env", "KEY=2");
    project.write("big.log", "more than ten bytes");
    let id = project.snapshot();
    assert_eq!(
        project.names(&id),
        [".env", ".gitignore", "settings/local.env"]
    );
    let left_out = project.left_out(&id);
    let names: Vec<&str> = left_out.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        ["big.log", "node_modules", "packages/a/node_modules"]
    );
    assert!(matches!(
        left_out[0].1,
        LeftOutReason::TooBig { bytes: 19, .. }
    ));
    assert_eq!(left_out[1].1, LeftOutReason::IgnoredFolder);

    project.coverage.limits.ignored_file_bytes = None;
    let id = project.snapshot();
    assert_eq!(project.names(&id), [".gitignore"]);
    assert_eq!(
        project.left_out(&id)[0],
        (".env".to_owned(), LeftOutReason::IgnoredFile)
    );
}

#[test]
fn what_no_snapshot_holds_is_listed_with_its_reason() {
    let mut project = Project::new();
    project.write("ten-bytes", "0123456789");
    project.write("nested/file.txt", "x");
    project.write("pipe", "still a file");
    project.coverage.limits.file_bytes = 100;
    project.users_git(&project.work.join("nested"), &["init", "--quiet"]);
    project.snapshot();

    project.coverage.limits.file_bytes = 10;
    let pipe = project.work.join("pipe");
    fs::remove_file(&pipe).unwrap();
    make_pipe(&pipe);
    project.write("eleven", "0123456789a");
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["ten-bytes"]);
    let left_out = project.left_out(&id);
    let modified = project.work.join("eleven").metadata().unwrap();
    let modified = modified.modified().unwrap();
    let since = modified.duration_since(SystemTime::UNIX_EPOCH).unwrap();
    assert_eq!(
        left_out,
        [
            (
                "eleven".to_owned(),
                LeftOutReason::TooBig {
                    bytes: 11,
                    modified: i64::try_from(since.as_nanos()).unwrap()
                }
            ),
            ("nested".to_owned(), LeftOutReason::NestedRepository),
            ("pipe".to_owned(), LeftOutReason::Special),
        ]
    );
}

#[test]
fn what_the_rules_hide_leaves_the_snapshot_and_is_listed() {
    let mut project = Project::new();
    project.write("a.txt", "a");
    project.write("key", "k");
    project.write("keys/one", "1");
    let first = project.snapshot();
    assert_eq!(project.names(&first), ["a.txt", "key", "keys/one"]);
    project.coverage.hidden = ["key", "keys", "not-there"].map(path).to_vec();
    project.write("key", "");
    project.write("keys/one", "");
    project.write("keys/two", "2");
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["a.txt"]);
    assert_eq!(
        project.left_out(&id),
        ["key", "keys"].map(|name| (name.to_owned(), LeftOutReason::Hidden))
    );

    // An ignore rule on a hidden file adds no second reason.
    project.coverage.limits.ignored_file_bytes = None;
    project.write(".gitignore", "key\nlog\n");
    project.write("log", "l");
    let left_out = project.left_out(&project.snapshot());
    assert_eq!(
        left_out,
        [
            ("key".to_owned(), LeftOutReason::Hidden),
            ("keys".to_owned(), LeftOutReason::Hidden),
            ("log".to_owned(), LeftOutReason::IgnoredFile),
        ]
    );
}

#[test]
fn a_link_in_a_folders_place_never_leads_to_what_is_behind_it() {
    let mut project = Project::new();
    project.coverage.limits.file_bytes = 11;
    project.write("a/b/file", "small");
    project.snapshot();
    let outside = project.root.join("outside");
    fs::create_dir_all(outside.join("b")).unwrap();
    fs::write(outside.join("b/file"), "larger than the limit").unwrap();
    fs::remove_dir_all(project.work.join("a")).unwrap();
    symlink(&outside, project.work.join("a")).unwrap();
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["a"]);
    assert_eq!(project.left_out(&id), []);
}

#[test]
fn a_store_that_cannot_be_written_fails_the_snapshot() {
    if nix::unistd::geteuid().is_root() {
        // Root can write into every folder.
        return;
    }
    let project = Project::new();
    project.write("a.txt", "a");
    let objects = project.store().join("objects");
    set_mode(objects.clone(), 0o500);
    let taken = project.try_snapshot(SESSION);
    set_mode(objects, 0o700);
    assert!(
        matches!(taken, Err(CheckpointFailure::GitFailed { .. })),
        "{taken:?}"
    );
}

#[test]
fn contents_that_never_reached_the_store_are_stored_by_the_next_snapshot() {
    let project = Project::new();
    project.write("a.txt", "a");
    // A file in the place of every folder for contents keeps them out, as a full disk does.
    let folders = (0..=u8::MAX).map(|byte| project.store().join(format!("objects/{byte:02x}")));
    let folders: Vec<PathBuf> = folders.collect();
    for folder in &folders {
        fs::write(folder, "").unwrap();
    }
    assert!(project.try_snapshot(SESSION).is_err());
    for folder in &folders {
        fs::remove_file(folder).unwrap();
    }
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["a.txt"]);
}

#[test]
fn a_file_or_folder_that_cannot_be_read_is_left_out() {
    if nix::unistd::geteuid().is_root() {
        // Root can read every file, so there is nothing to see.
        return;
    }
    let in_a_repository = Project::at("top/app");
    let top = in_a_repository.root.join("top");
    in_a_repository.users_git(&top, &["init", "--quiet"]);
    for project in [Project::new(), in_a_repository] {
        project.write("a.txt", "a");
        project.write("closed.txt", "b");
        project.write("closed/c.txt", "c");
        project.write("listed/d.txt", "d");
        let all = project.snapshot();
        assert_eq!(project.names(&all).len(), 4);
        set_mode(project.work.join("closed.txt"), 0o000);
        set_mode(project.work.join("closed"), 0o000);
        // Its names can be listed, and nothing more can be learned about them.
        set_mode(project.work.join("listed"), 0o600);
        project.write("closed-too.txt", "d");
        set_mode(project.work.join("closed-too.txt"), 0o200);
        let id = project.try_snapshot(SESSION);
        set_mode(project.work.join("closed"), 0o755);
        set_mode(project.work.join("listed"), 0o755);
        let id = id.unwrap();
        assert_eq!(project.names(&id), ["a.txt"]);
        assert_eq!(
            project.left_out(&id),
            ["closed", "closed-too.txt", "closed.txt", "listed/d.txt"]
                .map(|name| (name.to_owned(), LeftOutReason::Unreadable))
        );
    }
}

#[test]
fn a_stored_file_that_leaves_coverage_leaves_the_snapshot_and_is_listed() {
    let mut project = Project::new();
    project.coverage.limits.file_bytes = 11;
    project.write("grows", "small");
    project.write("out/a", "a");
    project.write("out/deep/b", "b");
    project.write("out-of-it", "c");
    project.write("notes", "d");
    let first = project.snapshot();
    assert_eq!(project.names(&first).len(), 5);
    project.write("grows", "no longer small");
    project.write("out/a", "changed");
    project.write(".gitignore", "out/\nnotes\n");
    let second = project.snapshot();
    // An ignored file outside an ignored folder stays covered.
    assert_eq!(project.names(&second), [".gitignore", "notes", "out-of-it"]);
    let left_out = project.left_out(&second);
    assert!(matches!(
        left_out[0].1,
        LeftOutReason::TooBig { bytes: 15, .. }
    ));
    assert_eq!(
        left_out[1],
        ("out".to_owned(), LeftOutReason::IgnoredFolder)
    );
    assert_eq!(left_out.len(), 2);

    fs::remove_file(project.work.join(".gitignore")).unwrap();
    project.write("grows", "small");
    assert_eq!(project.names(&project.snapshot()), project.names(&first));
}

#[test]
fn a_note_keeps_the_permission_bits_git_does_not() {
    let project = Project::new();
    for name in ["a", "b", "c", "key"] {
        project.write(name, name);
        set_mode(project.work.join(name), 0o664);
    }
    project.write("run", "x");
    set_mode(project.work.join("run"), 0o775);
    set_mode(project.work.join("key"), 0o600);
    let modes = project.note(&project.snapshot()).modes;
    assert_eq!(modes.of(&path("a"), false), 0o664);
    assert_eq!(modes.of(&path("run"), true), 0o775);
    assert_eq!(modes.of(&path("key"), false), 0o600);

    // New bits alone count. Git compares whole seconds, so the file's time moves on with them.
    let before = project.snapshot();
    set_mode(project.work.join("b"), 0o640);
    let later = FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(5));
    let file = File::options().write(true).open(project.work.join("b"));
    file.unwrap().set_times(later).unwrap();
    let after = project.snapshot();
    assert_ne!(after, before);
    let modes = project.note(&after).modes;
    assert_eq!(modes.of(&path("b"), false), 0o640);

    // They stay in the note of a later snapshot, until the file goes.
    project.write("a", "changed");
    let modes = project.note(&project.snapshot()).modes;
    assert_eq!(modes.of(&path("key"), false), 0o600);
    fs::remove_file(project.work.join("key")).unwrap();
    let modes = project.note(&project.snapshot()).modes;
    assert_eq!(modes.of(&path("key"), false), 0o664);
}

#[test]
fn a_workspace_over_the_limit_gets_no_first_snapshot() {
    let mut project = Project::new();
    for name in ["a", "b", "c"] {
        project.write(name, "12345");
    }
    project.coverage.limits.files = 2;
    let over = Err(CheckpointFailure::OverLimit {
        files: 3,
        bytes: 15,
    });
    assert_eq!(project.try_snapshot(SESSION), over);
    project.coverage.limits.files = 3;
    project.coverage.limits.bytes = 14;
    assert_eq!(project.try_snapshot(SESSION), over);
    project.coverage.limits.bytes = 15;
    assert_eq!(project.names(&project.snapshot()), ["a", "b", "c"]);
}

#[test]
fn a_workspace_far_over_the_limit_is_refused_by_its_names_alone() {
    let mut project = Project::new();
    for name in ["a", "b", "c", "d"] {
        project.write(name, "12345");
    }
    // Half as many again as the limit are still looked at.
    project.coverage.limits.files = 2;
    let over = CheckpointFailure::OverLimit { files: 4, bytes: 0 };
    assert_eq!(project.try_snapshot(SESSION), Err(over));
    project.coverage.limits.files = 3;
    let over = CheckpointFailure::OverLimit {
        files: 4,
        bytes: 20,
    };
    assert_eq!(project.try_snapshot(SESSION), Err(over));
}

#[test]
fn hidden_files_do_not_count_towards_the_limit() {
    let mut project = Project::new();
    project.write("a", "1");
    for name in ["1", "2", "3"] {
        project.write(format!("hidden/{name}"), "1");
    }
    project.coverage.hidden = vec![path("hidden")];
    project.coverage.limits.files = 1;
    assert_eq!(project.names(&project.snapshot()), ["a"]);
    // A store that has files takes what fits, however many are new.
    for name in ["b", "c", "d"] {
        project.write(name, "1");
    }
    assert_eq!(project.names(&project.snapshot()), ["a"]);
}

#[test]
fn a_workspace_that_grows_past_the_limit_keeps_what_is_stored_covered() {
    let mut project = Project::new();
    project.coverage.limits.files = 3;
    project.write("b", "1");
    project.write("c", "1");
    project.snapshot();
    project.write("a", "new");
    project.write("b", "changed");
    project.write("d", "new");
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["a", "b", "c"]);
    assert_eq!(project.held(&id)[&b"b"[..]].1, b"changed");
    assert_eq!(
        project.left_out(&id),
        [("d".to_owned(), LeftOutReason::StoreFull)]
    );

    // A file that is renamed takes its own place.
    fs::remove_file(project.work.join("d")).unwrap();
    fs::rename(project.work.join("c"), project.work.join("e")).unwrap();
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["a", "b", "e"]);
    assert_eq!(project.left_out(&id), []);

    project.coverage.limits.files = 10;
    project.coverage.limits.bytes = 20;
    project.write("f", "more than fits");
    project.write("g", "fits");
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["a", "b", "e", "g"]);
}

#[test]
fn new_files_are_stored_one_after_the_other_while_they_fit() {
    let mut project = Project::new();
    project.coverage.limits.bytes = 10;
    project.write("a", "12345");
    project.write("gone", "1234");
    project.snapshot();
    fs::remove_file(project.work.join("gone")).unwrap();
    project.write("b", "123");
    project.write("c", "123");
    project.write("d", "12");
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["a", "b", "d"]);
    assert_eq!(
        project.left_out(&id),
        [("c".to_owned(), LeftOutReason::StoreFull)]
    );
}

#[test]
fn a_stored_file_that_grew_leaves_less_room_for_new_ones() {
    let mut project = Project::new();
    project.coverage.limits.bytes = 10;
    project.write("a", "12345");
    project.snapshot();
    project.write("a", "1234567");
    project.write("b", "1234");
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["a"]);
    assert_eq!(
        project.left_out(&id),
        [("b".to_owned(), LeftOutReason::StoreFull)]
    );
    project.write("a", "123456");
    assert_eq!(project.names(&project.snapshot()), ["a", "b"]);
}

#[test]
fn the_ignore_files_of_the_repository_around_the_workspace_count() {
    let project = Project::at("top/app");
    let top = project.root.join("top");
    project.users_git(&top, &["init", "--quiet"]);
    fs::write(top.join(".gitignore"), "build/\n/app/secret\n/other\n").unwrap();
    fs::create_dir_all(top.join(".git/info")).unwrap();
    fs::write(top.join(".git/info/exclude"), "cache/\n").unwrap();
    project.write("kept.txt", "a");
    project.write("build/x", "b");
    project.write("cache/x", "c");
    project.write("other", "d");
    project.write("nested/file", "e");
    let before = project.snapshot();
    assert_eq!(project.names(&before), ["kept.txt", "nested/file", "other"]);
    project.users_git(&project.work.join("nested"), &["init", "--quiet"]);
    project.write("nested/file", "changed");
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["kept.txt", "other"]);
    let left_out = |id: &str| -> Vec<String> {
        let entries = project.left_out(id).into_iter();
        entries.map(|(name, _)| name).collect()
    };
    assert_eq!(left_out(&id), ["build", "cache", "nested"]);
    assert_eq!(project.snapshot(), id);

    project.write("kept.txt", "changed");
    project.write("new.txt", "new");
    fs::remove_file(project.work.join("other")).unwrap();
    let id = project.snapshot();
    assert_eq!(project.names(&id), ["kept.txt", "new.txt"]);
    assert_eq!(project.held(&id)[&b"kept.txt"[..]].1, b"changed");
}

#[test]
fn rules_above_a_workspace_that_ignore_it_whole_are_set_aside() {
    for (rules, names) in [
        ("/app/\n*.txt\n", vec!["a.txt", "b"]),
        ("/app\n*.txt\n", vec!["a.txt", "b"]),
        // The top names everything in the workspace but one folder, not the workspace.
        ("/app/*\n!/app/src/\n", vec!["a.txt", "b", "src/c"]),
    ] {
        let mut project = Project::at("top/app");
        project.coverage.limits.ignored_file_bytes = Some(1);
        let top = project.root.join("top");
        project.users_git(&top, &["init", "--quiet"]);
        fs::write(top.join(".gitignore"), rules).unwrap();
        project.write("a.txt", "a");
        project.write("b", "b");
        if names.len() == 3 {
            project.write("src/c", "more than one byte");
        }
        assert_eq!(project.names(&project.snapshot()), names, "{rules}");
    }
}

#[test]
fn a_note_says_where_the_users_repository_stands() {
    let project = Project::new();
    project.write("a.txt", "a");
    assert_eq!(project.note(&project.snapshot()).repository, None);

    let users = |arguments: &[&str]| project.users_git(&project.work, arguments);
    let state = || {
        let note = project.note(&project.snapshot());
        note.repository.expect("the workspace is a repository")
    };
    users(&["init", "--quiet", "--initial-branch=main"]);
    let empty = state();
    assert_eq!(empty.branch.as_deref(), Some("main"));
    assert_eq!((&empty.commit, &empty.index), (&None, &None));

    users(&["add", "."]);
    let staged = state();
    assert_eq!(staged.index.as_ref().map(String::len), Some(64));
    assert_eq!(staged.references, empty.references);
    users(&["commit", "--quiet", "--message=one"]);
    let committed = state();
    assert_eq!(committed.commit.as_ref().map(String::len), Some(40));
    assert_ne!(committed.references, staged.references);
    assert_eq!(committed.other_references, staged.other_references);

    users(&["branch", "feature/two"]);
    let branched = state();
    assert_ne!(branched.references, committed.references);
    assert_ne!(branched.other_references, committed.other_references);
    users(&["tag", "v1"]);
    let tagged = state();
    assert_ne!(tagged.references, branched.references);
    // Packing moves branches and tags into one file and changes nothing about them.
    users(&["pack-refs", "--all"]);
    assert_eq!(state(), tagged);
    users(&["checkout", "--quiet", "feature/two"]);
    let switched = state();
    assert_eq!(switched.branch.as_deref(), Some("feature/two"));
    assert_eq!(switched.commit, committed.commit);
    assert_eq!(switched.references, tagged.references);
    users(&["checkout", "--quiet", "--detach"]);
    let detached = state();
    assert_eq!(detached.branch, None);
    assert_eq!(detached.commit, committed.commit);
    users(&["branch", "--quiet", "-D", "main"]);
    assert_ne!(state().references, detached.references);
}

#[test]
fn a_repository_with_reference_tables_is_told_by_its_tables() {
    let project = Project::new();
    project.write("a.txt", "a");
    // What git writes for one, since not every git here can make one.
    let write = |name: &str, text: &str| project.write(Path::new(".git").join(name), text);
    write("HEAD", "ref: refs/heads/.invalid\n");
    write("objects/info/keep", "");
    write("refs/heads", "this repository uses the reftable format\n");
    write("reftable/tables.list", "0x01-0x01-aaaa.ref\n");
    let state = || project.note(&project.snapshot()).repository.unwrap();
    let first = state();
    assert_eq!((&first.branch, &first.commit), (&None, &None));
    assert_eq!(state(), first);
    write("reftable/tables.list", "0x01-0x02-bbbb.ref\n");
    assert_ne!(state().references, first.references);
}

#[test]
fn a_link_in_a_references_place_never_puts_its_targets_text_in_a_note() {
    // As long as a commit's id, and made of the same characters as one.
    for text in ["made-up secret of forty characters in it", "c0ffee"] {
        let project = Project::new();
        project.write("a.txt", "a");
        project.users_git(&project.work, &["init", "--quiet", "--initial-branch=main"]);
        let secret = project.root.join("secret");
        fs::write(&secret, text).unwrap();
        let git = project.work.join(".git");
        symlink(&secret, git.join("refs/heads/main")).unwrap();
        let note = project.note(&project.snapshot());
        assert_eq!(note.repository.unwrap().commit, None);
        fs::remove_file(git.join("HEAD")).unwrap();
        symlink(&secret, git.join("HEAD")).unwrap();
        let note = serde_json::to_string(&project.note(&project.snapshot())).unwrap();
        assert!(!note.contains(text), "{note}");
    }
}

#[test]
fn a_packed_reference_that_names_no_commit_is_left_out() {
    let project = Project::new();
    project.write("a.txt", "a");
    project.users_git(&project.work, &["init", "--quiet", "--initial-branch=main"]);
    let commit_of = |packed: &str| {
        project.write(".git/packed-refs", format!("{packed} refs/heads/main\n"));
        let note = project.note(&project.snapshot());
        note.repository.unwrap().commit
    };
    let id = "0123456789abcdef0123456789abcdef01234567";
    assert_eq!(commit_of(id).as_deref(), Some(id));
    assert_eq!(commit_of("\u{1b}[8m"), None);
}

#[test]
fn a_link_in_the_indexs_place_never_puts_its_targets_last_bytes_in_a_note() {
    let project = Project::new();
    project.write("a.txt", "a");
    project.users_git(&project.work, &["init", "--quiet", "--initial-branch=main"]);
    let secret = project.root.join("secret");
    fs::write(&secret, "the made-up key is z".repeat(2)).unwrap();
    symlink(&secret, project.work.join(".git/index")).unwrap();
    let note = serde_json::to_string(&project.note(&project.snapshot())).unwrap();
    // "is z" as text and as hexadecimal.
    assert!(
        !note.contains("is z") && !note.contains("6973207a"),
        "{note}"
    );
}

#[test]
fn a_named_pipe_in_the_repositorys_files_holds_no_snapshot_up() {
    let project = Project::new();
    project.write("a.txt", "a");
    project.users_git(&project.work, &["init", "--quiet", "--initial-branch=main"]);
    let git = project.work.join(".git");
    for name in ["packed-refs", "refs/heads/main", "index"] {
        make_pipe(&git.join(name));
    }
    let repository = project.note(&project.snapshot()).repository.unwrap();
    assert_eq!((repository.commit, repository.index), (None, None));
}

#[test]
fn a_snapshot_with_many_files_to_store_reports_before_it_stores_any() {
    let project = Project::new();
    for number in 0..5 {
        project.write(format!("file-{number}"), "x");
    }
    let take = || {
        let mut heard = Vec::new();
        let mut hear = |progress: SnapshotProgress| heard.push((progress.stored, progress.files));
        let now = Timestamp::UNIX_EPOCH;
        take_snapshot(
            &project.on_work(),
            SESSION,
            &project.coverage,
            now,
            &mut hear,
        )
        .expect("the snapshot is taken");
        heard
    };
    // The first one counts as long however few there are, since they can be large.
    assert_eq!(take(), [(0, 5), (5, 5)]);
    project.write("file-9", "x");
    assert_eq!(take(), []);

    fs::create_dir(project.work.join("many")).unwrap();
    for number in 0..5_001 {
        File::create(project.work.join(format!("many/{number}"))).unwrap();
    }
    assert_eq!(take(), [(0, 5_001), (5_000, 5_001), (5_001, 5_001)]);
    assert_eq!(take(), []);
}

#[test]
fn a_store_with_a_damaged_index_or_lost_modes_starts_over() {
    let project = Project::new();
    project.write("a.txt", "a");
    project.write("key", "k");
    set_mode(project.work.join("key"), 0o600);
    let first = project.snapshot();
    let index = project.store().join("index");
    let modes = project.store().join("modes.json");
    let whole = fs::read(&index).unwrap();

    fs::write(&index, &whole[..whole.len() / 2]).unwrap();
    assert_eq!(project.snapshot(), first);
    fs::remove_file(&modes).unwrap();
    assert_eq!(project.snapshot(), first);
    fs::write(&modes, "{").unwrap();
    assert_eq!(project.snapshot(), first);
}

#[test]
fn a_part_of_the_store_that_cannot_be_read_fails_the_snapshot_and_is_named() {
    for (part, said) in [
        ("modes.json", "reading the store failed"),
        (
            "refs/sessions/session-1",
            "reading the last snapshot failed",
        ),
    ] {
        let project = Project::new();
        project.write("a.txt", "a");
        project.snapshot();
        // A folder in the file's place can't be read as a file, by any user.
        let part = project.store().join(part);
        fs::remove_file(&part).unwrap();
        fs::create_dir(&part).unwrap();
        let Err(CheckpointFailure::GitFailed { problem }) = project.try_snapshot(SESSION) else {
            panic!("a snapshot was taken without {}", part.display());
        };
        assert!(problem.starts_with(said), "{problem}");
        assert!(part.is_dir());
    }
}

#[test]
fn a_snapshot_goes_on_after_a_killed_one() {
    let project = Project::new();
    project.write("a.txt", "a");
    let first = project.snapshot();
    // What a kill can leave: git's lock files, and the temporary file of a restore.
    for lock in ["index.lock", "refs/sessions/session-1.lock"] {
        fs::write(project.store().join(lock), "").unwrap();
    }
    let half_stored = project.store().join("objects/tmp_objdir-bulk-fsync-AbCdEf");
    fs::create_dir_all(half_stored.join("2e")).unwrap();
    project.write(".halter-restore-0123456789abcdef.tmp", "x");
    assert_eq!(project.snapshot(), first);
    assert!(!half_stored.exists());
    project.write("b.txt", "b");
    assert_eq!(project.names(&project.snapshot()), ["a.txt", "b.txt"]);
}

#[test]
fn an_empty_file_a_sandbox_made_in_place_of_halters_folder_is_not_stored() {
    let project = Project::new();
    project.write("a.txt", "a");
    project.write("empty.txt", "");
    set_mode(project.work.join("empty.txt"), 0o444);
    let first = project.snapshot();
    project.write(".halter", "");
    set_mode(project.work.join(".halter"), 0o444);
    assert_eq!(project.snapshot(), first);
    assert_eq!(project.names(&first), ["a.txt", "empty.txt"]);
}

#[test]
fn a_session_id_that_could_name_another_place_is_refused() {
    let project = Project::new();
    for session in ["", "../heads/main", "a/b", "a b", "a.lock"] {
        let failed = project.try_snapshot(session);
        assert!(
            matches!(failed, Err(CheckpointFailure::GitFailed { .. })),
            "{session}: {failed:?}"
        );
    }
    assert!(!project.store().join("refs/sessions").exists());
}

#[test]
fn a_failure_of_git_is_told_in_its_words() {
    let project = Project::new();
    project.write("a.txt", "a");
    project.snapshot();
    fs::write(project.store().join("refs/sessions/session-1"), "gone\n").unwrap();
    let Err(CheckpointFailure::GitFailed { problem }) = project.try_snapshot(SESSION) else {
        panic!("a snapshot with no sound start is no snapshot");
    };
    assert!(
        problem.contains("reading the last snapshot failed"),
        "{problem}"
    );
    assert!(problem.contains("gone"), "{problem}");
}

#[test]
fn no_path_of_the_workspace_stands_on_gits_command_line() {
    let mut project = Project::new();
    let log = project.root.join("log");
    let real = project.git.display().to_string();
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> '{}'\nexec '{real}' \"$@\"\n",
        log.display()
    );
    project.git = project.root.join("git");
    write_program(&project.git, &script);
    project.write("a-telling-name", "a");
    project.snapshot();
    fs::remove_file(project.work.join("a-telling-name")).unwrap();
    project.write("another-telling-name", "b");
    project.snapshot();
    let log = fs::read_to_string(log).unwrap();
    assert!(log.contains("update-index --force-remove"), "{log}");
    assert!(log.contains("update-index --add"), "{log}");
    assert!(!log.contains("telling"), "{log}");
}
