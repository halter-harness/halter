//! Tests that a look which is told what changed finds what a look everywhere would, and that it
//! looks everywhere when it can't be sure.

use halter_core::nested_git::search_memory::{SearchMemory, Since};
use halter_core::workspace_path::WorkspacePath;

use super::*;

/// A folder nobody tells of, which a look finds only when it looks everywhere.
const UNTOLD: &str = "work/untold/.git";

/// A project with one repository in it, and the places a session watches when its policy opens no
/// folder beside the workspace.
pub(crate) struct Watched {
    pub(crate) project: Project,
    pub(crate) places: WatchedPlaces,
}

impl Watched {
    pub(crate) fn new() -> Watched {
        let project = Project::new();
        project.repository("work/lib/.git", CLONED);
        let places = project.places_of_a_session();
        Watched { project, places }
    }

    /// What is there now, and what a look keeps for the next one.
    fn look(&self) -> (Repositories, Option<SearchMemory>) {
        let looked = self.project.ask(&whole(&self.places, WatchStep::Look));
        (looked.answer, looked.seen)
    }

    /// What is taken away when `command` changes the project and the watch tells of `told`, with
    /// what the undo keeps for the next look.
    fn undone(
        &self,
        told: &[&str],
        command: impl FnOnce(),
    ) -> (Vec<GitFinding>, Option<SearchMemory>) {
        let (before, seen) = self.look();
        assert!(seen.is_some(), "something can change without a word");
        command();
        let request = self.request(seen, told, WatchStep::Undo(before));
        let undone = self.project.ask::<GitFindings>(&request);
        assert_eq!(undone.answer.left, []);
        (undone.answer.undone, undone.seen)
    }

    /// A request for a step after a look that kept `seen`, when the watch tells of `told`.
    pub(crate) fn request(
        &self,
        seen: Option<SearchMemory>,
        told: &[&str],
        step: WatchStep,
    ) -> WatchRequest {
        let changed = told
            .iter()
            .map(|&path| WorkspacePath::new(path).expect("the test's paths are plain"));
        let changed: Vec<WorkspacePath> = changed.collect();
        WatchRequest {
            places: self.places.clone(),
            since: seen.map(|seen| Since { seen, changed }),
            known: Vec::new(),
            step,
        }
    }

    pub(crate) fn plant(&self, folder: &str) {
        self.project
            .repository(folder, &format!("{CLONED}{PLANTED}"));
    }

    /// Whether a look everywhere is taken when `command` changes the project and the watch tells of
    /// `told`.
    fn looks_everywhere(&self, told: &[&str], command: impl FnOnce()) -> bool {
        let (undone, _) = self.undone(told, || {
            self.plant(UNTOLD);
            command();
        });
        undone.contains(&found("untold", &["core.fsmonitor"]))
    }
}

/// The places that `seen` holds, in an order of their own.
fn places_in(seen: &SearchMemory) -> serde_json::Value {
    let mut places = serde_json::to_value(seen).expect("it is plain data");
    let parts = places.as_object_mut().expect("it has named parts");
    parts.retain(|name, _| !["folders", "names"].contains(&name.as_str()));
    for part in parts.values_mut() {
        if let Some(paths) = part.as_array_mut() {
            paths.sort_by_key(ToString::to_string);
        }
    }
    places
}

#[test]
fn only_the_changed_places_are_looked_in() {
    let watched = Watched::new();
    assert!(!watched.looks_everywhere(&["file"], || watched.project.write("work/file", "new")));
}

