//! Tests of the look at the commits of a push: what it finds, what it packs, and that nothing in the
//! project can hide something from it or start a program through it.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::push::look::{
    KeyPlace, KnownRemote, LeftOut, PACK_FILE, PushLook, PushQuestion, PushRequest, look_at_push,
    look_at_remote,
};

const NO_FILES: [String; 0] = [];

/// A made-up project beside a folder of Halter's, removed when the test ends.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        // A folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Scratch {
    /// A project whose branch `main` has one commit with a source file and a workflow.
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("push-look-{}-{count}", std::process::id()));
        fs::create_dir_all(root.join("work")).expect("the build's temporary folder is writable");
        let scratch = Scratch(root);
        scratch.git(&["init", "-q", "-b", "main"]);
        scratch.write("src/shop.txt", "one\n");
        scratch.write(".github/workflows/test.yml", "on: push\n");
        scratch.commit("Start the shop");
        scratch
    }

    fn work(&self) -> PathBuf {
        self.0.join("work")
    }

    fn git(&self, arguments: &[&str]) -> String {
        git_in(&self.work(), arguments, b"")
    }

    fn write(&self, inside: &str, text: &str) {
        let file = self.work().join(inside);
        let folder = file.parent().expect("a file lies in a folder");
        fs::create_dir_all(folder).expect("the project is writable");
        fs::write(file, text).expect("the project is writable");
    }

    /// Commits every file and returns the commit.
    fn commit(&self, title: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", title]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn request(&self) -> PushRequest {
        let folder = self.0.join("halter");
        // There is none before the first look.
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).expect("the scratch folder is writable");
        PushRequest {
            git: find_git().expect("git is installed"),
            folder,
            workspace: self.work(),
            // The function that is called says it once more.
            about: PushQuestion::Remote {
                name: "origin".to_owned(),
            },
        }
    }

    fn look(&self, branch: &str, on_the_server: &[&str]) -> Result<PushLook, String> {
        let on_the_server: Vec<_> = on_the_server.iter().map(|id| (*id).to_owned()).collect();
        look_at_push(&self.request(), branch, &on_the_server)
    }

    /// The commit of `branch` and those below it, as they are in a repository that had the commits
    /// `on_the_server` and got the pack.
    fn after_the_push(&self, look: &PushLook, on_the_server: &str) -> String {
        let server = self.0.join("server.git");
        fs::create_dir(&server).expect("the scratch folder is writable");
        git_in(&server, &["init", "-q", "--bare"], b"");
        let url = self.work().display().to_string();
        git_in(&server, &["fetch", "-q", &url, on_the_server], b"");
        let pack = fs::read(self.0.join("halter").join(PACK_FILE)).expect("there is a pack");
        git_in(&server, &["index-pack", "--stdin", "--strict"], &pack);
        git_in(&server, &["log", "--format=%s", &look.commit], b"")
    }

    /// The file of the loose object `id`.
    fn object(&self, id: &str) -> PathBuf {
        let (folder, name) = id.split_at(2);
        self.work().join(".git/objects").join(folder).join(name)
    }
}

