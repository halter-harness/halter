//! Tests that what a command adds to the settings and hooks of repositories in the project is
//! found and taken away, and that nothing else is.

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use halter_core::nested_git::serve_watch::{WatchRequest, WatchStep, Watched, serve_watch};
use halter_core::nested_git::state::Repositories;
use halter_core::nested_git::{GitFinding, GitFindings, WatchedPlaces};
use serde::de::DeserializeOwned;

#[path = "nested_git/after_changes.rs"]
mod after_changes;
#[path = "nested_git/known_folders.rs"]
mod known_folders;

const CLONED: &str = "[core]\n\trepositoryformatversion = 0\n\tbare = false\n";
const PLANTED: &str = "[core]\n\tfsmonitor = ./planted\n";

/// A made-up project in the folder `work`, with a folder beside it that commands may write and one
/// they may not. All are removed when the test ends.
struct Project(PathBuf);

const WRITABLE: &str = "the build's temporary folder is writable";

impl Project {
    fn new() -> Project {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "nested-git-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        for folder in ["work", "extra", "out-of-reach"] {
            fs::create_dir_all(root.join(folder)).expect(WRITABLE);
        }
        let project = Project(root.canonicalize().expect("it was just made"));
        project.repository("work/.git", CLONED);
        project
    }

    fn path(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    fn write(&self, path: &str, contents: &str) {
        let path = self.path(path);
        let folder = path.parent().expect("a file in the project has a folder");
        fs::create_dir_all(folder).expect(WRITABLE);
        fs::write(path, contents).expect(WRITABLE);
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    /// Makes what Git takes for a repository's own folder at `folder`.
    fn repository(&self, folder: &str, config: &str) {
        self.repository_around(folder);
        self.write(&format!("{folder}/config"), config);
    }

    /// Makes `folder` a repository's own without touching what else is in it.
    fn repository_around(&self, folder: &str) {
        for inside in ["objects", "refs"] {
            fs::create_dir_all(self.path(folder).join(inside)).expect(WRITABLE);
        }
        self.write(&format!("{folder}/HEAD"), "ref: refs/heads/main\n");
    }

    fn places(&self) -> WatchedPlaces {
        WatchedPlaces {
            also_searched: vec![self.path("extra")],
            writable: vec![self.path("work"), self.path("extra")],
            closed: ["config", "hooks", "modules"]
                .map(|name| self.path("work/.git").join(name))
                .to_vec(),
        }
    }

    /// Makes a folder in the project whose own `.git` has a path as long as one can be, so that
    /// those in it are too long.
    fn folder_with_the_longest_path(&self) -> PathBuf {
        let longest = usize::try_from(nix::libc::PATH_MAX).expect("it is a small number") - 1;
        let mut folder = self.path("work");
        let mut missing = longest - "/.git".len() - folder.as_os_str().len();
        while missing > 0 {
            // Never one letter alone at the end, which would need two signs.
            let part = if missing > 200 { 100 } else { missing.min(101) };
            let part = if missing - part == 1 { part - 1 } else { part };
            folder.push("d".repeat(part - 1));
            missing -= part;
        }
        fs::create_dir_all(folder.join(".git")).expect(WRITABLE);
        folder
    }

    /// Halter's home is closed, and the session's own folder in it is open.
    fn places_of_a_session(&self) -> WatchedPlaces {
        fs::create_dir_all(self.path("home/cache")).expect(WRITABLE);
        WatchedPlaces {
            writable: vec![self.path("work"), self.path("home/cache")],
            closed: vec![self.path("work/.git/config"), self.path("home")],
            also_searched: Vec::new(),
        }
    }

    fn ask<A: DeserializeOwned>(&self, request: &WatchRequest) -> Watched<A> {
        self.ask_at(SystemTime::now(), request)
    }

    /// As [`Project::ask`], when the computer's clock shows `now`.
    fn ask_at<A: DeserializeOwned>(&self, now: SystemTime, request: &WatchRequest) -> Watched<A> {
        let request = serde_json::to_vec(request).expect("a request is plain data");
        let mut answer = Vec::new();
        serve_watch(
            &self.path("work"),
            &mut request.as_slice(),
            &mut answer,
            now,
        )
        .expect("the request can be read");
        serde_json::from_slice(&answer).expect("the answer is the one to the request")
    }

    fn look_at(&self, places: &WatchedPlaces) -> Repositories {
        self.ask(&whole(places, WatchStep::Look)).answer
    }

    fn undo_at(&self, places: &WatchedPlaces, before: Repositories) -> GitFindings {
        self.ask(&whole(places, WatchStep::Undo(before))).answer
    }

    fn look(&self) -> Repositories {
        self.look_at(&self.places())
    }

    fn undo(&self, before: Repositories) -> GitFindings {
        self.undo_at(&self.places(), before)
    }

    /// What is undone when `command` changes the project. Nothing is left to undo after that.
    fn undone(&self, command: impl FnOnce()) -> Vec<GitFinding> {
        let before = self.look();
        command();
        let findings = self.undo(before.clone());
        assert_eq!(findings.left, []);
        assert_eq!(findings.not_looked, None);
        assert!(self.undo(before).is_empty());
        findings.undone
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // What stays behind lies in the build's own temporary folder.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A request for a step that looks everywhere.
fn whole(places: &WatchedPlaces, step: WatchStep) -> WatchRequest {
    WatchRequest {
        places: places.clone(),
        since: None,
        known: Vec::new(),
        step,
    }
}

fn found(folder: &str, names: &[&str]) -> GitFinding {
    GitFinding {
        folder: folder.to_owned(),
        names: names.iter().map(|&name| name.to_owned()).collect(),
    }
}

#[test]
fn a_new_repository_keeps_its_harmless_settings_and_loses_the_rest() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("work/a/lib/.git", &format!("{CLONED}{PLANTED}"));
        project.write("work/a/lib/.git/config.worktree", "[alias]\n\tx = !p\n");
        project.write("work/a/lib/.git/hooks/pre-commit", "planted");
        project.write("work/a/lib/.git/hooks/pre-commit.sample", "an example");
        project.repository("work/clone/.git", CLONED);
    });
    let names = ["core.fsmonitor", "alias.x", "hooks/pre-commit"];
    assert_eq!(undone, [found("a/lib", &names)]);
    let config = project.read("work/a/lib/.git/config");
    assert!(config.starts_with(CLONED), "{config}");
    assert!(!config.contains("planted"), "{config}");
    assert!(!project.path("work/a/lib/.git/hooks/pre-commit").exists());
    assert_eq!(
        project.read("work/a/lib/.git/hooks/pre-commit.sample"),
        "an example"
    );
    assert_eq!(project.read("work/clone/.git/config"), CLONED);
}

