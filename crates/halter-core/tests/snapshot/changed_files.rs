//! Tests of a snapshot that stores only what changed: it holds what one of the whole workspace
//! would, it costs nothing for the rest, and it goes back on nothing when it fails.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use halter_core::checkpoint_store::changed_files::{ToSnapshot, take_snapshot_of_changes};
use halter_core::checkpoint_store::snapshot_note::LeftOutReason;
use halter_core::checkpoint_store::store_folder::{make_store_folder, prepare_store};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::workspace_path::WorkspacePath;
use jiff::{SignedDuration, Timestamp};

use super::{Project, SESSION, make_pipe, path, set_mode, write_program};

impl Project {
    fn try_changes(
        &self,
        session: &str,
        base: &str,
        paths: &[WorkspacePath],
    ) -> Result<Option<String>, CheckpointFailure> {
        self.changes_at(Timestamp::UNIX_EPOCH, session, base, paths)
    }

    fn changes_at(
        &self,
        now: Timestamp,
        session: &str,
        base: &str,
        paths: &[WorkspacePath],
    ) -> Result<Option<String>, CheckpointFailure> {
        let paths = ToSnapshot {
            changed: paths.to_vec(),
            ..ToSnapshot::default()
        };
        let git = self.on_work();
        let mut quiet = |_| panic!("only a long snapshot tells how far it is");
        let coverage = &self.coverage;
        take_snapshot_of_changes(&git, session, base, &paths, coverage, now, &mut quiet)
    }

    fn changes(&self, base: &str, paths: &[&str]) -> String {
        let paths: Vec<_> = paths.iter().map(|text| path(text)).collect();
        let taken = self.try_changes(SESSION, base, &paths);
        let id = taken.expect("the snapshot is taken");
        id.expect("the store has the snapshot before it")
    }

    /// Fails unless the snapshot `id` says of all that it knows what one of the whole workspace
    /// does that an empty store takes, and holds nothing else.
    pub(crate) fn assert_is_whole(&self, id: &str, after: &str) {
        let whole = Project {
            root: self.root.join("other"),
            work: self.work.clone(),
            coverage: self.coverage.clone(),
            git: self.git.clone(),
        };
        fs::create_dir(&whole.root).expect("the scratch folder is writable");
        make_store_folder(&whole.store()).expect("the scratch folder is writable");
        prepare_store(&whole.store_git()).expect("the store can be made");
        let expected = whole.snapshot();
        let held = self.held(id);
        let note = self.note(id);
        let is_known = |path: &WorkspacePath| !note.not_known.holds(path);
        let mut expected_held = whole.held(&expected);
        expected_held
            .retain(|name, _| WorkspacePath::new(name.clone()).is_some_and(|path| is_known(&path)));
        assert_eq!(held, expected_held, "{after}");
        let mut expected = whole.note(&expected);
        expected.left_out.retain(|entry| is_known(&entry.path));
        // A hidden path is named wherever it lies.
        let mut left_out = note.left_out.clone();
        left_out.retain(|entry| is_known(&entry.path));
        assert_eq!(left_out, expected.left_out, "{after}");
        assert_eq!(note.repository, expected.repository, "{after}");
        for (name, (mode, _)) in held.into_iter().filter(|(_, held)| held.0 != "120000") {
            let path = WorkspacePath::new(name).expect("a stored name is sound");
            let bits = [&note, &expected].map(|note| note.modes.of(&path, mode == "100755"));
            assert_eq!(bits[0], bits[1], "{after}: {path}");
        }
        // Dropping `whole` removes its store.
    }
}

/// Numbers that look random and are the same each time.
pub(crate) struct Numbers(pub(crate) u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        usize::try_from(self.0 >> 33).expect("31 bits fit") % limit
    }
}

/// Changes a workspace at random, as commands do, and keeps the paths it changed.
pub(crate) struct Changer<'a> {
    pub(crate) project: &'a Project,
    pub(crate) numbers: Numbers,
    pub(crate) changed: BTreeSet<WorkspacePath>,
    /// Whether it gives files more names too, and writes through one of them.
    pub(crate) gives_names: bool,
}