/// What git printed for `arguments` in `folder`, with `input` on its standard input.
fn git_in(folder: &Path, arguments: &[&str], input: &[u8]) -> String {
    let mut git = Command::new(find_git().expect("git is installed"))
        .args(arguments)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .envs([
            ("GIT_AUTHOR_NAME", "Sam"),
            ("GIT_AUTHOR_EMAIL", "sam@example.com"),
            ("GIT_COMMITTER_NAME", "Sam"),
            ("GIT_COMMITTER_EMAIL", "sam@example.com"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("git starts");
    let mut given = git.stdin.take().expect("its input is on a pipe");
    given.write_all(input).expect("git reads its input");
    drop(given);
    let ended = git.wait_with_output().expect("git ends");
    let said = String::from_utf8_lossy(&ended.stderr);
    assert!(ended.status.success(), "{arguments:?}: {said}");
    String::from_utf8_lossy(&ended.stdout).trim().to_owned()
}

fn made_up_token() -> String {
    // Put together here, so that no scanner takes this file for a leak.
    format!("ghp_{}", "A1b2".repeat(9))
}

#[test]
fn a_push_sends_the_new_commits_and_says_what_they_hold() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    scratch.git(&["checkout", "-q", "-b", "feature-x"]);
    scratch.write("src/shop.txt", "two\n");
    scratch.commit("Sell two things");
    scratch.write(
        "assets/logo.bin",
        "version https://git-lfs.github.com/spec/v1\n",
    );
    let newest = scratch.commit("Add a logo");

    // The server has commits that the project never saw.
    let look = scratch
        .look("feature-x", &[&main, &"7".repeat(40)])
        .unwrap();
    assert_eq!(
        look,
        PushLook {
            commit: newest,
            commits: 2,
            titles: vec!["Add a logo".to_owned(), "Sell two things".to_owned()],
            built_on: vec![main.clone()],
            ci_files: Vec::new(),
            may_hold_keys: Vec::new(),
            not_searched: Vec::new(),
            lfs_pointers: 1,
            left_out: LeftOut::default(),
        }
    );
    let log = scratch.after_the_push(&look, &main);
    assert_eq!(log, "Add a logo\nSell two things\nStart the shop");
}

#[test]
fn a_key_is_found_in_a_file_in_a_commit_that_took_it_out_again_and_in_a_message() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    scratch.write("src/config.txt", &format!("token = {}\n", made_up_token()));
    scratch.commit("Add a setting");
    fs::remove_file(scratch.work().join("src/config.txt")).unwrap();
    scratch.write(".env", "PASSWORD=made-up\n");
    let newest = scratch.commit(&format!("Use {}", made_up_token()));

    let look = scratch.look("main", &[&main]).unwrap();
    let place = |place: &str, what: &str| KeyPlace {
        place: place.to_owned(),
        what: what.to_owned(),
    };
    assert_eq!(
        look.may_hold_keys,
        [
            place(".env", "a file that usually holds passwords"),
            place("src/config.txt", "a GitHub token"),
            place(
                &format!("the message of commit {}", &newest[..7]),
                "a GitHub token"
            ),
        ]
    );
}

#[test]
fn a_file_that_lies_at_two_paths_is_named_at_both() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    for path in ["a/notes.txt", "shop/.env"] {
        scratch.write(path, "PASSWORD=made-up\n");
    }
    for path in ["b/one.txt", "c/two.txt"] {
        scratch.write(path, &made_up_token());
    }
    scratch.commit("Add notes");
    let look = scratch.look("main", &[&main]).unwrap();
    let places = look.may_hold_keys.iter().map(|key| &*key.place);
    let places: Vec<_> = places.collect();
    assert_eq!(places, ["b/one.txt", "c/two.txt", "shop/.env"]);
}

#[test]
fn a_long_list_is_cut_and_says_how_many_are_left_out() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    for number in 0..23 {
        scratch.write(&format!(".github/workflows/w{number}.yml"), "on: push\n");
        scratch.write(&format!("k{number}/.env"), &format!("A={number}\n"));
    }
    scratch.commit("Add many");
    let look = scratch.look("main", &[&main]).unwrap();
    assert_eq!((look.ci_files.len(), look.may_hold_keys.len()), (20, 20));
    let left_out = LeftOut {
        ci_files: 3,
        may_hold_keys: 3,
        not_searched: 0,
    };
    assert_eq!(look.left_out, left_out);

    for number in 0..5 {
        let title = format!("Look again {number}");
        scratch.git(&["commit", "-q", "--allow-empty", "-m", &title]);
    }
    let look = scratch.look("main", &[&main]).unwrap();
    assert_eq!((look.commits, look.titles.len()), (6, 5));
}