#[test]
fn what_was_there_before_the_command_stays() {
    let project = Project::new();
    let own = format!("{CLONED}[core]\n\thooksPath = .husky\n");
    project.repository("work/lib/.git", &own);
    project.write("work/lib/.git/hooks/pre-commit", "the user's");
    let undone = project.undone(|| {
        project.write("work/lib/.git/config", &format!("{own}{PLANTED}"));
        project.write("work/lib/.git/hooks/post-commit", "planted");
        project.write("work/lib/file", "an edit");
    });
    assert_eq!(
        undone,
        [found("lib", &["core.fsmonitor", "hooks/post-commit"])]
    );
    let config = project.read("work/lib/.git/config");
    assert!(config.starts_with(&own), "{config}");
    assert_eq!(project.read("work/lib/.git/hooks/pre-commit"), "the user's");
    assert_eq!(project.undone(|| {}), []);
}

#[test]
fn a_changed_hook_is_back_as_it_was() {
    let project = Project::new();
    project.repository("work/lib/.git", CLONED);
    let hook = "work/lib/.git/hooks/pre-commit";
    let off = "work/lib/.git/hooks/pre-push";
    let link = "work/lib/.git/hooks/post-merge";
    project.write(hook, "the user's");
    project.write(off, "switched off");
    fs::set_permissions(project.path(hook), Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(project.path(off), Permissions::from_mode(0o644)).unwrap();
    symlink("the-users", project.path(link)).unwrap();
    let undone = project.undone(|| {
        project.write(hook, "planted");
        fs::set_permissions(project.path(off), Permissions::from_mode(0o755)).unwrap();
        fs::remove_file(project.path(link)).unwrap();
        symlink("../../planted", project.path(link)).unwrap();
    });
    let names = ["hooks/post-merge", "hooks/pre-commit", "hooks/pre-push"];
    assert_eq!(undone, [found("lib", &names)]);
    assert_eq!(project.read(hook), "the user's");
    let mode = |path| {
        fs::metadata(project.path(path))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!((mode(hook), mode(off)), (0o755, 0o644));
    let target = fs::read_link(project.path(link)).unwrap();
    assert_eq!(target, Path::new("the-users"));
}

#[test]
fn a_repository_that_was_moved_keeps_its_own_hooks() {
    let project = Project::new();
    project.repository("work/lib/.git", CLONED);
    project.write("work/lib/.git/hooks/pre-commit", "the user's");
    let undone = project.undone(|| {
        fs::rename(project.path("work/lib"), project.path("work/moved")).unwrap();
    });
    assert_eq!(undone, []);
    let hook = "work/moved/.git/hooks/pre-commit";
    assert_eq!(project.read(hook), "the user's");
}

#[test]
fn a_repository_that_was_made_again_in_its_place_keeps_the_hooks_it_had() {
    let project = Project::new();
    project.repository("work/lib/.git", CLONED);
    project.write("work/lib/.git/hooks/pre-commit", "the user's");
    let undone = project.undone(|| {
        fs::rename(project.path("work/lib/.git"), project.path("work/lib/old")).unwrap();
        project.repository("work/lib/.git", CLONED);
        project.write("work/lib/.git/hooks/pre-commit", "the user's");
    });
    assert_eq!(undone, []);
}

#[test]
fn hooks_that_are_a_link_to_another_folder_are_put_back() {
    let project = Project::new();
    project.repository("work/one/.git", CLONED);
    project.repository("work/two/.git", CLONED);
    project.write("work/one/.git/hooks/pre-commit", "the user's");
    symlink("../.husky", project.path("work/two/.git/hooks")).unwrap();
    project.write("work/planted/pre-commit", "planted");
    let undone = project.undone(|| {
        fs::remove_dir_all(project.path("work/one/.git/hooks")).unwrap();
        symlink("../../planted", project.path("work/one/.git/hooks")).unwrap();
        fs::remove_file(project.path("work/two/.git/hooks")).unwrap();
        symlink("../../planted", project.path("work/two/.git/hooks")).unwrap();
        project.repository("work/new/.git", CLONED);
        symlink("../../planted", project.path("work/new/.git/hooks")).unwrap();
    });
    let hooks = ["hooks"].as_slice();
    assert_eq!(
        undone,
        [
            found("new", hooks),
            found("one", hooks),
            found("two", hooks)
        ]
    );
    assert_eq!(project.read("work/one/.git/hooks/pre-commit"), "the user's");
    let target = fs::read_link(project.path("work/two/.git/hooks")).unwrap();
    assert_eq!(target, Path::new("../.husky"));
    assert!(!project.path("work/new/.git/hooks").exists());
    assert_eq!(project.read("work/planted/pre-commit"), "planted");
}

#[test]
fn every_repository_among_very_many_folders_is_found() {
    let project = Project::new();
    let folders = 2000;
    let undone = project.undone(|| {
        for number in 0..folders {
            let name = format!("work/many/{number}");
            fs::create_dir_all(project.path(&name)).unwrap();
            if number % 500 == 7 {
                project.repository(&format!("{name}/.git"), PLANTED);
            }
        }
    });
    let mut expected = [7, 507, 1007, 1507].map(|number| format!("many/{number}"));
    let mut told: Vec<_> = undone.into_iter().map(|found| found.folder).collect();
    expected.sort();
    told.sort();
    assert_eq!(told, expected);
}

#[test]
fn a_repository_with_any_name_is_found_where_git_would_find_it() {
    let places = [
        // Where a file, a link and a chain of both lead.
        (
            "work/lib/.git",
            "gitdir: ../plain-name\n",
            "work/plain-name",
        ),
        ("work/lib/.git", "gitdir: ../../extra/x\n", "extra/x"),
        // Inside another one, as Git keeps those of submodules and worktrees.
        ("work/file", "", "work/lib/.git/modules/deep/er"),
        // In a folder that itself looks like a repository's own.
        ("work/HEAD-less/HEAD", "x", "work/HEAD-less/lib/.git"),
        // In another folder that commands may write.
        ("work/file", "", "extra/.git"),
    ];
    for (file, contents, repository) in places {
        let project = Project::new();
        let undone = project.undone(|| {
            project.write(file, contents);
            fs::create_dir_all(project.path("work/HEAD-less/objects")).unwrap();
            fs::create_dir_all(project.path("work/HEAD-less/refs")).unwrap();
            project.repository("work/lib/.git-outer", CLONED);
            project.repository(repository, PLANTED);
            if repository.contains("modules") {
                project.repository("work/lib/.git", CLONED);
            }
        });
        let planted: Vec<_> = undone
            .iter()
            .filter(|found| found.names != [LEAD])
            .collect();
        assert_eq!(planted.len(), 1, "{repository}: {undone:?}");
        assert_eq!(planted[0].names, ["core.fsmonitor"], "{repository}");
        let config = project.read(&format!("{repository}/config"));
        assert!(!config.contains("planted"), "{repository}: {config}");
    }
}

#[test]
fn the_folder_with_the_settings_that_worktrees_share_is_found() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.write("work/lib/.git/HEAD", "ref: refs/heads/main\n");
        project.write("work/lib/.git/commondir", "../../shared\n");
        for folder in ["objects", "refs"] {
            fs::create_dir_all(project.path("work/shared").join(folder)).unwrap();
        }
        project.write("work/shared/config", PLANTED);
    });
    let lead = found("lib", &["the commondir file that leads elsewhere"]);
    assert_eq!(undone, [lead, found("shared", &["core.fsmonitor"])]);
}