#[test]
fn what_a_command_planted_where_it_changed_something_is_found() {
    let watched = Watched::new();
    let project = &watched.project;
    project.repository_around("work/hub");
    fs::remove_file(project.path("work/hub/HEAD")).unwrap();
    project.write("work/hub/config", PLANTED);
    project.write("work/plain/file", "a file");
    project.repository("work/elsewhere/deep/hub", CLONED);
    let told = [
        "new",
        "new/deep",
        "hub/HEAD",
        "plain/.git",
        "gone",
        "lib/.git/config",
        "file",
        "file/below",
    ];
    let (mut undone, seen) = watched.undone(&told, || {
        watched.plant("work/new/deep/.git");
        project.write("work/hub/HEAD", "ref: refs/heads/main\n");
        project.write("work/plain/.git", "gitdir: ../elsewhere/deep/hub\n");
        project.write("work/lib/.git/config", &format!("{CLONED}{PLANTED}"));
        project.write("work/file", "a file");
    });
    undone.sort_by(|one, other| one.folder.cmp(&other.folder));
    let expected = [
        found("hub", &["core.fsmonitor"]),
        found("lib", &["core.fsmonitor"]),
        found("new/deep", &["core.fsmonitor"]),
        found("plain", &["the .git file that leads elsewhere"]),
    ];
    assert_eq!(undone, expected);
    // The next look goes on from all of it.
    let (_, everywhere) = watched.look();
    let mut everywhere = places_in(&everywhere.unwrap());
    let seen = places_in(&seen.unwrap());
    // The undo took the pointer away after its search.
    everywhere["leads"] = seen["leads"].clone();
    assert_eq!(seen, everywhere);
    assert_eq!(seen["leads"].as_array().unwrap().len(), 1);
}

#[test]
fn what_is_gone_is_not_looked_for_again() {
    let watched = Watched::new();
    let project = &watched.project;
    project.repository("work/moved/.git", CLONED);
    project.write("work/plain/.git", "gitdir: ../lib/.git\n");
    project.repository("work/hub", CLONED);
    project.write("work/removed/.git", "gitdir: ../lib/.git\n");
    project.write("work/kept/.git", "gitdir: ../lib/.git\n");
    let told = [
        "moved",
        "there",
        "plain/.git",
        "hub/HEAD",
        "removed",
        "removed/.git",
        "kept/file",
    ];
    let (undone, seen) = watched.undone(&told, || {
        fs::rename(project.path("work/moved"), project.path("work/there")).unwrap();
        fs::remove_file(project.path("work/plain/.git")).unwrap();
        fs::remove_file(project.path("work/hub/HEAD")).unwrap();
        fs::remove_dir_all(project.path("work/removed")).unwrap();
        project.write("work/kept/file", "new");
    });
    assert_eq!(undone, []);
    let (_, everywhere) = watched.look();
    assert_eq!(places_in(&seen.unwrap()), places_in(&everywhere.unwrap()));
}

#[test]
fn a_change_inside_a_git_folder_is_found_without_a_word_of_it() {
    let watched = Watched::new();
    let project = &watched.project;
    fs::create_dir_all(project.path("work/bare/.git/kept")).unwrap();
    let (undone, _) = watched.undone(&[], || {
        project.write("work/lib/.git/hooks/pre-commit", "planted");
        watched.plant("work/lib/.git/modules/part");
        watched.plant("work/bare/.git/kept/hub");
    });
    let expected = [
        found("bare/.git/kept/hub", &["core.fsmonitor"]),
        found("lib", &["hooks/pre-commit"]),
        found("lib/.git/modules/part", &["core.fsmonitor"]),
    ];
    assert_eq!(undone, expected);
}

#[test]
fn a_write_through_a_files_second_name_is_found_without_a_word_of_it() {
    let watched = Watched::new();
    let project = &watched.project;
    project.repository("work/hub", CLONED);
    project.write("work/plain/.git", "gitdir: ../lib/.git\n");
    fs::hard_link(project.path("work/hub/config"), project.path("work/config")).unwrap();
    fs::hard_link(
        project.path("work/plain/.git"),
        project.path("work/pointer"),
    )
    .unwrap();
    // A repository in the session's own folder counts once something leads there.
    watched.plant("home/cache/made");
    let cache = project.path("home/cache/made").display().to_string();
    let (undone, _) = watched.undone(&["config", "pointer"], || {
        project.write("work/config", &format!("{CLONED}{PLANTED}"));
        project.write("work/pointer", &format!("gitdir: {cache}\n"));
        project.write("home/cache/made/hooks/pre-commit", "planted");
    });
    assert!(
        undone.contains(&found("hub", &["core.fsmonitor"])),
        "{undone:?}"
    );
    let names = ["the .git file that leads elsewhere"];
    assert!(undone.contains(&found("plain", &names)), "{undone:?}");
    let led = undone
        .iter()
        .any(|found| found.folder.contains("cache/made"));
    assert!(led, "{undone:?}");
}