impl Changer<'_> {
    /// A path of up to three parts from a few names, so that most meet one another.
    pub(crate) fn any_path(&mut self) -> PathBuf {
        // On a Mac's disk this is git's own folder, and at the top it says what is ignored.
        const OTHER_GIT: &str = if cfg!(target_os = "macos") {
            "GIT"
        } else {
            ".GIT"
        };
        const NAMES: [&str; 9] = [
            "a", "b.log", "build", "c d", ":(top)x", "q\"\\\n", OTHER_GIT, "keep.log", "z",
        ];
        let parts = 1 + self.numbers.below(3);
        (0..parts)
            .map(|_| NAMES[self.numbers.below(NAMES.len())])
            .collect()
    }

    fn note(&mut self, path: &Path) {
        self.changed
            .extend(WorkspacePath::new(path.as_os_str().as_bytes()));
    }

    fn remove(&mut self, path: &Path) {
        let place = self.project.work.join(path);
        if fs::remove_file(&place).is_ok() || fs::remove_dir_all(&place).is_ok() {
            self.note(path);
        }
    }

    /// Makes the folder of `path`, with files in its way taken out.
    fn make_room(&mut self, path: &Path) {
        for folder in path
            .ancestors()
            .skip(1)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let place = self.project.work.join(folder);
            if place.symlink_metadata().is_ok_and(|found| !found.is_dir()) {
                self.remove(folder);
            }
            if fs::create_dir(&place).is_ok() {
                self.note(folder);
            }
        }
    }

    pub(crate) fn change(&mut self) -> String {
        let (one, other) = (self.any_path(), self.any_path());
        let work = &self.project.work;
        match self.numbers.below(if self.gives_names { 16 } else { 12 }) {
            0..=4 => {
                self.make_room(&one);
                if work.join(&one).is_dir() {
                    return "nothing".to_owned();
                }
                let contents = "x".repeat(self.numbers.below(12));
                self.remove(&one);
                self.project.write(&one, contents);
                if self.numbers.below(4) == 0 {
                    set_mode(
                        work.join(&one),
                        [0o755, 0o600, 0o700][self.numbers.below(3)],
                    );
                }
                self.note(&one);
                format!("write {}", one.display())
            }
            5 | 6 => {
                self.remove(&one);
                format!("remove {}", one.display())
            }
            7 | 8 => {
                if one.starts_with(&other) || other.starts_with(&one) || !work.join(&one).exists() {
                    return "nothing".to_owned();
                }
                self.make_room(&other);
                self.remove(&other);
                if fs::rename(work.join(&one), work.join(&other)).is_ok() {
                    self.note(&one);
                    self.note(&other);
                }
                format!("move {} to {}", one.display(), other.display())
            }
            9 => {
                self.make_room(&one);
                self.remove(&one);
                symlink(&other, work.join(&one)).expect("the place is free");
                self.note(&one);
                format!("link {}", one.display())
            }
            10 => {
                self.make_room(&one.join("x"));
                let made = work.join(&one).join(".git");
                for folder in ["objects", "refs"] {
                    fs::create_dir_all(made.join(folder)).expect("the workspace is writable");
                }
                let head = fs::write(made.join("HEAD"), "ref: refs/heads/main\n");
                head.expect("the workspace is writable");
                self.note(&one.join(".git/HEAD"));
                format!("make a repository of {}", one.display())
            }
            12 | 13 => {
                if one.starts_with(&other) || other.starts_with(&one) || !work.join(&one).is_file()
                {
                    return "nothing".to_owned();
                }
                self.make_room(&other);
                self.remove(&other);
                // The watch tells only of the new name.
                if fs::hard_link(work.join(&one), work.join(&other)).is_ok() {
                    self.note(&other);
                }
                format!("name {} {} too", one.display(), other.display())
            }
            14 | 15 => {
                let is_file = work.join(&one).symlink_metadata();
                if !is_file.is_ok_and(|found| found.is_file()) {
                    return "nothing".to_owned();
                }
                let contents = "y".repeat(self.numbers.below(12));
                self.project.write(&one, contents);
                self.note(&one);
                format!("write through {}", one.display())
            }
            _ => {
                let rules = ["build/\n*.log\n!keep.log\n", "z\n", "", "/a/z\n"];
                let folder = one.parent().unwrap_or(Path::new("")).to_owned();
                self.make_room(&one);
                let rules = rules[self.numbers.below(rules.len())];
                let file = folder.join(".gitignore");
                self.project.write(&file, rules);
                self.note(&file);
                format!("rules {rules:?} in {}", folder.display())
            }
        }
    }
}