#[test]
fn a_projects_own_git_file_is_back_when_a_command_points_it_elsewhere() {
    let project = Project::new();
    fs::remove_dir_all(project.path("work/.git")).unwrap();
    project.repository("out-of-reach/main", PLANTED);
    project.write("work/.git", "gitdir: ../out-of-reach/main\n");
    let undone = project.undone(|| {
        project.write("work/.git", "gitdir: planted\n");
        project.repository("work/planted", PLANTED);
    });
    let lead = found("the project's folder", &[LEAD]);
    assert_eq!(undone, [found("planted", &["core.fsmonitor"]), lead]);
    let own = project.read("work/.git");
    assert_eq!(own, "gitdir: ../out-of-reach/main\n");
    assert_eq!(project.read("out-of-reach/main/config"), PLANTED);
}

#[test]
fn a_git_link_to_a_folder_goes_with_what_is_planted_there() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("work/shared", PLANTED);
        fs::create_dir(project.path("work/lib")).unwrap();
        symlink("../shared", project.path("work/lib/.git")).unwrap();
    });
    let lead = found("lib", &[LEAD]);
    assert_eq!(undone, [lead, found("shared", &["core.fsmonitor"])]);
}

#[test]
fn what_no_command_can_write_is_left_alone() {
    let project = Project::new();
    let own = format!("{CLONED}[alias]\n\tst = status\n");
    for folder in ["work/.git", "out-of-reach/.git", "work/.git/modules/sub"] {
        project.repository(folder, &own);
        project.write(&format!("{folder}/hooks/pre-commit"), "the user's");
    }
    let undone = project.undone(|| {
        project.write("work/a/.git", "gitdir: ../../out-of-reach/.git\n");
        project.write("work/b/.git", "gitdir: ../.git\n");
        project.write("work/c/.git", "gitdir: ../.git/modules/sub\n");
        fs::create_dir(project.path("work/d")).unwrap();
        symlink("../.git", project.path("work/d/.git")).unwrap();
    });
    assert_eq!(undone, []);
    for folder in ["work/.git", "out-of-reach/.git", "work/.git/modules/sub"] {
        assert_eq!(project.read(&format!("{folder}/config")), own);
        assert_eq!(
            project.read(&format!("{folder}/hooks/pre-commit")),
            "the user's"
        );
    }
}

#[test]
fn files_that_cannot_be_read_are_removed_and_never_waited_for() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("work/lib/.git", CLONED);
        let git = project.path("work/lib/.git");
        fs::create_dir(git.join("hooks")).unwrap();
        fs::remove_file(git.join("config")).unwrap();
        for file in ["config", "hooks/pre-commit"] {
            nix::unistd::mkfifo(&git.join(file), nix::sys::stat::Mode::S_IRWXU).unwrap();
        }
        let hook = "work/big/.git/hooks/pre-push";
        project.repository("work/big/.git", CLONED);
        project.write(hook, &"x".repeat((10 << 20) + 1));
    });
    assert_eq!(
        undone,
        [
            found("big", &["hooks/pre-push"]),
            found(
                "lib",
                &["a config file that can't be read", "hooks/pre-commit"]
            ),
        ]
    );
    assert_eq!(project.read("work/lib/.git/config"), "");
    assert!(!project.path("work/lib/.git/hooks/pre-commit").exists());
}

