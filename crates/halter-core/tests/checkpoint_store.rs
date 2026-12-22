//! Tests of the checkpoint store: where one may be, and what git may read and run on it.

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::checkpoint_store::StoreError;
use halter_core::checkpoint_store::git_program::{find_git, usable_version};
use halter_core::checkpoint_store::letter_case::ignores_letter_case;
use halter_core::checkpoint_store::serve_job::{JobLine, StoreJob, StorePaths, serve_job};
use halter_core::checkpoint_store::store_folder::{check_place, make_store_folder, prepare_store};
use halter_core::checkpoint_store::store_git::StoreGit;
use halter_core::checkpoint_store::store_lock::StoreLock;
use halter_core::checkpoint_store::user_repository::exclude_file;
use halter_core::checkpoint_store::workspace_git::WorkspaceGit;
use halter_core::clock::ManualClock;

/// A made-up project beside a made-up Halter home, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "checkpoint-store-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("work")).expect("the build's temporary folder is writable");
        Scratch(root)
    }

    fn work(&self) -> PathBuf {
        self.0.join("work")
    }

    fn store(&self) -> PathBuf {
        self.0.join("home/checkpoints/work-1")
    }

    fn write(&self, inside: &str, text: &str) -> PathBuf {
        let file = self.0.join(inside);
        let folder = file
            .parent()
            .expect("a file inside the scratch folder has a parent");
        fs::create_dir_all(folder).expect("the scratch folder is writable");
        fs::write(&file, text).expect("the scratch folder is writable");
        file
    }

    /// The git for this project's store, whose folder is made first.
    fn git(&self) -> StoreGit {
        make_store_folder(&self.store()).expect("the scratch folder is writable");
        let lock = File::create(self.store().join("lock")).expect("the store is writable");
        StoreGit::new(find_git().expect("git is installed"), self.store(), lock)
    }

    /// A store that is made and ready.
    fn prepared(&self) -> StoreGit {
        let git = self.git();
        prepare_store(&git).expect("the store can be made");
        git
    }

    /// The git of a store that is ready, for the project's files.
    fn on_work(&self) -> WorkspaceGit {
        WorkspaceGit::new(self.prepared(), self.work()).expect("the ignore files are read")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A folder left in the build's temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(git: &WorkspaceGit, arguments: &[&str]) -> String {
    let mut command = git.command().expect("the lock's file can be copied");
    let ended = command.args(arguments).output().expect("git starts");
    let said = String::from_utf8_lossy(&ended.stderr);
    assert!(ended.status.success(), "git {arguments:?}: {said}");
    String::from_utf8(ended.stdout).expect("the made-up names and contents are UTF-8")
}

/// Git as the user runs it, in the made-up project.
fn users_git(folder: &Path, arguments: &[&str]) {
    let ended = Command::new(find_git().expect("git is installed"))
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

#[test]
fn the_git_that_is_found_can_be_used() {
    let version = usable_version(&find_git().unwrap()).unwrap();
    assert!(
        version.starts_with(|first: char| first.is_ascii_digit()),
        "{version}"
    );
}

#[test]
fn a_program_that_cannot_run_is_named() {
    let error = usable_version(Path::new("/nonexistent/git")).unwrap_err();
    assert!(error.to_string().contains("/nonexistent/git"), "{error}");
}

#[test]
fn a_new_store_is_private_and_holds_no_hooks() {
    let scratch = Scratch::new();
    scratch.prepared();
    let mode = |folder: &Path| fs::metadata(folder).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&scratch.store()), 0o700);
    assert_eq!(mode(scratch.store().parent().unwrap()), 0o700);
    assert!(!scratch.store().join("hooks").exists());
}