/// Changes a workspace at random, as `seed` has it, and checks after every few changes that the
/// snapshot of them holds what one of the whole workspace does.
fn assert_random_changes_are_whole(seed: u64, ignored_file_bytes: Option<u64>) {
    let mut project = Project::new();
    project.coverage.limits.file_bytes = 10;
    project.coverage.limits.ignored_file_bytes = ignored_file_bytes;
    project.coverage.hidden = vec![path("a/z")];
    project.write("a/z", "hidden");
    let mut id = project.snapshot();
    let mut changer = Changer {
        project: &project,
        numbers: Numbers(seed),
        changed: BTreeSet::new(),
        gives_names: false,
    };
    let mut done = Vec::new();
    for _ in 0..6 {
        for _ in 0..6 {
            done.push(changer.change());
        }
        let paths: Vec<_> = std::mem::take(&mut changer.changed).into_iter().collect();
        let taken = project.try_changes(SESSION, &id, &paths);
        let taken = taken.expect("the snapshot is taken");
        assert_eq!(taken.is_none(), paths.contains(&path(".gitignore")));
        id = taken.unwrap_or_else(|| {
            // With its index a store goes on covering a folder that became a repository.
            fs::remove_file(project.store().join("index")).expect("the store has an index");
            project.snapshot()
        });
        project.assert_is_whole(&id, &format!("seed {seed}: {done:#?}"));
    }
}

// A test for each few changes keeps every one of them short.

#[test]
fn a_snapshot_of_changes_holds_what_one_of_the_whole_workspace_does() {
    assert_random_changes_are_whole(1, Some(5));
}

#[test]
fn a_snapshot_of_other_changes_holds_what_one_of_the_whole_workspace_does() {
    assert_random_changes_are_whole(2, Some(5));
}

#[test]
fn a_snapshot_of_changes_without_ignored_files_holds_what_a_whole_one_does() {
    assert_random_changes_are_whole(3, None);
}

#[test]
fn a_snapshot_of_other_changes_without_ignored_files_holds_what_a_whole_one_does() {
    assert_random_changes_are_whole(4, None);
}

#[test]
fn what_nobody_names_is_not_looked_at() {
    let project = Project::new();
    for name in ["told/a", "told/beside", "untold/a"] {
        project.write(name, "1");
    }
    let first = project.snapshot();
    for name in ["told/a", "told/beside", "untold/a"] {
        project.write(name, "2");
    }
    project.write("untold/new", "2");
    let id = project.changes(&first, &["told/a"]);
    let held = project.held(&id);
    let contents = |name: &str| held[name.as_bytes()].1.clone();
    assert_eq!(contents("told/a"), b"2");
    assert_eq!(contents("told/beside"), b"1");
    assert_eq!(contents("untold/a"), b"1");
    assert_eq!(held.len(), 3);
}

#[test]
fn changes_that_change_nothing_give_the_last_snapshot_for_a_day() {
    let project = Project::new();
    project.write("a", "1");
    let first = project.snapshot();
    assert_eq!(project.changes(&first, &[]), first);
    assert_eq!(project.changes(&first, &["a", "gone"]), first);
    let at = |hours| {
        let now = Timestamp::UNIX_EPOCH + SignedDuration::from_hours(hours);
        let taken = project.changes_at(now, SESSION, &first, &[path("a")]);
        taken.unwrap().unwrap()
    };
    assert_eq!(at(23), first);
    let next_day = at(24);
    assert_ne!(next_day, first);
    assert_eq!(project.held(&next_day), project.held(&first));
    // Only the permission bits change, which git itself does not keep.
    set_mode(project.work.join("a"), 0o600);
    let private = project.changes(&next_day, &["a"]);
    assert_ne!(private, next_day);
    let bits = |id: &str| project.note(id).modes.of(&path("a"), false);
    assert_eq!(bits(&private), 0o600);
    // Nothing is said of a file that is gone.
    fs::remove_file(project.work.join("a")).unwrap();
    let removed = project.changes(&private, &["a"]);
    assert_eq!(bits(&removed), bits(&first));
}

#[test]
fn a_snapshot_of_changes_can_go_on_from_another_sessions() {
    let mut project = Project::new();
    project.write("a", "1");
    project.write("key", "k");
    project.coverage.hidden = vec![path("key")];
    let others = project.try_snapshot("session-2").unwrap();
    project.coverage.hidden = vec![path("a")];
    let mine = project.changes(&others, &[]);
    // What this session hides leaves the snapshot, and what only the other hides comes in.
    assert_eq!(project.names(&mine), ["key"]);
    assert_eq!(
        project.left_out(&mine),
        [("a".to_owned(), LeftOutReason::Hidden)]
    );
    let read = |what: &str| String::from_utf8(project.read(&["rev-parse", what])).unwrap();
    assert_eq!(read("refs/sessions/session-1").trim(), mine);
    assert_eq!(read("refs/sessions/session-2").trim(), others);
    let commit = String::from_utf8(project.read(&["cat-file", "commit", &mine])).unwrap();
    assert!(!commit.contains("parent "), "{commit}");
    assert!(commit.contains("\nauthor Halter <> 0 +0000\n"), "{commit}");

    project.write("b", "2");
    let next = project.changes(&mine, &["b"]);
    assert_eq!(read(&format!("{next}^")).trim(), mine);
}