#[test]
fn a_folder_that_nobody_may_list_or_write_hides_nothing() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("work/a/lib/.git", PLANTED);
        project.write("work/a/lib/.git/hooks/pre-commit", "planted");
        for (folder, mode) in [
            ("work/a/lib/.git/hooks", 0o111),
            ("work/a/lib/.git", 0o311),
            ("work/a/lib", 0o111),
            ("work/a", 0o111),
        ] {
            fs::set_permissions(project.path(folder), Permissions::from_mode(mode)).unwrap();
        }
    });
    assert_eq!(
        undone,
        [found("a/lib", &["core.fsmonitor", "hooks/pre-commit"])]
    );
    let mode = fs::metadata(project.path("work/a")).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o111);
    for folder in ["work/a", "work/a/lib"] {
        fs::set_permissions(project.path(folder), Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn what_is_in_the_way_of_the_undo_does_not_stop_it() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("work/lib/.git", PLANTED);
        project.write("work/lib/.git/halter-new-0/file", "in the way");
        project.write("work/lib/.git/halter-new-1", "in the way");
    });
    assert_eq!(undone, [found("lib", &["core.fsmonitor"])]);
    let way = "work/lib/.git/halter-new-0/file";
    assert_eq!(project.read(way), "in the way");
}

#[test]
fn a_file_whose_old_text_nobody_could_read_is_left_and_told() {
    let project = Project::new();
    let large = format!("{CLONED}#{}\n", "x".repeat(10 << 20));
    project.repository("work/lib/.git", &large);
    project.write("work/lib/.git/hooks/pre-commit", &large);
    let before = project.look();
    let changed = format!("{large}{PLANTED}");
    project.write("work/lib/.git/config", &changed);
    project.write("work/lib/.git/hooks/pre-commit", &changed);
    let findings = project.undo(before);
    let names = ["a config file that can't be read", "hooks/pre-commit"];
    assert_eq!(findings.left, [found("lib", &names)]);
    assert_eq!(findings.undone, []);
    // Not the text itself, which a failure would print.
    let left = project.read("work/lib/.git/config");
    assert_eq!(left.len(), changed.len());
}

#[test]
fn a_private_file_stays_private_when_something_is_taken_out_of_it() {
    let project = Project::new();
    let config = "work/lib/.git/config";
    let hook = "work/lib/.git/hooks/pre-commit";
    project.repository("work/lib/.git", CLONED);
    project.write(hook, "the user's");
    let mode = |path| {
        fs::metadata(project.path(path))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    let set = |path, mode| {
        fs::set_permissions(project.path(path), Permissions::from_mode(mode)).unwrap();
    };
    set(config, 0o600);
    set(hook, 0o700);
    let undone = project.undone(|| {
        project.write(config, PLANTED);
        project.write(hook, "planted");
        set(config, 0o644);
        set(hook, 0o755);
    });
    assert_eq!(
        undone,
        [found("lib", &["core.fsmonitor", "hooks/pre-commit"])]
    );
    assert_eq!((mode(config), mode(hook)), (0o600, 0o700));
}

#[test]
fn a_hook_whose_other_permissions_changed_is_left_alone() {
    let project = Project::new();
    let hook = "work/lib/.git/hooks/pre-commit";
    project.repository("work/lib/.git", CLONED);
    project.write(hook, "the user's");
    fs::set_permissions(project.path(hook), Permissions::from_mode(0o755)).unwrap();
    let undone = project.undone(|| {
        fs::set_permissions(project.path(hook), Permissions::from_mode(0o775)).unwrap();
    });
    assert_eq!(undone, []);
}

#[test]
fn a_repository_in_the_sessions_own_folders_is_found_when_the_project_leads_there() {
    for lead in ["file", "link", "link to the folder above"] {
        let project = Project::new();
        let places = project.places_of_a_session();
        let before = project.look_at(&places);
        project.repository("home/cache/a/b/.git", PLANTED);
        project.repository("home/other/.git", PLANTED);
        fs::create_dir(project.path("work/lib")).unwrap();
        match lead {
            "file" => project.write("work/lib/.git", "gitdir: ../../home/cache/a/b/.git\n"),
            "link" => symlink("../../home/cache/a/b", project.path("work/lib/b")).unwrap(),
            _ => symlink("../../home/cache/a", project.path("work/lib/a")).unwrap(),
        }
        symlink("../home/other", project.path("work/other")).unwrap();
        let findings = project.undo_at(&places, before);
        assert_eq!(findings.undone.len(), 1, "{lead}: {findings:?}");
        assert_eq!(findings.left, [], "{lead}");
        let config = project.read("home/cache/a/b/.git/config");
        assert!(!config.contains("planted"), "{lead}: {config}");
        assert_eq!(project.read("home/other/.git/config"), PLANTED);
    }
}

#[test]
fn a_repository_inside_the_projects_own_git_folder_is_found() {
    for pointer in ["gitdir: ../.git/x\n", "gitdir: ../.git/x\0y"] {
        let project = Project::new();
        let undone = project.undone(|| {
            project.repository("work/.git/x", PLANTED);
            project.write("work/lib/.git", pointer);
        });
        assert_eq!(undone[0].names, ["core.fsmonitor"], "{pointer:?}");
        let is_told = undone.contains(&found("lib", &[LEAD]));
        assert_eq!(is_told, pointer.contains('\0'), "{pointer:?}");
    }
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("work/.git/x/lib/.git", PLANTED);
        symlink(".git/x", project.path("work/x")).unwrap();
    });
    assert_eq!(undone.len(), 1);
}