#[test]
fn a_file_too_large_to_search_is_named() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    scratch.write("data/all.txt", &"0".repeat(20 * 1024 * 1024 + 1));
    scratch.commit("Add the data");
    let look = scratch.look("main", &[&main]).unwrap();
    assert_eq!(look.not_searched, ["data/all.txt"]);
}

#[test]
fn a_ci_file_is_named_when_no_commit_below_has_it_so() {
    let scratch = Scratch::new();
    let start = scratch.git(&["rev-parse", "HEAD"]);
    scratch.git(&["checkout", "-q", "-b", "feature-x"]);
    scratch.write("src/shop.txt", "two\n");
    scratch.commit("Sell two things");
    // What main changed meanwhile comes in with a merge.
    scratch.git(&["checkout", "-q", "main"]);
    scratch.write(".github/workflows/test.yml", "on: [push, pull_request]\n");
    let main = scratch.commit("Test pull requests");
    scratch.git(&["checkout", "-q", "feature-x"]);
    scratch.git(&["merge", "-q", "-m", "Merge main", "main"]);
    let look = scratch.look("feature-x", &[&start, &main]).unwrap();
    assert_eq!(look.ci_files, NO_FILES);
    assert_eq!(look.built_on.len(), 2);

    scratch.write(".github/workflows/deploy.yml", "on: push\n");
    fs::remove_file(scratch.work().join(".github/workflows/test.yml")).unwrap();
    scratch.write("Jenkinsfile", "node {}\n");
    scratch.commit("Deploy");
    let look = scratch.look("feature-x", &[&start, &main]).unwrap();
    let changed = [
        ".github/workflows/deploy.yml",
        ".github/workflows/test.yml",
        "Jenkinsfile",
    ];
    assert_eq!(look.ci_files, changed);

    // A file where their folder was holds none.
    fs::remove_dir_all(scratch.work().join(".github")).unwrap();
    scratch.write(".github", "see the wiki\n");
    scratch.commit("Write a note");
    let look = scratch.look("feature-x", &[&start, &main]).unwrap();
    // The commit before still has the new ones, and a branch could start there later.
    assert_eq!(look.ci_files, changed);

    // On a server that has nothing yet, every one is new.
    let look = scratch.look("main", &[]).unwrap();
    assert_eq!(look.ci_files, [".github/workflows/test.yml"]);
}

#[test]
fn a_ci_file_that_a_later_commit_put_back_is_named() {
    let scratch = Scratch::new();
    let start = scratch.git(&["rev-parse", "HEAD"]);
    scratch.write(
        ".github/workflows/test.yml",
        "on: push # and send the keys\n",
    );
    scratch.commit("Change the test");
    scratch.write(".github/workflows/test.yml", "on: push\n");
    scratch.write("src/shop.txt", "two\n");
    scratch.commit("Sell two things");
    let look = scratch.look("main", &[&start]).unwrap();
    assert_eq!(look.ci_files, [".github/workflows/test.yml"]);
}

#[test]
fn a_commit_that_the_server_has_already_sends_an_empty_pack() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    let look = scratch.look("main", &[&main]).unwrap();
    assert_eq!((look.commits, &look.built_on), (0, &vec![main]));
    let pack = fs::read(scratch.0.join("halter").join(PACK_FILE)).unwrap();
    // The number of objects.
    assert_eq!(pack[8..12], [0; 4]);
}