#[test]
fn a_snapshot_the_store_no_longer_has_is_no_base() {
    let project = Project::new();
    project.write("a", "1");
    let first = project.snapshot();
    let gone = "1".repeat(40);
    assert_eq!(project.try_changes(SESSION, &gone, &[path("a")]), Ok(None));
    assert_eq!(project.snapshot(), first);
    // Once no session holds one, the tidying may have been stopped in the middle of removing it.
    project.write("a", "2");
    let others = project.try_snapshot("session-2").unwrap();
    let id = project.changes(&first, &["a"]);
    fs::remove_file(project.store().join("refs/sessions/session-2")).unwrap();
    assert_eq!(
        project.try_changes(SESSION, &others, &[path("a")]),
        Ok(None)
    );
    assert_eq!(project.changes(&first, &["a"]), id);
}

#[test]
fn a_session_goes_on_after_its_last_snapshot_was_lost() {
    let project = Project::new();
    project.write("a", "1");
    let others = project.try_snapshot("session-2").unwrap();
    let last = project.store().join("refs/sessions").join(SESSION);
    for lost in [format!("{}\n", "1".repeat(40)), String::new()] {
        fs::write(&last, lost).unwrap();
        let id = project.changes(&others, &[]);
        assert_eq!(project.held(&id), project.on_disk());
        assert_eq!(fs::read_to_string(&last).unwrap().trim(), id);
    }
    // The lost one is the base too.
    let gone = "1".repeat(40);
    fs::write(&last, format!("{gone}\n")).unwrap();
    assert_eq!(project.try_changes(SESSION, &gone, &[]), Ok(None));
    let id = project.snapshot();
    assert_eq!(project.held(&id), project.on_disk());
}

#[test]
fn a_change_of_what_the_whole_workspace_ignores_needs_a_whole_snapshot() {
    let project = Project::new();
    project.write("build/a", "1");
    project.write("below/build/a", "1");
    project.write("below/.gitignore", "build\n");
    let first = project.snapshot();
    let tried = |name: &str| project.try_changes(SESSION, &first, &[path("a"), path(name)]);
    let rules = [
        ".gitignore",
        ".git",
        ".git/info",
        ".git/info/exclude",
        ".git/commondir",
        ".git/HEAD",
    ];
    for name in rules {
        assert_eq!(tried(name), Ok(None), "{name}");
    }
    assert_eq!(tried(".git/index"), Ok(Some(first.clone())));
    project.write("below/.gitignore", "");
    let id = tried("below/.gitignore").unwrap().unwrap();
    assert_eq!(project.held(&id), project.on_disk());
}