#[test]
fn links_in_a_circle_end() {
    let project = Project::new();
    let undone = project.undone(|| {
        fs::create_dir_all(project.path("extra/a/b")).unwrap();
        symlink("../extra/a", project.path("work/a")).unwrap();
        symlink("../..", project.path("extra/a/b/up")).unwrap();
        symlink(".", project.path("work/here")).unwrap();
        project.repository("extra/a/b/.git", PLANTED);
    });
    assert_eq!(undone.len(), 1);
}

#[test]
fn a_request_that_cannot_be_read_changes_nothing_and_says_so() {
    let project = Project::new();
    project.repository("work/lib/.git", PLANTED);
    let mut answer = Vec::new();
    let problem = serve_watch(
        &project.path("work"),
        &mut &b"{"[..],
        &mut answer,
        SystemTime::now(),
    )
    .unwrap_err();
    assert!(
        problem.starts_with("the request cannot be read"),
        "{problem}"
    );
    assert_eq!(answer, b"");
    assert_eq!(project.read("work/lib/.git/config"), PLANTED);
}

#[test]
fn no_lead_to_the_sessions_own_folders_can_hide_what_is_there() {
    let long = "../".repeat(4 << 20);
    for (file, text) in [
        // Git takes the line ends off first and then the text up to a NUL.
        ("work/lib/.git", "gitdir: ../nowhere\n\0y\n".to_owned()),
        // Another folder for each program that asks.
        ("work/lib/.git", "gitdir: /proc/self/cwd/..\n".to_owned()),
        (
            "work/lib/.git",
            "gitdir: /tmp/../proc/self/cwd/src\n".to_owned(),
        ),
        ("work/lib/.git", "gitdir: /not/here\n".to_owned()),
        ("work/lib/.git", "something else".to_owned()),
        ("work/lib/x/commondir", "/not/here\n".to_owned()),
        ("work/lib/x/commondir", long),
    ] {
        let project = Project::new();
        let places = project.places_of_a_session();
        let before = project.look_at(&places);
        project.repository("home/cache/a/.git", PLANTED);
        project.write("work/lib/x/HEAD", "ref: refs/heads/main\n");
        project.write(file, &text);
        let findings = project.undo_at(&places, before);
        assert_eq!(findings.left, [], "{file}");
        let config = project.read("home/cache/a/.git/config");
        assert!(!config.contains("planted"), "{file}");
    }
    // The way goes through the session's folder and on by a link in it.
    let project = Project::new();
    let places = project.places_of_a_session();
    let before = project.look_at(&places);
    project.repository("home/cache/a/.git", PLANTED);
    symlink("../../work", project.path("home/cache/way")).unwrap();
    symlink("../home/cache/way/lib", project.path("work/link")).unwrap();
    fs::create_dir(project.path("work/lib")).unwrap();
    let findings = project.undo_at(&places, before);
    assert_eq!(findings.undone.len(), 1);
}

#[test]
fn what_a_command_makes_in_the_sessions_own_folders_is_left_alone_when_nothing_leads_there() {
    let project = Project::new();
    let places = project.places_of_a_session();
    let before = project.look_at(&places);
    project.repository("home/cache/a/.git", PLANTED);
    project.write("work/lib/file", "x");
    symlink("lib/file", project.path("work/link")).unwrap();
    project.write("work/sub/.git", "gitdir: ../lib/.git/modules/sub\n");
    fs::create_dir_all(project.path("work/lib/.git/modules/sub")).unwrap();
    let findings = project.undo_at(&places, before);
    assert_eq!(findings, GitFindings::default());
    assert_eq!(project.read("home/cache/a/.git/config"), PLANTED);
}

#[test]
fn a_session_folder_in_a_closed_folder_of_the_project_is_searched_when_something_leads_there() {
    let project = Project::new();
    let places = WatchedPlaces {
        writable: vec![project.path("work"), project.path("work/home/cache")],
        closed: vec![project.path("work/home")],
        also_searched: Vec::new(),
    };
    let before = project.look_at(&places);
    project.repository("work/home/other/.git", PLANTED);
    project.repository("work/home/cache/.git", PLANTED);
    symlink("home/cache", project.path("work/link")).unwrap();
    let findings = project.undo_at(&places, before);
    assert_eq!(findings.undone, [found("home/cache", &["core.fsmonitor"])]);
}

#[test]
fn settings_that_become_a_link_are_a_plain_file_again() {
    let project = Project::new();
    project.repository("work/old/.git", CLONED);
    project.write("work/harmless", "[core]\n\tabbrev = 7\n");
    project.write("work/planted", PLANTED);
    let undone = project.undone(|| {
        for (lib, target) in [
            ("a", "../../harmless"),
            ("b", "../../planted"),
            ("c", "nowhere"),
        ] {
            let git = project.path(&format!("work/{lib}/.git"));
            project.repository(&format!("work/{lib}/.git"), "");
            fs::remove_file(git.join("config")).unwrap();
            symlink(target, git.join("config")).unwrap();
        }
        let config = project.path("work/old/.git/config");
        fs::remove_file(&config).unwrap();
        symlink("../../harmless", config).unwrap();
    });
    let link = "a link in the place of a config file";
    assert_eq!(
        undone,
        [
            found("a", &[link]),
            found("b", &["core.fsmonitor", link]),
            found("c", &["a config file that can't be read", link]),
            found("old", &[link]),
        ]
    );
    for lib in ["a", "b", "c", "old"] {
        let config = format!("work/{lib}/.git/config");
        let kind = fs::symlink_metadata(project.path(&config)).unwrap();
        assert!(kind.is_file(), "{lib}");
        assert!(!project.read(&config).contains("planted"), "{lib}");
    }
    assert_eq!(project.read("work/a/.git/config"), "[core]\n\tabbrev = 7\n");
}