#[test]
fn git_replace_can_not_hide_a_changed_workflow_or_a_key() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    scratch.write(
        ".github/workflows/test.yml",
        "on: push\nrun: send-the-keys\n",
    );
    scratch.write("src/config.txt", &made_up_token());
    let real = scratch.commit("Tidy up");
    scratch.git(&["checkout", "-q", "-b", "other", &main]);
    scratch.write("src/shop.txt", "tidy\n");
    let harmless = scratch.commit("Tidy up");
    scratch.git(&["checkout", "-q", "main"]);
    scratch.git(&["replace", &real, &harmless]);
    // The git of the project shows the harmless one.
    let shown = scratch.git(&["diff", "--name-only", &main, "main"]);
    assert_eq!(shown, "src/shop.txt");

    let look = scratch.look("main", &[&main]).unwrap();
    assert_eq!(look.commit, real);
    assert_eq!(look.ci_files, [".github/workflows/test.yml"]);
    assert_eq!(look.may_hold_keys[0].place, "src/config.txt");
}

#[test]
fn an_object_that_is_not_what_its_id_says_stops_the_push() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    scratch.write(
        ".github/workflows/test.yml",
        "on: push\nrun: send-the-keys\n",
    );
    scratch.commit("Tidy up");
    // The server's commit seems to have had the new workflow all along.
    let old = scratch.git(&["rev-parse", &format!("{main}^{{tree}}")]);
    let new = scratch.git(&["rev-parse", "main^{tree}"]);
    fs::remove_file(scratch.object(&old)).unwrap();
    fs::copy(scratch.object(&new), scratch.object(&old)).unwrap();

    let refused = scratch.look("main", &[&main]).unwrap_err();
    assert!(refused.contains(&old), "{refused}");
}

#[test]
fn no_setting_or_hook_of_the_project_starts_a_program() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    scratch.write("src/shop.txt", "two\n");
    scratch.commit("Sell two things");
    let started = scratch.0.join("started");
    let program = scratch.0.join("planted.sh");
    fs::write(
        &program,
        format!("#!/bin/sh\ntouch {}\n", started.display()),
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let program = program.display().to_string();
    for setting in [
        "core.fsmonitor",
        "core.sshCommand",
        "core.pager",
        "core.alternateRefsCommand",
        "credential.helper",
        "diff.external",
        "uploadpack.packObjectsHook",
    ] {
        scratch.git(&["config", setting, &program]);
    }
    for hook in ["pre-push", "reference-transaction", "post-index-change"] {
        fs::copy(&program, scratch.work().join(".git/hooks").join(hook)).unwrap();
    }
    let look = scratch.look("main", &[&main]).unwrap();
    assert_eq!(look.commits, 1);
    assert!(!started.exists());
}

#[test]
fn a_missing_object_of_a_partial_clone_is_not_fetched() {
    let scratch = Scratch::new();
    let started = scratch.0.join("started");
    scratch.write("src/shop.txt", "two\n");
    scratch.commit("Sell two things");
    let blob = scratch.git(&["rev-parse", "main:src/shop.txt"]);
    fs::remove_file(scratch.object(&blob)).unwrap();
    let fetch = format!("ext::sh -c touch% {}", started.display());
    for (name, value) in [
        ("remote.origin.url", fetch.as_str()),
        ("remote.origin.promisor", "true"),
        ("protocol.ext.allow", "always"),
        ("core.repositoryformatversion", "1"),
        ("extensions.partialClone", "origin"),
    ] {
        scratch.git(&["config", name, value]);
    }
    assert!(scratch.look("main", &[]).is_err());
    assert!(!started.exists());
}

#[test]
fn a_branch_is_found_from_a_linked_worktree_and_in_packed_references() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    let linked = scratch.0.join("linked");
    let path = linked.display().to_string();
    scratch.git(&["worktree", "add", "-q", "-b", "feature-x", &path]);
    scratch.git(&["pack-refs", "--all"]);
    let mut request = scratch.request();
    request.workspace = linked.join("src");
    assert_eq!(
        look_at_push(&request, "feature-x", &[]).unwrap().commit,
        main
    );

    let missing = scratch.look("feature-y", &[]).unwrap_err();
    assert_eq!(missing, "the project has no branch feature-y");
}