#[test]
fn a_checkout_needs_no_whole_snapshot_while_the_workspace_stays_a_repository() {
    let project = Project::new();
    let make = |top: &Path| {
        for folder in ["objects", "refs"] {
            fs::create_dir_all(top.join(".git").join(folder)).unwrap();
        }
        fs::write(top.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    };
    make(&project.work);
    let first = project.snapshot();
    let head = [path(".git/HEAD")];
    let tried = |base: &str| project.try_changes(SESSION, base, &head).unwrap();
    project.write(".git/HEAD", "ref: refs/heads/other\n");
    let id = tried(&first).expect("the workspace is the repository it was");
    let branch = project.note(&id).repository.unwrap().branch;
    assert_eq!(branch.as_deref(), Some("other"));
    // Whether the workspace was a repository in this one is not noted.
    make(&project.root);
    assert_eq!(tried(&id), None);
    fs::remove_dir_all(project.root.join(".git")).unwrap();
    fs::remove_file(project.work.join(".git/HEAD")).unwrap();
    assert_eq!(tried(&id), None);
}

#[test]
fn a_link_below_a_folder_with_a_name_git_keeps_is_left_out() {
    let project = Project::new();
    let first = project.snapshot();
    project.write(".gitmodules/file", "1");
    symlink("file", project.work.join(".gitmodules/link")).unwrap();
    let id = project.changes(&first, &[".gitmodules"]);
    assert_eq!(project.names(&id), [".gitmodules/file"]);
    let left_out = [(".gitmodules/link".to_owned(), LeftOutReason::GitName)];
    assert_eq!(project.left_out(&id), left_out);
}

#[test]
fn an_ignored_file_that_is_gone_is_not_left_out() {
    let mut project = Project::new();
    project.coverage.limits.ignored_file_bytes = None;
    project.write(".gitignore", "*.log\nbuild\n");
    project.write("here.log", "1");
    let first = project.snapshot();
    let id = project.changes(&first, &["gone.log", "build/x", "here.log"]);
    let left_out = [("here.log".to_owned(), LeftOutReason::IgnoredFile)];
    assert_eq!(project.left_out(&id), left_out);
}

#[test]
fn the_limits_on_the_whole_workspace_do_not_hold_changes_back() {
    let mut project = Project::new();
    project.write("a", "1");
    let first = project.snapshot();
    project.coverage.limits.files = 1;
    project.coverage.limits.bytes = 1;
    project.write("b", "2");
    project.write("c", "3");
    let id = project.changes(&first, &["b", "c"]);
    assert_eq!(project.held(&id), project.on_disk());
    assert_eq!(project.left_out(&id), []);
}

#[test]
fn a_git_folder_without_a_repository_hides_nothing_beside_it() {
    let mut project = Project::new();
    let first = project.snapshot();
    project.write("folder/.git/notes", "1");
    project.write("folder/file", "1");
    let id = project.changes(&first, &["folder"]);
    assert_eq!(project.names(&id), ["folder/file"]);
    assert_eq!(project.left_out(&id), []);

    // The folder goes away between the look for a repository in it and the listing of its names.
    let real = project.git.clone();
    let git = project.root.join("git");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *--resolve-git-dir*) rm -r '{}'; exit 128;; esac\nexec '{}' \"$@\"\n",
        project.work.join("folder").display(),
        real.display()
    );
    write_program(&git, &script);
    project.git = git;
    let gone = project.try_changes(SESSION, &id, &[path("folder")]);
    project.git = real;
    let gone = gone.unwrap().unwrap();
    assert_eq!(project.names(&gone), [""; 0]);
    assert_eq!(project.left_out(&gone), []);
}

#[test]
fn a_snapshot_of_changes_never_names_contents_that_the_store_did_not_take() {
    let project = Project::new();
    let first = project.snapshot();
    project.write("folder/a", "1");
    // A file in the place of every folder for contents keeps them out, as a full disk does.
    let folders = (0..=u8::MAX).map(|byte| project.store().join(format!("objects/{byte:02x}")));
    let taken: Vec<PathBuf> = folders.filter(|folder| !folder.exists()).collect();
    for folder in &taken {
        fs::write(folder, "").unwrap();
    }
    let id = project.try_changes(SESSION, &first, &[path("folder")]);
    for folder in &taken {
        fs::remove_file(folder).unwrap();
    }
    // Git puts what it cannot give a file of its own into one pack.
    let id = id.unwrap().unwrap();
    assert_eq!(project.held(&id), project.on_disk());
}

#[test]
fn only_a_pipe_in_a_stored_files_place_is_listed() {
    let project = Project::new();
    project.write("folder/file", "1");
    let first = project.snapshot();
    fs::remove_file(project.work.join("folder/file")).unwrap();
    make_pipe(&project.work.join("folder/file"));
    make_pipe(&project.work.join("folder/new"));
    make_pipe(&project.work.join("new"));
    let id = project.changes(&first, &["folder", "new"]);
    let special = ("folder/file".to_owned(), LeftOutReason::Special);
    assert_eq!(project.left_out(&id), [special]);
    assert_eq!(project.names(&id), [""; 0]);
}

#[test]
fn a_folder_that_cannot_be_read_is_left_out_until_it_can() {
    if nix::unistd::geteuid().is_root() {
        // Root can read every folder.
        return;
    }
    let project = Project::new();
    for name in ["shut/deep/a", "listed/a", "closed-file", "open"] {
        project.write(name, "1");
    }
    let first = project.snapshot();
    set_mode(project.work.join("shut"), 0o000);
    set_mode(project.work.join("closed-file"), 0o000);
    // Its names can be listed, and nothing more can be learned about them.
    set_mode(project.work.join("listed"), 0o600);
    let id = project.changes(&first, &["shut/deep/a", "listed", "closed-file"]);
    assert_eq!(project.names(&id), ["open"]);
    let left_out = ["closed-file", "listed/a", "shut"];
    let left_out = left_out.map(|name| (name.to_owned(), LeftOutReason::Unreadable));
    assert_eq!(project.left_out(&id), left_out);
    set_mode(project.work.join("shut"), 0o755);
    set_mode(project.work.join("listed"), 0o755);
    set_mode(project.work.join("closed-file"), 0o644);
    let id = project.changes(&id, &["shut", "listed", "closed-file"]);
    assert_eq!(project.held(&id), project.on_disk());
    assert_eq!(project.left_out(&id), []);
}