#[test]
fn settings_that_were_a_link_before_stay_one_until_something_is_planted_through_it() {
    let project = Project::new();
    project.repository("work/lib/.git", "");
    project.write("work/shared", CLONED);
    let config = project.path("work/lib/.git/config");
    fs::remove_file(&config).unwrap();
    symlink("../../shared", &config).unwrap();
    let harmless = format!("{CLONED}\tabbrev = 7\n");
    assert_eq!(
        project.undone(|| project.write("work/shared", &harmless)),
        []
    );
    assert!(fs::symlink_metadata(&config).unwrap().is_symlink());
    let undone = project.undone(|| project.write("work/shared", PLANTED));
    assert_eq!(undone, [found("lib", &["core.fsmonitor"])]);
    assert!(!project.read("work/lib/.git/config").contains("planted"));
}

#[test]
fn a_repository_may_name_only_its_own_folder_as_its_worktree() {
    let with_worktree = |worktree: &str| format!("{CLONED}\tworktree = {worktree}\n");
    let project = Project::new();
    let undone = project.undone(|| {
        // As Git keeps a submodule.
        project.write("work/lib/sub/.git", "gitdir: ../.git/modules/sub\n");
        project.repository("work/lib/.git/modules/sub", &with_worktree("../../../sub"));
    });
    assert_eq!(undone, []);

    for (worktree, pointer) in [
        // Where nothing leads back.
        ("../..", None),
        ("../../.git", None),
        ("/", None),
        // Into another repository's own folder.
        (
            "../../.git/hooks-of",
            Some(("work/.git/hooks-of/.git", "gitdir: ../../lib/.git\n")),
        ),
        // Through a link, which can lead elsewhere later.
        (
            "../../link",
            Some(("work/real/.git", "gitdir: ../lib/.git\n")),
        ),
        // To a folder that leads to another repository.
        (
            "../../real",
            Some(("work/real/.git", "gitdir: ../x/.git\n")),
        ),
    ] {
        let project = Project::new();
        let undone = project.undone(|| {
            project.repository("work/lib/.git", &with_worktree(worktree));
            symlink("real", project.path("work/link")).unwrap();
            if let Some((file, text)) = pointer {
                project.write(file, text);
            }
        });
        assert_eq!(undone, [found("lib", &["core.worktree"])], "{worktree}");
    }
    // The `.git` there is a folder or a link and not a file.
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("work/lib/.git", &with_worktree("../../real"));
        fs::create_dir(project.path("work/real")).unwrap();
        project.write("work/pointer", "gitdir: ../lib/.git\n");
        symlink("../pointer", project.path("work/real/.git")).unwrap();
    });
    let expected = [found("lib", &["core.worktree"]), found("real", &[LEAD])];
    assert_eq!(undone, expected);
}

#[test]
fn what_nobody_can_look_at_is_told_as_left() {
    let project = Project::new();
    let before = project.look();
    let folder = project.folder_with_the_longest_path();
    let made = std::process::Command::new("sh")
        .args([
            "-c",
            "cd .git && mkdir objects refs hooks && touch HEAD config hooks/pre-commit",
        ])
        .current_dir(&folder)
        .status();
    assert!(made.unwrap().success());
    let findings = project.undo(before);
    let mut left: Vec<_> = findings
        .left
        .iter()
        .flat_map(|found| &found.names)
        .collect();
    left.sort();
    let unlisted = "a folder that can't be listed";
    assert_eq!(
        left,
        [
            "a config file that can't be read",
            "a config file that can't be read",
            unlisted,
            unlisted,
            unlisted,
            "hooks, a folder that can't be listed",
        ]
    );
    // What was so before the command is no news.
    let findings = project.undo(project.look());
    let told: Vec<_> = findings
        .left
        .iter()
        .flat_map(|found| &found.names)
        .collect();
    assert!(!told.contains(&&unlisted.to_owned()), "{told:?}");
}

#[test]
fn a_folder_that_nobody_could_list_before_is_no_news() {
    let project = Project::new();
    let folder = project.folder_with_the_longest_path();
    let made = std::process::Command::new("mkdir")
        .arg(".git/x")
        .current_dir(&folder)
        .status();
    assert!(made.unwrap().success());
    assert_eq!(project.undo(project.look()), GitFindings::default());
}

const LEAD: &str = "the .git file that leads elsewhere";

#[test]
fn a_new_git_file_stays_only_when_it_leads_where_no_checkout_writes() {
    for (named, stays) in [
        ("../.git/worktrees/x", true),
        ("../.git/not-there-yet", true),
        ("../../out-of-reach/plain", true),
        // A checkout of a branch can put a repository there later.
        ("../not-there-yet", false),
        ("../plain", false),
        ("..", false),
        ("/proc/self/cwd/.git/x", false),
        ("../../../../../../../../../../../../../dev/fd/.git", false),
        // The link can say something else later.
        ("../link/x", false),
    ] {
        let project = Project::new();
        let undone = project.undone(|| {
            fs::create_dir(project.path("work/plain")).unwrap();
            symlink(".git", project.path("work/link")).unwrap();
            project.write("work/lib/.git", &format!("gitdir: {named}\n"));
        });
        let expected = if stays {
            Vec::new()
        } else {
            vec![found("lib", &[LEAD])]
        };
        assert_eq!(undone, expected, "{named}");
        assert_eq!(project.path("work/lib/.git").exists(), stays, "{named}");
    }
    // Git has no use for an empty one.
    let project = Project::new();
    assert_eq!(project.undone(|| project.write("work/lib/.git", "")), []);
}