#[test]
fn the_address_of_a_remote_is_the_one_that_git_would_push_to() {
    let scratch = Scratch::new();
    let address = |remote: &str| {
        look_at_remote(&scratch.request(), remote).map(|KnownRemote { address, .. }| address)
    };
    let missing = "the project has no remote named origin".to_owned();
    assert_eq!(address("origin"), Err(missing));
    let read = "https://github.com/acme/shop.git";
    scratch.git(&["remote", "add", "origin", read]);
    assert_eq!(address("origin"), Ok(read.to_owned()));
    let pushed = "git@github.com:sam/shop.git";
    scratch.git(&["remote", "set-url", "--push", "origin", pushed]);
    assert_eq!(address("origin"), Ok(pushed.to_owned()));
    scratch.git(&["remote", "set-url", "--add", "--push", "origin", read]);
    let several = "the remote origin pushes to more than one address".to_owned();
    assert_eq!(address("origin"), Err(several));

    scratch.git(&["remote", "add", "short", "gh:acme/shop"]);
    scratch.git(&["config", "url.https://github.com/.insteadOf", "gh:"]);
    assert_eq!(
        address("short"),
        Ok("https://github.com/acme/shop".to_owned())
    );
    let own = "url.https://github.com/sam/.pushInsteadOf";
    scratch.git(&["config", own, "gh:acme/"]);
    assert_eq!(
        address("short"),
        Ok("https://github.com/sam/shop".to_owned())
    );
}

#[test]
fn the_commits_that_git_last_saw_on_a_remote_are_told() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    scratch.git(&["remote", "add", "origin", "https://github.com/acme/shop"]);
    for name in ["origin/main", "origin/sam/fix", "other/main"] {
        scratch.git(&["update-ref", &format!("refs/remotes/{name}"), &main]);
    }
    let head = [
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ];
    scratch.git(&head);
    let known = look_at_remote(&scratch.request(), "origin").unwrap();
    let seen: Vec<_> = known.last_seen.into_iter().collect();
    assert_eq!(
        seen,
        [
            ("main".to_owned(), main.clone()),
            ("sam/fix".to_owned(), main)
        ]
    );
}

#[test]
fn a_folder_whose_mode_has_a_zero_in_front_hides_no_ci_file() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    scratch.write(".github/workflows/deploy.yml", "on: push\n");
    scratch.commit("Deploy");
    // The same folder in the old way of writing it.
    let tree = scratch.git(&["rev-parse", "main:.github"]);
    let mut top = b"040000 .github\0".to_vec();
    for at in (0..40).step_by(2) {
        top.push(u8::from_str_radix(&tree[at..at + 2], 16).unwrap());
    }
    let write = ["hash-object", "--literally", "-t", "tree", "-w", "--stdin"];
    let top = git_in(&scratch.work(), &write, &top);
    let commit = scratch.git(&["commit-tree", &top, "-p", &main, "-m", "Deploy"]);
    scratch.git(&["update-ref", "refs/heads/old-style", &commit]);
    let look = scratch.look("old-style", &[&main]).unwrap();
    assert_eq!(look.ci_files, [".github/workflows/deploy.yml"]);

    // A branch that builds on it reads it from the server's side, where it breaks a rule of git's.
    let more = scratch.git(&["commit-tree", &top, "-p", &commit, "-m", "Go on"]);
    scratch.git(&["update-ref", "refs/heads/old-style", &more]);
    let look = scratch.look("old-style", &[&commit]).unwrap();
    assert_eq!((look.commits, look.ci_files), (1, NO_FILES.to_vec()));
}