#[test]
fn a_file_that_changes_while_the_snapshot_is_taken_never_fails_it() {
    let mut project = Project::new();
    // More than a pipe holds, so storing the first file waits for the git below to have run its
    // script.
    let limit = 1024 * 1024;
    project.coverage.limits.file_bytes = limit;
    let names = [
        "first",
        "gone",
        "grown",
        "linked",
        "piped",
        "stays",
        "swapped/key",
    ];
    let first = project.snapshot();
    for name in names {
        project.write(name, "1");
    }
    project.write("first", "1".repeat(1024 * 1024));
    fs::create_dir(project.root.join("outside")).unwrap();
    fs::write(project.root.join("outside/key"), "secret").unwrap();
    let real = project.git.clone();
    let git = project.root.join("git");
    // The files were looked at by the time git is started to store them.
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *fast-import*) cd '{}' && rm gone linked piped && \
         cp first grown && echo >> grown && ln -s stays linked && mkfifo piped && \
         rm -r swapped && ln -s '{}' swapped;; esac\nexec '{}' \"$@\"\n",
        project.work.display(),
        project.root.join("outside").display(),
        real.display()
    );
    write_program(&git, &script);
    project.git = git;
    let paths = names.map(path);
    let id = project
        .try_changes(SESSION, &first, &paths)
        .unwrap()
        .unwrap();
    project.git = real;
    assert_eq!(project.names(&id), ["first", "stays"]);
    let left_out = project.left_out(&id);
    assert_eq!(left_out.len(), 3, "{left_out:?}");
    let (name, reason) = &left_out[0];
    assert!(
        name == "grown"
            && matches!(reason, LeftOutReason::TooBig { bytes, .. } if *bytes == limit + 1)
    );
    assert_eq!(
        left_out[1],
        ("linked".to_owned(), LeftOutReason::Unreadable)
    );
    assert_eq!(left_out[2], ("piped".to_owned(), LeftOutReason::Special));
}

#[test]
fn a_snapshot_of_changes_goes_on_after_a_git_that_died() {
    let mut project = Project::new();
    project.write("a", "1");
    let first = project.snapshot();
    let real = project.git.clone();
    let git = project.root.join("git");
    let store = project.store();
    // As git leaves a store when it dies after its pack is whole and before a reference moved.
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *fast-import*) cd '{}' && echo x > objects/pack/tmp_pack_x && \
         echo x > objects/pack/pack-1.keep && echo x > fast_import_crash_1 && \
         echo 'fatal: made up' >&2; exit 128;; esac\nexec '{}' \"$@\"\n",
        store.display(),
        real.display()
    );
    write_program(&git, &script);
    project.git = git;
    project.write("a", "2");
    let failed = project.try_changes(SESSION, &first, &[path("a")]);
    let Err(CheckpointFailure::GitFailed { problem }) = failed else {
        panic!("{failed:?}");
    };
    assert!(problem.ends_with("fatal: made up"), "{problem}");
    let last = || fs::read_to_string(store.join("refs/sessions").join(SESSION)).unwrap();
    assert_eq!(last().trim(), first);

    project.git = real;
    let id = project.changes(&first, &["a"]);
    assert_eq!(project.held(&id), project.on_disk());
    assert_eq!(last().trim(), id);
    let names_in = |folder: &str| -> Vec<_> {
        let entries = fs::read_dir(store.join(folder)).unwrap();
        entries.map(|entry| entry.unwrap().file_name()).collect()
    };
    assert_eq!(names_in("objects/pack"), [""; 0]);
    assert!(!names_in("").contains(&"fast_import_crash_1".into()));
}

#[test]
fn many_changed_files_share_a_pack_that_the_next_tidying_takes() {
    let project = Project::new();
    let first = project.snapshot();
    let packs = || {
        let files = fs::read_dir(project.store().join("objects/pack")).unwrap();
        let names = files.map(|file| file.unwrap().path());
        names
            .filter(|name| name.extension() == Some(OsStr::new("pack")))
            .count()
    };
    let to_pack = project.store().join("to-pack");
    let write = |folder: &str, count: usize| {
        for number in 0..count {
            let name = format!("{folder}/deep/{number}");
            project.write(name, format!("{folder} {number}"));
        }
    };
    // With the three folders on the way and the snapshot itself these are 100 objects, then 101.
    write("few", 96);
    let few = project.changes(&first, &["few"]);
    assert_eq!((packs(), to_pack.exists()), (0, false));
    write("many", 97);
    let many = project.changes(&few, &["many"]);
    assert_eq!((packs(), to_pack.exists()), (1, true));
    assert_eq!(project.held(&many), project.on_disk());
}