#[test]
fn a_store_folder_open_to_others_is_closed() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.store()).unwrap();
    fs::set_permissions(scratch.store(), fs::Permissions::from_mode(0o755)).unwrap();
    make_store_folder(&scratch.store()).unwrap();
    let mode = fs::metadata(scratch.store()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn opening_a_store_again_keeps_what_it_holds_and_finishes_a_half_made_one() {
    let scratch = Scratch::new();
    let git = scratch.on_work();
    scratch.write("work/a.txt", "kept\n");
    run(&git, &["update-index", "--add", "a.txt"]);
    let tree = run(&git, &["write-tree"]);

    fs::remove_file(scratch.store().join("HEAD")).unwrap();
    fs::remove_file(scratch.store().join("info/attributes")).unwrap();
    scratch.prepared();

    assert_eq!(run(&git, &["write-tree"]), tree);
    assert_eq!(run(&git, &["cat-file", "blob", ":a.txt"]), "kept\n");
    assert!(scratch.store().join("info/attributes").exists());
}

#[test]
fn a_lock_file_a_killed_git_left_does_not_stop_the_next_one() {
    let scratch = Scratch::new();
    let git = scratch.on_work();
    scratch.write("work/a.txt", "a\n");
    let left = [
        "home/checkpoints/work-1/index.lock",
        "home/checkpoints/work-1/HEAD.lock",
        "home/checkpoints/work-1/config.lock",
        "home/checkpoints/work-1/packed-refs.lock",
        "home/checkpoints/work-1/refs/sessions/s1.lock",
    ]
    .map(|name| scratch.write(name, ""));
    let reference = scratch.write("home/checkpoints/work-1/refs/sessions/s1", "");

    scratch.prepared();

    for lock in left {
        assert!(!lock.exists(), "{}", lock.display());
    }
    assert!(reference.exists());
    run(&git, &["update-index", "--add", "a.txt"]);
}

#[test]
fn a_left_lock_file_that_cannot_be_removed_is_named() {
    let scratch = Scratch::new();
    let git = scratch.prepared();
    // A folder in the lock file's place stands in for a file that cannot be removed.
    let lock = scratch.store().join("index.lock");
    fs::create_dir(&lock).unwrap();
    let error = prepare_store(&git).unwrap_err().to_string();
    assert!(
        error.contains("cannot remove") && error.contains("index.lock"),
        "{error}"
    );
}

#[test]
fn changed_attributes_in_the_store_are_put_right_when_it_is_opened() {
    let scratch = Scratch::new();
    let git = scratch.prepared();
    let attributes = scratch.store().join("info/attributes");
    let right = fs::read_to_string(&attributes).unwrap();
    fs::write(&attributes, "* text\n").unwrap();
    prepare_store(&git).unwrap();
    assert_eq!(fs::read_to_string(&attributes).unwrap(), right);
}

#[test]
fn only_halters_settings_and_the_stores_own_reach_git() {
    let scratch = Scratch::new();
    let git = scratch.on_work();
    users_git(&scratch.work(), &["init", "--quiet"]);
    users_git(&scratch.work(), &["config", "core.pager", "less"]);
    let listed = run(&git, &["config", "--list", "--show-origin"]);
    for line in listed.lines() {
        let origin = line.split('\t').next().unwrap();
        assert!(
            origin == "command line:"
                || origin.starts_with("file:") && origin.ends_with("work-1/config"),
            "{line}"
        );
    }
    let names: Vec<_> = git
        .command()
        .unwrap()
        .get_envs()
        .map(|(name, _)| name.to_owned())
        .collect();
    for name in names {
        let name = name.to_string_lossy().into_owned();
        assert!(name.starts_with("GIT_") || name == "LC_ALL", "{name}");
    }
}

#[test]
fn a_program_named_in_settings_or_attributes_never_runs() {
    let scratch = Scratch::new();
    let git = scratch.on_work();
    let ran = scratch.0.join("ran");
    let script = scratch.write(
        "trap.sh",
        &format!("#!/bin/sh\ntouch {}\ncat\n", ran.display()),
    );
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let settings = format!(
        "[core]\n\tbare = true\n\tfsmonitor = {0}\n\thooksPath = {1}\n[filter \"trap\"]\n\tclean = {0}\n\tsmudge = {0}\n",
        script.display(),
        scratch.0.display(),
    );
    // Even the store's own settings file cannot name a program, so a stray one is harmless.
    fs::write(scratch.store().join("config"), &settings).unwrap();
    scratch.write("work/.gitattributes", "*.txt filter=trap\n");
    scratch.write("work/a.txt", "a\n");

    run(
        &git,
        &["ls-files", "-z", "-o", "-m", "-d", "--exclude-standard"],
    );
    run(&git, &["update-index", "--add", "a.txt", ".gitattributes"]);
    run(
        &git,
        &["ls-files", "-z", "-o", "-m", "-d", "--exclude-standard"],
    );

    assert!(!ran.exists());
    // Without Halter's environment and attributes the same files do start the program.
    fs::remove_file(scratch.store().join("info/attributes")).unwrap();
    let mut plain = Command::new(find_git().unwrap());
    plain
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_DIR", scratch.store())
        .env("GIT_WORK_TREE", scratch.work())
        .current_dir(scratch.work())
        .args(["hash-object", "-w", "a.txt"]);
    assert!(plain.output().unwrap().status.success());
    assert!(ran.exists());
}

#[test]
fn attribute_rules_in_the_workspace_do_not_change_the_stored_bytes() {
    let scratch = Scratch::new();
    let git = scratch.on_work();
    scratch.write(
        "work/.gitattributes",
        "*.win text eol=crlf\n*.c ident\n*.wide text working-tree-encoding=UTF-16LE\n",
    );
    let texts = [
        ("a.win", "one\r\ntwo\r\n"),
        ("b.c", "/* $Id: 1234 $ */\n"),
        ("c.wide", "a\0b\0\n\0"),
    ];
    for (name, text) in texts {
        scratch.write(&format!("work/{name}"), text);
        run(&git, &["update-index", "--add", name]);
        let stored = run(&git, &["cat-file", "blob", &format!(":{name}")]);
        assert_eq!(stored, text, "{name}");
    }
}

#[test]
fn a_name_another_system_reads_as_a_git_folder_is_stored() {
    let scratch = Scratch::new();
    let git = scratch.on_work();
    for name in ["git~1", ".git /f", ".g\u{200c}it/f"] {
        scratch.write(&format!("work/{name}"), "x");
        run(&git, &["update-index", "--add", name]);
        assert_eq!(run(&git, &["ls-files", name]), format!("{name}\n"));
    }
}

#[test]
fn the_store_stays_locked_while_a_git_still_runs() {
    let scratch = Scratch::new();
    scratch.prepared();
    let open = || File::open(scratch.store().join("lock")).unwrap();
    let held = open();
    held.try_lock().unwrap();
    let git = StoreGit::new(find_git().unwrap(), scratch.store(), held);
    // It waits for its input until the test closes it.
    let mut child = git
        .command()
        .unwrap()
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    drop(git);
    let is_locked = open().try_lock().is_err();
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(is_locked);
}

#[tokio::test]
async fn a_store_that_another_session_is_using_opens_at_once() {
    let scratch = Scratch::new();
    make_store_folder(&scratch.store()).unwrap();
    // Nobody moves this clock, so any wait would never end.
    let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
    let _held = StoreLock::take(&scratch.store(), &clock).await.unwrap();
    let paths = StorePaths {
        git: find_git().unwrap(),
        store: scratch.store(),
        workspace: scratch.work(),
    };
    let job = serde_json::to_vec(&StoreJob::Open).unwrap();
    let (mut input, mut answer) = (job.as_slice(), Vec::new());

    let serving = serve_job(&paths, &clock, &mut input, &mut answer);
    let served = tokio::time::timeout(Duration::from_secs(3), serving).await;

    assert_eq!(served.expect("it does not wait"), Ok(()));
    let answer: JobLine<Result<String, StoreError>> = serde_json::from_slice(&answer).unwrap();
    let version = usable_version(&find_git().unwrap()).unwrap();
    assert_eq!(answer, JobLine::Answer(Ok(version)));
}

#[test]
fn a_store_a_power_cut_left_half_written_works_again() {
    let scratch = Scratch::new();
    let git = scratch.on_work();
    for name in ["HEAD", "config"] {
        fs::write(scratch.store().join(name), "").unwrap();
    }
    scratch.prepared();
    assert_eq!(run(&git, &["ls-files"]), "");
}

#[test]
fn a_store_whose_head_holds_something_keeps_it() {
    let scratch = Scratch::new();
    scratch.prepared();
    let head = scratch.store().join("HEAD");
    fs::write(&head, "ref: refs/heads/other\n").unwrap();
    scratch.prepared();
    assert_eq!(
        fs::read_to_string(&head).unwrap(),
        "ref: refs/heads/other\n"
    );
}

#[test]
fn the_repositorys_own_ignore_file_is_honoured() {
    let scratch = Scratch::new();
    users_git(&scratch.work(), &["init", "--quiet"]);
    scratch.write("work/.git/info/exclude", "local.txt\n");
    scratch.write("work/local.txt", "");
    scratch.write("work/seen.txt", "");
    let listed = run(
        &scratch.on_work(),
        &["ls-files", "-o", "--exclude-standard"],
    );
    assert_eq!(listed, "seen.txt\n");
}

#[test]
fn a_linked_worktree_uses_the_ignore_file_of_its_main_repository() {
    let scratch = Scratch::new();
    let main = scratch.0.join("main");
    fs::create_dir_all(&main).unwrap();
    users_git(&main, &["init", "--quiet"]);
    scratch.write("main/.git/info/exclude", "");
    users_git(
        &main,
        &["commit", "--quiet", "--allow-empty", "-m", "Start"],
    );
    fs::remove_dir(scratch.work()).unwrap();
    users_git(&main, &["worktree", "add", "--quiet", "../work"]);
    assert_eq!(
        exclude_file(&scratch.work())
            .unwrap()
            .canonicalize()
            .unwrap(),
        main.join(".git/info/exclude").canonicalize().unwrap()
    );
}

#[test]
fn a_git_folder_pointer_that_names_nothing_is_not_followed() {
    let scratch = Scratch::new();
    let pointed_at = scratch.write("elsewhere/info/exclude", "");
    for text in ["", "gitdir: ", "gitdir: \n", "../elsewhere"] {
        scratch.write("work/.git", text);
        assert_eq!(exclude_file(&scratch.work()), None, "{text:?}");
    }
    scratch.write("work/.git", "gitdir: ../elsewhere\r\n");
    let found = exclude_file(&scratch.work()).unwrap();
    assert_eq!(
        found.canonicalize().unwrap(),
        pointed_at.canonicalize().unwrap()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_git_folder_pointer_may_hold_bytes_that_are_not_text() {
    use std::os::unix::ffi::OsStrExt;

    let scratch = Scratch::new();
    let folder = std::ffi::OsStr::from_bytes(b"caf\xe9/info");
    fs::create_dir_all(scratch.0.join(folder)).unwrap();
    fs::write(scratch.0.join(folder).join("exclude"), "").unwrap();
    fs::write(scratch.work().join(".git"), b"gitdir: ../caf\xe9\n").unwrap();
    assert!(exclude_file(&scratch.work()).is_some());
}

#[test]
fn a_named_pipe_in_place_of_the_ignore_file_is_not_given_to_git() {
    let scratch = Scratch::new();
    users_git(&scratch.work(), &["init", "--quiet"]);
    let file = scratch.write("work/.git/info/exclude", "");
    assert_eq!(exclude_file(&scratch.work()), Some(file.clone()));
    fs::remove_file(&file).unwrap();
    assert_eq!(exclude_file(&scratch.work()), None);
    let made = Command::new("mkfifo").arg(&file).status().unwrap();
    assert!(made.success());
    assert_eq!(exclude_file(&scratch.work()), None);
}

#[test]
fn letter_case_is_judged_by_a_name_inside_or_by_the_folders_own() {
    let scratch = Scratch::new();
    // The disk the tests run on decides the answer, and a second name shows what it is.
    let expected = scratch.0.join("WORK").exists();
    assert_eq!(ignores_letter_case(&scratch.work()), expected);
    scratch.write("work/1234", "");
    assert_eq!(ignores_letter_case(&scratch.work()), expected);
    scratch.write("work/Readme", "");
    assert_eq!(ignores_letter_case(&scratch.work()), expected);
}

#[test]
fn two_names_for_one_file_do_not_make_a_disk_that_ignores_letter_case() {
    let scratch = Scratch::new();
    let expected = scratch.0.join("WORK").exists();
    let file = scratch.write("work/a", "");
    // A disk that does ignore case refuses the second name.
    assert_eq!(
        fs::hard_link(&file, scratch.work().join("A")).is_err(),
        expected
    );
    assert_eq!(ignores_letter_case(&scratch.work()), expected);
}

#[test]
fn a_home_folder_the_disks_root_and_a_workspace_around_the_store_get_no_store() {
    let scratch = Scratch::new();
    let home = scratch.0.join("home");
    fs::create_dir_all(&home).unwrap();
    let check = |workspace: &Path, store: &Path| check_place(workspace, store, &home);
    let real = scratch.0.canonicalize().unwrap();

    // The store's own folder does not exist yet, nor does the one the `..` leaves.
    let roundabout = scratch.0.join("gone/../home/checkpoints/work-1");
    for store in [scratch.store(), roundabout] {
        assert_eq!(
            check(&scratch.work(), &store),
            Ok(real.join("home/checkpoints/work-1"))
        );
    }
    assert_eq!(
        check(Path::new("/"), &scratch.store()),
        Err(StoreError::DiskRoot)
    );
    assert_eq!(check(&home, &scratch.store()), Err(StoreError::HomeFolder));
    assert_eq!(
        check(&scratch.0, &scratch.store()),
        Err(StoreError::StoreInWorkspace)
    );
    // Through a link, the store lies in the workspace all the same.
    std::os::unix::fs::symlink(scratch.work(), scratch.0.join("link")).unwrap();
    assert_eq!(
        check(&scratch.work(), &scratch.0.join("link/checkpoints/x")),
        Err(StoreError::StoreInWorkspace)
    );
    let around = scratch.work().join("gone/../../work/x");
    assert_eq!(
        check(&scratch.work(), &around),
        Err(StoreError::StoreInWorkspace)
    );
    // A relative path starts from the folder the program runs in.
    assert_eq!(
        check(&std::env::current_dir().unwrap(), Path::new("gone/x")),
        Err(StoreError::StoreInWorkspace)
    );
    std::os::unix::fs::symlink(&home, scratch.0.join("home-link")).unwrap();
    assert_eq!(
        check(&scratch.0.join("home-link"), &scratch.store()),
        Err(StoreError::HomeFolder)
    );
}