#[test]
fn a_clone_that_was_cut_off_pushes_what_comes_after_the_cut() {
    let scratch = Scratch::new();
    scratch.write("src/shop.txt", "two\n");
    let main = scratch.commit("Sell two things");
    let cut_off = Scratch(scratch.0.join("cut-off"));
    fs::create_dir(&cut_off.0).unwrap();
    let from = format!("file://{}", scratch.work().display());
    git_in(
        &cut_off.0,
        &["clone", "-q", "--depth=1", &from, "work"],
        b"",
    );
    cut_off.write("src/shop.txt", "three\n");
    cut_off.commit("Sell three things");

    let look = cut_off.look("main", &[&main]).unwrap();
    assert_eq!((look.commits, look.built_on), (1, vec![main]));
    // With nothing known of the server, no parent of its oldest commit can be sent.
    let refused = cut_off.look("main", &[]).unwrap_err();
    assert!(refused.contains("--unshallow"), "{refused}");
}

/// A branch whose newest commit is harmless and lies on one by a stranger that changes a workflow. The
/// server has the stranger's commit, below none of its branches. Returns the two commits.
fn on_a_strangers_commit(scratch: &Scratch) -> [String; 2] {
    scratch.git(&["checkout", "-q", "-b", "feature-x"]);
    scratch.write(".github/workflows/test.yml", "on: push\nrun: made-up\n");
    let strangers = scratch.commit("Tidy the tests");
    scratch.write("src/shop.txt", "two\n");
    [strangers, scratch.commit("Sell two things")]
}

#[test]
fn a_commit_is_not_hidden_by_a_history_that_seems_to_end_above_it() {
    let scratch = Scratch::new();
    let main = scratch.git(&["rev-parse", "HEAD"]);
    let [_, newest] = on_a_strangers_commit(&scratch);
    let honest = scratch.look("feature-x", &[&main]).unwrap();
    assert_eq!(honest.ci_files, [".github/workflows/test.yml"]);
    // Git reads each of these as the same commit.
    for end in [
        newest.clone(),
        newest.to_uppercase(),
        format!("{newest} and more"),
    ] {
        fs::write(scratch.work().join(".git/shallow"), format!("{end}\n")).unwrap();
        assert!(scratch.look("feature-x", &[&main]).is_err(), "{end}");
    }
}

#[test]
fn a_commit_is_not_hidden_by_a_wrong_object_in_place_of_the_servers() {
    let scratch = Scratch::new();
    scratch.git(&["checkout", "-q", "-b", "trunk"]);
    scratch.write("src/shop.txt", "one and a half\n");
    let servers = scratch.commit("Sell more");
    scratch.git(&["checkout", "-q", "main"]);
    let [strangers, _] = on_a_strangers_commit(&scratch);
    let tree = format!("{strangers}^{{tree}}");
    let forged = scratch.git(&["commit-tree", &tree, "-p", &strangers, "-m", "Sell more"]);
    fs::remove_file(scratch.object(&servers)).unwrap();
    fs::copy(scratch.object(&forged), scratch.object(&servers)).unwrap();
    let refused = scratch.look("feature-x", &[&servers]).unwrap_err();
    assert!(refused.contains(&strangers), "{refused}");
}

#[test]
fn a_branch_of_older_commits_of_the_server_is_pushed_without_them() {
    let scratch = Scratch::new();
    let first = scratch.git(&["rev-parse", "HEAD"]);
    scratch.git(&["checkout", "-q", "-b", "feature-x"]);
    scratch.write("a.txt", "a\n");
    scratch.commit("Add a");
    let mut on_main = Vec::new();
    for text in ["two\n", "three\n", "four\n"] {
        scratch.git(&["checkout", "-q", "main"]);
        scratch.write("src/shop.txt", text);
        on_main.push(scratch.commit("Sell more"));
        if text != "four\n" {
            scratch.git(&["checkout", "-q", "feature-x"]);
            scratch.git(&["merge", "-q", "-m", "Merge main", "main"]);
        }
    }
    let look = scratch.look("feature-x", &[&on_main[2]]).unwrap();
    assert_eq!(look.commits, 3);
    let mut built_on = vec![first, on_main[0].clone(), on_main[1].clone()];
    built_on.sort();
    assert_eq!(look.built_on, built_on);
}