#[cfg(target_os = "linux")]
#[test]
fn names_in_two_letter_cases_are_two_files() {
    let project = Project::new();
    project.write("readme", "1");
    let first = project.snapshot();
    project.write("README", "2");
    let id = project.changes(&first, &["README"]);
    assert_eq!(project.held(&id), project.on_disk());
}

#[cfg(target_os = "macos")]
#[test]
fn a_file_told_in_other_letters_stays_the_stored_one() {
    let project = Project::new();
    project.write("Folder/Readme", "1");
    let first = project.snapshot();
    project.write("folder/README", "2");
    let id = project.changes(&first, &["folder/README"]);
    assert_eq!(project.names(&id), ["Folder/Readme"]);
    assert_eq!(project.held(&id)[&b"Folder/Readme"[..]].1, b"2");
}

#[cfg(target_os = "macos")]
#[test]
fn a_hidden_file_stays_hidden_however_it_is_spelled() {
    let mut project = Project::new();
    project.write("folder/key", "1");
    let others = project.try_snapshot("session-2").unwrap();
    fs::rename(
        project.work.join("folder/key"),
        project.work.join("folder/KEY"),
    )
    .unwrap();
    project.write("folder/a", "1");
    project.coverage.hidden = vec![path("Folder/Key")];
    let id = project.changes(&others, &["folder"]);
    assert_eq!(project.names(&id), ["folder/a"]);
}

/// More files than git may compare with one another in one folder.
pub(crate) const MANY: usize = 301;

impl Project {
    /// How many objects have a file of their own. One snapshot puts all but the lists of folders with
    /// many files into a pack when they are more than a hundred.
    pub(crate) fn objects_with_a_file(&self) -> usize {
        let folders = fs::read_dir(self.store().join("objects")).expect("the store can be read");
        let folders = folders.map(|folder| folder.expect("the store can be read"));
        let of_objects = folders.filter(|folder| folder.file_name().len() == 2);
        let files = of_objects.map(|folder| fs::read_dir(folder.path()));
        files
            .map(|files| files.expect("the store can be read").count())
            .sum()
    }

    fn assert_holds_after(&self, id: &str, paths: &[String]) -> String {
        let paths: Vec<_> = paths.iter().map(String::as_str).collect();
        let id = self.changes(id, &paths);
        assert_eq!(self.held(&id), self.on_disk());
        id
    }
}

#[test]
fn many_changes_in_one_folder_are_stored_with_those_around_it() {
    let project = Project::new();
    project.write("around/old", "1");
    project.write("top", "1");
    let first = project.snapshot();
    fs::remove_file(project.work.join("around/old")).unwrap();
    let many = |name: &str| format!("around/many/{name}");
    for number in 0..MANY {
        project.write(many(&number.to_string()), format!("{number}"));
    }
    for name in ["inside/kept", "inside/changed", "inside/gone"] {
        project.write(many(name), "1");
    }
    symlink("0", project.work.join(many("link"))).unwrap();
    write_program(&project.work.join(many("program")), "1");
    let files = project.objects_with_a_file();
    let id = project.assert_holds_after(&first, &["around".to_owned()]);
    assert_eq!(project.objects_with_a_file(), files + 1);

    // Each is told by itself, and the folder keeps what is not told.
    let mut told: Vec<_> = (0..MANY - 100)
        .map(|number| many(&number.to_string()))
        .collect();
    for (number, name) in told.iter().enumerate().skip(1) {
        if number % 2 == 0 {
            project.write(name, format!("new {number}"));
        } else {
            fs::remove_file(project.work.join(name)).unwrap();
        }
    }
    fs::remove_file(project.work.join(&told[0])).unwrap();
    project.write(many("0/in a folder now"), "1");
    fs::remove_file(project.work.join(many("inside/gone"))).unwrap();
    project.write(many("inside/changed"), "2");
    told.extend([many("inside/gone"), many("inside/changed")]);
    let id = project.assert_holds_after(&id, &told);
    assert_eq!(project.objects_with_a_file(), files + 2);

    let named = project.names(&id).into_iter();
    let all: Vec<_> = named.filter(|name| name.starts_with("around")).collect();
    for name in &all {
        fs::remove_file(project.work.join(name)).unwrap();
    }
    let id = project.assert_holds_after(&id, &all);
    assert_eq!(project.names(&id), ["top"]);
}