#[test]
fn a_new_link_has_everything_looked_at() {
    type Command = fn(&Project);
    let commands: [(&str, Command); 3] = [
        ("link", |project| {
            symlink("lib", project.path("work/link")).unwrap();
        }),
        ("new", |project| {
            fs::create_dir_all(project.path("work/new/deep")).unwrap();
            symlink("lib", project.path("work/new/deep/link")).unwrap();
        }),
        // Nobody tells of that one.
        ("file", |project| {
            symlink("../HEAD", project.path("work/lib/.git/refs/link")).unwrap();
        }),
    ];
    for (told, command) in commands {
        let watched = Watched::new();
        assert!(
            watched.looks_everywhere(&[told], || command(&watched.project)),
            "{told}"
        );
    }
}

#[test]
fn an_older_link_beside_a_change_has_nothing_more_looked_at() {
    let watched = Watched::new();
    let project = &watched.project;
    symlink("lib", project.path("work/link")).unwrap();
    assert!(!watched.looks_everywhere(&["file"], || project.write("work/file", "new")));
}

#[test]
fn everything_is_looked_at_once_the_link_that_led_to_the_sessions_folders_is_gone() {
    let watched = Watched::new();
    let project = &watched.project;
    symlink("../../home/cache", project.path("work/lib/link")).unwrap();
    assert!(!watched.looks_everywhere(&["file"], || {}));
    let watched = Watched::new();
    let project = &watched.project;
    symlink("../../home/cache", project.path("work/lib/link")).unwrap();
    assert!(watched.looks_everywhere(&["lib/link"], || {
        fs::remove_file(project.path("work/lib/link")).unwrap();
    }));
}

#[test]
fn a_lead_that_is_a_link_to_a_file_still_leads_to_the_sessions_folders() {
    for lead in ["plain/.git", "hub/commondir"] {
        let watched = Watched::new();
        let project = &watched.project;
        project.write("work/plain/pointer", "gitdir: ../lib/.git\n");
        project.repository("work/hub", CLONED);
        project.write("work/hub/pointer", "../lib/.git\n");
        symlink("pointer", project.path("work").join(lead)).unwrap();
        assert!(!watched.looks_everywhere(&["file"], || {}), "{lead}");
    }
}

#[test]
fn a_repository_in_the_sessions_folders_is_found_while_an_older_link_leads_there() {
    let watched = Watched::new();
    let project = &watched.project;
    symlink("../home/cache", project.path("work/link")).unwrap();
    let (undone, _) = watched.undone(&[], || watched.plant("home/cache/made/.git"));
    assert_eq!(undone.len(), 1, "{undone:?}");
}