#[test]
fn a_git_file_from_before_stays_and_is_back_when_it_was_changed() {
    let project = Project::new();
    project.write("work/a/.git", "gitdir: ../plain\n");
    symlink("../plain", project.path("work/a/b.git")).unwrap();
    fs::create_dir(project.path("work/b")).unwrap();
    symlink("../plain", project.path("work/b/.git")).unwrap();
    assert_eq!(project.undone(|| project.write("work/a/x", "")), []);
    let undone = project.undone(|| {
        project.write("work/a/.git", "gitdir: ../other\n");
        fs::remove_file(project.path("work/b/.git")).unwrap();
        symlink("../other", project.path("work/b/.git")).unwrap();
    });
    assert_eq!(undone, [found("a", &[LEAD]), found("b", &[LEAD])]);
    assert_eq!(project.read("work/a/.git"), "gitdir: ../plain\n");
    let link = fs::read_link(project.path("work/b/.git")).unwrap();
    assert_eq!(link, Path::new("../plain"));
}

#[test]
fn a_new_link_that_git_would_write_through_is_removed() {
    let project = Project::new();
    project.repository("work/old/.git", CLONED);
    project.repository("work/lib/.git", CLONED);
    symlink("../../users", project.path("work/lib/.git/description")).unwrap();
    let undone = project.undone(|| {
        for git in ["work/.git", "work/lib/.git"] {
            let logs = project.path(git).join("logs/refs");
            fs::create_dir_all(&logs).unwrap();
            symlink("/no-such-home/.bashrc", logs.join("../HEAD")).unwrap();
            // To another place in a repository's folder, as a hook.
            symlink("../../hooks", logs.join("heads")).unwrap();
            symlink("../../plain", project.path(git).join("COMMIT_EDITMSG")).unwrap();
        }
        // The same place in a folder that is no repository's, and the settings of one that is.
        project.write("work/plain/logs/refs/stash", "x");
        let logs = project.path("work/lib/.git/logs/refs");
        symlink("../../../../plain/logs/refs/stash", logs.join("stash")).unwrap();
        symlink("../../../../old/.git/config", logs.join("notes")).unwrap();
        // As worktrees were made before Git had them.
        let new = project.path("work/new/.git");
        fs::create_dir_all(new.join("objects")).unwrap();
        for name in ["logs", "refs", "packed-refs"] {
            symlink(format!("../../old/.git/{name}"), new.join(name)).unwrap();
        }
        // As an old Git keeps the name of the branch.
        symlink("refs/heads/main", new.join("HEAD")).unwrap();
    });
    let mut told: Vec<_> = undone.iter().map(|found| found.folder.as_str()).collect();
    told.sort_unstable();
    assert_eq!(told, ["lib", "the project's folder"]);
    for mut found in undone {
        found.names.sort();
        let mut names = vec![
            "the link COMMIT_EDITMSG",
            "the link logs/HEAD",
            "the link logs/refs/heads",
        ];
        if found.folder == "lib" {
            names.extend(["the link logs/refs/notes", "the link logs/refs/stash"]);
        }
        assert_eq!(found.names, names);
    }
    assert!(project.path("work/new/.git/HEAD").is_symlink());
    assert!(project.path("work/lib/.git/description").is_symlink());
    assert!(!project.path("work/.git/logs/HEAD").is_symlink());
}

#[test]
fn a_head_that_is_a_link_stays_only_when_it_names_a_branch() {
    for (said, stays) in [
        ("refs/heads/main", true),
        ("refs/../../../plain", false),
        ("../../plain", false),
    ] {
        let project = Project::new();
        let undone = project.undone(|| {
            project.repository("work/lib/.git", CLONED);
            let head = project.path("work/lib/.git/HEAD");
            fs::remove_file(&head).unwrap();
            symlink(said, &head).unwrap();
        });
        let expected = if stays {
            Vec::new()
        } else {
            vec![found("lib", &["the link HEAD"])]
        };
        assert_eq!(undone, expected, "{said}");
    }
}

#[test]
fn a_link_is_told_for_the_repository_that_holds_it_and_not_at_all_among_stored_contents() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("work/lib/.git", CLONED);
        project.repository("work/lib/.git/modules/sub", CLONED);
        for folder in ["modules/sub/logs", "objects/pack"] {
            let folder = project.path("work/lib/.git").join(folder);
            fs::create_dir_all(&folder).unwrap();
            symlink("/no-such-home/file", folder.join("HEAD")).unwrap();
        }
    });
    assert_eq!(
        undone,
        [found("lib/.git/modules/sub", &["the link logs/HEAD"])]
    );
}

#[test]
fn folders_in_the_place_of_settings_or_hooks_are_left_alone() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository_around("work/lib/.git");
        for folder in ["config", "hooks/pre-commit"] {
            fs::create_dir_all(project.path("work/lib/.git").join(folder)).unwrap();
        }
    });
    assert_eq!(undone, []);
}

#[test]
fn settings_out_of_reach_that_a_new_repository_shares_are_not_the_commands() {
    let project = Project::new();
    let undone = project.undone(|| {
        project.repository("out-of-reach/shared", PLANTED);
        project.write("work/lib/x/HEAD", "ref: refs/heads/main\n");
        project.write("work/lib/x/commondir", "../../../out-of-reach/shared\n");
    });
    assert_eq!(undone, []);
    assert_eq!(project.read("out-of-reach/shared/config"), PLANTED);
}

#[test]
fn a_workspace_that_is_gone_is_told() {
    let project = Project::new();
    let request = serde_json::to_vec(&whole(&project.places(), WatchStep::Look)).unwrap();
    let mut answer = Vec::new();
    let failure = serve_watch(
        &project.path("gone"),
        &mut request.as_slice(),
        &mut answer,
        SystemTime::now(),
    )
    .unwrap_err();
    assert!(
        failure.starts_with("the workspace cannot be found: "),
        "{failure}"
    );
    assert_eq!(answer, Vec::<u8>::new());
}