#[test]
fn folders_that_get_some_files_keep_those_around_them() {
    let project = Project::new();
    let folders = ["a", "a/b", "a/b/c", "x", "xx", "new/\"quoted\"\n\\", ".x"];
    for name in ["a/b/old", "a/b/c/old", "a/old", "x/old", "xx/x/old", "xxx"] {
        project.write(name, name);
    }
    let first = project.snapshot();
    let mut told = Vec::new();
    for folder in folders {
        for number in 0..20 {
            let name = format!("{folder}/{number}");
            project.write(&name, &name);
            told.push(name);
        }
    }
    project.assert_holds_after(&first, &told);
}

#[test]
fn what_is_gone_between_two_folders_with_many_changes_stays_gone() {
    let project = Project::new();
    project.write("a/b/gone", "1");
    project.write("a/b/c/old", "1");
    let first = project.snapshot();
    for name in ["a/b/gone", "a/b/c/old"] {
        fs::remove_file(project.work.join(name)).unwrap();
    }
    let mut told = vec!["a/b".to_owned()];
    for number in 0..MANY {
        project.write(format!("a/b/c/{number}"), format!("{number}"));
        project.write(format!("{number}"), format!("{number}"));
        told.push(number.to_string());
    }
    let files = project.objects_with_a_file();
    project.assert_holds_after(&first, &told);
    assert_eq!(project.objects_with_a_file(), files + 2);
}

#[test]
fn a_file_that_became_a_folder_with_many_files_is_stored_as_that() {
    let project = Project::new();
    project.write("many", "1");
    let first = project.snapshot();
    fs::remove_file(project.work.join("many")).unwrap();
    let told: Vec<_> = (0..MANY).map(|number| format!("many/{number}")).collect();
    for name in &told {
        project.write(name, name);
    }
    project.assert_holds_after(&first, &told);
}

#[cfg(target_os = "macos")]
#[test]
fn a_new_hidden_file_stays_hidden_in_a_folder_stored_in_other_letters() {
    let mut project = Project::new();
    project.write("Folder/a", "1");
    let first = project.snapshot();
    let folder = |name: &str| project.work.join(name);
    fs::rename(folder("Folder"), folder("moved")).unwrap();
    fs::rename(folder("moved"), folder("folder")).unwrap();
    project.write("folder/KEY", "1");
    fs::hard_link(folder("folder/KEY"), folder("folder/backup")).unwrap();
    project.coverage.hidden = vec![path("folder/key")];
    let id = project.changes(&first, &["folder"]);
    assert_eq!(project.names(&id), ["Folder/a", "Folder/backup"]);
    let left_out = [("Folder/KEY".to_owned(), LeftOutReason::Hidden)];
    assert_eq!(project.left_out(&id), left_out);
}

#[cfg(target_os = "macos")]
#[test]
fn a_new_file_told_in_two_spellings_is_stored_as_the_disk_lists_it() {
    let project = Project::new();
    let first = project.snapshot();
    project.write("Docs/Read", "1");
    let id = project.changes(&first, &["docs/read", "Docs/READ"]);
    assert_eq!(project.held(&id), project.on_disk());
}

#[cfg(target_os = "macos")]
#[test]
fn a_file_left_out_is_forgotten_under_another_spelling_too() {
    let mut project = Project::new();
    project.coverage.limits.file_bytes = 2;
    project.write("Folder/Big", "123");
    project.write("Folder/Other", "123");
    let first = project.snapshot();
    assert_eq!(project.left_out(&first).len(), 2);
    fs::remove_file(project.work.join("Folder/Big")).unwrap();
    project.write("Folder/Other", "1");
    let id = project.changes(&first, &["folder/big", "folder/other"]);
    assert_eq!(project.names(&id), ["Folder/Other"]);
    assert_eq!(project.left_out(&id), []);
}

#[cfg(target_os = "macos")]
#[test]
fn an_accented_file_stays_the_stored_one_in_either_form() {
    let project = Project::new();
    project.write("cafe\u{301}/re\u{301}sume\u{301}", "1");
    let first = project.snapshot();
    project.write("caf\u{e9}/r\u{e9}sum\u{e9}", "2");
    let id = project.changes(&first, &["caf\u{e9}/r\u{e9}sum\u{e9}"]);
    assert_eq!(project.held(&id), project.on_disk());
    fs::remove_dir_all(project.work.join("cafe\u{301}")).unwrap();
    let id = project.changes(&id, &["caf\u{e9}/r\u{e9}sum\u{e9}"]);
    assert_eq!(project.names(&id), [""; 0]);
}