#[test]
fn a_folder_that_was_closed_to_its_owner_has_everything_looked_at() {
    // It was opened for the look, and nobody tells of what changes in such a folder.
    for mode in [0o300, 0o000] {
        let watched = Watched::new();
        let project = &watched.project;
        fs::create_dir_all(project.path("work/shut")).unwrap();
        let shut = Permissions::from_mode(mode);
        let shut = || fs::set_permissions(project.path("work/shut"), shut.clone()).unwrap();
        assert!(watched.looks_everywhere(&["shut"], shut), "{mode:o}");
        assert_eq!(watched.look().1, None, "{mode:o}");
        fs::set_permissions(project.path("work/shut"), Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn a_look_at_a_changed_place_in_a_closed_folder_leaves_nothing_to_go_on_from() {
    let watched = Watched::new();
    let project = &watched.project;
    fs::create_dir_all(project.path("work/shut/inside")).unwrap();
    let set = |mode| {
        let mode = Permissions::from_mode(mode);
        fs::set_permissions(project.path("work/shut"), mode).unwrap();
    };
    let (_, seen) = watched.look();
    // Its names can be listed and nothing in it can be used.
    set(0o400);
    let request = watched.request(seen, &["shut/inside"], WatchStep::Look);
    let looked = project.ask::<Repositories>(&request);
    set(0o700);
    // The look found a folder that it can't say anything of.
    assert_eq!(looked.seen, None);
}

#[test]
fn a_search_counts_the_folders_and_the_names_there_are() {
    let watched = Watched::new();
    let counted = |seen: SearchMemory| (seen.folders, seen.names);
    let look = || counted(watched.look().1.unwrap());
    let (folders, names) = look();
    for folder in 0..600 {
        fs::create_dir_all(watched.project.path(&format!("work/many/{folder}"))).unwrap();
    }
    watched.project.write("work/many/0/file", "");
    let with_new = (folders + 601, names + 602);
    assert_eq!(look(), with_new);
    let (_, seen) = watched.undone(&["file"], || {});
    assert_eq!(counted(seen.unwrap()), with_new);
}

#[test]
fn a_look_that_searched_a_folder_beside_the_workspace_leaves_nothing_to_go_on_from() {
    let mut watched = Watched::new();
    assert!(watched.look().1.is_some());
    watched.places = watched.project.places();
    assert_eq!(watched.look().1, None);
}

#[test]
fn a_closed_folder_around_the_workspace_closes_nothing_in_it() {
    let mut watched = Watched::new();
    let around = watched.project.path("work").parent().unwrap().to_owned();
    watched.places.closed.push(around);
    let (undone, _) = watched.undone(&["new"], || {
        watched.plant("work/new/.git");
        watched
            .project
            .write("work/lib/.git/hooks/pre-commit", "planted");
    });
    let expected = [
        found("lib", &["hooks/pre-commit"]),
        found("new", &["core.fsmonitor"]),
    ];
    assert_eq!(undone, expected);
}

#[test]
fn the_links_are_told_after_a_look_everywhere() {
    let watched = Watched::new();
    let project = &watched.project;
    fs::create_dir_all(project.path("work/deep")).unwrap();
    symlink("lib", project.path("work/link")).unwrap();
    symlink("../lib", project.path("work/deep/link")).unwrap();
    let places = &watched.places;
    let looked = project.ask::<Repositories>(&whole(places, WatchStep::Look));
    let links = ["deep/link", "link"].map(|link| WorkspacePath::new(link).unwrap());
    let mut told = looked.links.unwrap();
    told.sort();
    assert_eq!(told, links);
    let again = watched.request(looked.seen, &["file"], WatchStep::Look);
    assert_eq!(project.ask::<Repositories>(&again).links, None);
}

#[test]
fn a_look_that_found_a_link_in_a_git_folder_leaves_nothing_to_go_on_from() {
    let watched = Watched::new();
    let link = watched.project.path("work/lib/.git/refs/link");
    symlink("../HEAD", &link).unwrap();
    assert_eq!(watched.look().1, None);
    fs::remove_file(link).unwrap();
    assert!(watched.look().1.is_some());
}

#[test]
fn a_change_where_no_command_can_write_is_not_looked_at() {
    let mut watched = Watched::new();
    watched
        .places
        .closed
        .push(watched.project.path("work/closed"));
    watched
        .places
        .closed
        .push(watched.project.path("work/lib/.git/modules"));
    let told = ["closed/new", "closed", "closed/hub/HEAD"];
    let (undone, seen) = watched.undone(&told, || {
        watched.plant("work/closed/new/.git");
        watched.plant("work/closed/hub");
        watched.plant("work/lib/.git/modules/part");
    });
    assert_eq!(undone, []);
    let (_, everywhere) = watched.look();
    assert_eq!(places_in(&seen.unwrap()), places_in(&everywhere.unwrap()));
}