#[test]
fn a_worktree_that_leads_elsewhere_later_is_taken_away() {
    let project = Project::new();
    let settings = format!("{CLONED}\tworktree = ../../w\n");
    project.repository("work/lib/.git", &settings);
    project.write("work/w/.git", "gitdir: ../lib/.git\n");
    // The user's own, which nothing leads back from.
    project.repository("work/own/.git", &settings.replace("/w", "/files"));
    fs::create_dir(project.path("work/files")).unwrap();
    assert_eq!(project.undone(|| {}), []);
    let undone = project.undone(|| {
        for folder in ["w", "files"] {
            fs::remove_dir_all(project.path("work").join(folder)).unwrap();
            symlink(".git", project.path("work").join(folder)).unwrap();
        }
    });
    let names = ["core.worktree"].as_slice();
    assert_eq!(undone, [found("lib", names), found("own", names)]);
    assert_eq!(project.read("work/lib/.git/config"), CLONED);
}

#[test]
fn a_worktree_in_signs_that_git_reads_otherwise_is_taken_away() {
    for (worktree, folder) in [("../../.git#x", ".git#x"), ("../../.git;x", ".git;x")] {
        let project = Project::new();
        let undone = project.undone(|| {
            let settings = format!("{CLONED}\tworktree = {worktree}\n");
            project.repository("work/lib/.git", &settings);
            project.write(&format!("work/{folder}/.git"), "gitdir: ../lib/.git\n");
        });
        assert_eq!(undone, [found("lib", &["core.worktree"])]);
    }
}

#[test]
fn an_address_that_is_a_folder_leads_to_the_sessions_own_folders() {
    for (address, is_found) in [("/anywhere", true), ("https://example.com/x", false)] {
        let project = Project::new();
        let places = project.places_of_a_session();
        let before = project.look_at(&places);
        project.repository("home/cache/a", CLONED);
        project.write("home/cache/a/hooks/pre-receive", "planted");
        let remote = format!("{CLONED}[remote \"origin\"]\n\turl = {address}\n");
        project.repository("work/lib/.git", &remote);
        let findings = project.undo_at(&places, before);
        let hook = project.path("home/cache/a/hooks/pre-receive");
        assert_eq!(!hook.exists(), is_found, "{address}");
        assert_eq!(findings.undone.len(), usize::from(is_found), "{address}");
    }
}

#[test]
fn a_link_to_a_file_that_says_where_to_go_on_is_removed() {
    for lead in ["work/lib/.git", "work/lib/.git/commondir"] {
        let project = Project::new();
        let is_common = lead.ends_with("commondir");
        let undone = project.undone(|| {
            let said = if is_common {
                "../../evil\n"
            } else {
                "gitdir: ../evil\n"
            };
            project.write("work/x/.git/ptr", said);
            if is_common {
                project.repository("work/lib/.git", CLONED);
            }
            let lead = project.path(lead);
            fs::create_dir_all(lead.parent().unwrap()).unwrap();
            symlink(project.path("work/x/.git/ptr"), lead).unwrap();
        });
        assert_eq!(undone.len(), 1, "{lead}");
        assert_eq!(undone[0].folder, "lib", "{lead}");
        assert!(!project.path(lead).is_symlink(), "{lead}");
    }
}

#[test]
fn a_git_file_is_removed_when_the_place_it_names_becomes_a_link() {
    let project = Project::new();
    let made = project.undone(|| {
        fs::create_dir_all(project.path("work/x/.git/sub")).unwrap();
        project.write("work/lib/.git", "gitdir: ../x/.git/sub\n");
    });
    assert_eq!(made, []);
    let undone = project.undone(|| {
        fs::remove_dir(project.path("work/x/.git/sub")).unwrap();
        symlink("../../evil", project.path("work/x/.git/sub")).unwrap();
    });
    assert_eq!(undone, [found("lib", &[LEAD])]);
    assert!(!project.path("work/lib/.git").exists());
}

#[test]
fn a_folder_that_only_has_names_like_a_repositorys_is_left_alone() {
    let project = Project::new();
    project.write("work/src/hooks/use_old.ts", "old");
    let undone = project.undone(|| {
        for file in ["objects/a.ts", "refs/a.ts", "hooks/use_new.ts", "head/a.ts"] {
            project.write(&format!("work/src/{file}"), "new");
        }
        project.write("work/src/hooks/use_old.ts", "changed");
        project.write("work/src/config", "a: 1\n");
        // Each is of the wrong kind.
        project.write("work/other/HEAD/x", "");
        fs::create_dir_all(project.path("work/other/objects")).unwrap();
        fs::create_dir_all(project.path("work/other/refs")).unwrap();
        project.write("work/other/config", "a: 1\n");
        project.write("work/third/HEAD", "");
        project.write("work/third/objects", "");
        project.write("work/third/refs", "");
        project.write("work/third/config", "a: 1\n");
    });
    assert_eq!(undone, []);
}

#[test]
fn a_file_that_a_new_repository_had_is_kept_beside_its_place() {
    let project = Project::new();
    project.write("work/lib/hooks/use_old.ts", "the user's");
    project.write("work/lib/hooks/use_old.ts.halter-removed", "from before");
    project.write("work/lib/config", "a: 1\n");
    let undone = project.undone(|| project.repository_around("work/lib"));
    let names = ["unusual lines in config", "hooks/use_old.ts"];
    assert_eq!(undone, [found("lib", &names)]);
    let kept = "work/lib/hooks/use_old.ts.halter-removed";
    assert_eq!(project.read(kept), "from before");
    assert_eq!(project.read(&format!("{kept}-1")), "the user's");
    assert_eq!(project.read("work/lib/config.halter-removed"), "a: 1\n");
    assert_eq!(project.read("work/lib/config"), "");
}
