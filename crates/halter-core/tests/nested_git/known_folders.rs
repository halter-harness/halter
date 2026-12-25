//! Tests that a look does not read a large folder again that is as it was, and that it finds all that
//! a command does to such a one.

use std::ffi::OsStr;
use std::fs::FileTimes;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::time::Duration;

use halter_core::nested_git::known_folders::KnownFolder;
use halter_core::nested_git::search_memory::SearchMemory;

use super::after_changes::Watched as Workspace;
use super::*;

/// A large folder like those of Git for objects.
const LARGE: &str = "work/lib/.git/objects/00";

/// What a look keeps for the next one.
type Kept = (Option<SearchMemory>, Vec<KnownFolder>);

/// A project with a repository whose folder `LARGE` holds the folder `inner` and 99 files.
struct Objects(Workspace);

impl Objects {
    fn new() -> Objects {
        let workspace = Workspace::new();
        fill(&workspace.project.path(LARGE), 99);
        fs::create_dir(workspace.project.path(LARGE).join("inner")).expect(WRITABLE);
        Objects(workspace)
    }

    fn path(&self, path: &str) -> PathBuf {
        self.0.project.path(path)
    }

    /// Looks everywhere an hour from now, when everything has been as it is for long. A change after
    /// it has another time on the disk.
    fn look(&self) -> (Repositories, Kept) {
        self.look_with(Vec::new())
    }

    fn look_with(&self, known: Vec<KnownFolder>) -> (Repositories, Kept) {
        let request = WatchRequest {
            known,
            ..whole(&self.0.places, WatchStep::Look)
        };
        let looked = self.0.project.ask_at(in_an_hour(), &request);
        self.let_the_disks_clock_move();
        (looked.answer, (looked.seen, looked.known))
    }

    /// The disk's clock moves in steps of some milliseconds.
    fn let_the_disks_clock_move(&self) {
        let file = self.path("clock");
        let time = || {
            fs::write(&file, "").expect(WRITABLE);
            let about = fs::metadata(&file).expect(WRITABLE);
            (about.ctime(), about.ctime_nsec())
        };
        let before = time();
        while time() == before {}
    }

    /// What is taken away when `command` changes the project, by an undo that looks everywhere and by
    /// one that is told of no change, which is all a watch says of these folders.
    fn undone(command: impl Fn(&Objects)) -> [Vec<GitFinding>; 2] {
        [false, true].map(|is_quick| {
            let objects = Objects::new();
            let (before, (seen, known)) = objects.look();
            assert_eq!(paths(&known), [objects.path(LARGE)]);
            command(&objects);
            let seen = seen.filter(|_| is_quick);
            let request = WatchRequest {
                known,
                ..objects.0.request(seen, &[], WatchStep::Undo(before))
            };
            let undone = objects
                .0
                .project
                .ask_at::<GitFindings>(in_an_hour(), &request);
            undone.answer.undone
        })
    }
}

fn in_an_hour() -> SystemTime {
    SystemTime::now() + Duration::from_secs(3600)
}

fn fill(folder: &Path, files: usize) {
    fs::create_dir_all(folder).expect(WRITABLE);
    for file in 0..files {
        fs::write(folder.join(file.to_string()), "").expect(WRITABLE);
    }
}

fn paths(known: &[KnownFolder]) -> Vec<PathBuf> {
    let path = |known: &KnownFolder| {
        let known = serde_json::to_value(known).expect("it is plain data");
        PathBuf::from(known["path"].as_str().expect("a path is text"))
    };
    known.iter().map(path).collect()
}

/// The same with another number of names, which shows whether it was gone by.
fn with_names(known: &[KnownFolder], names: usize) -> Vec<KnownFolder> {
    let change = |known: &KnownFolder| {
        let mut known = serde_json::to_value(known).expect("it is plain data");
        known["names"] = names.into();
        serde_json::from_value(known).expect("it has every part")
    };
    known.iter().map(change).collect()
}

#[test]
fn a_large_folder_that_is_as_it_was_is_not_read_again() {
    let objects = Objects::new();
    let (_, (seen, known)) = objects.look();
    let names = seen.unwrap().names;
    let (_, (seen, again)) = objects.look_with(with_names(&known, 5100));
    assert_eq!(seen.unwrap().names, names + 5000);
    assert_eq!(again, with_names(&known, 5100));
    fs::write(objects.path(LARGE).join("new"), "").unwrap();
    let (_, (seen, again)) = objects.look_with(again);
    assert_eq!(seen.unwrap().names, names + 1);
    assert_eq!(paths(&again), [objects.path(LARGE)]);
}

#[test]
fn what_is_planted_in_a_known_folder_or_below_it_is_found() {
    for place in ["", "/inner", "/new"] {
        let folder = format!("{LARGE}{place}");
        let undone = Objects::undone(|objects| objects.0.plant(&format!("{folder}/.git")));
        let name = folder.strip_prefix("work/").unwrap();
        let expected = [found(name, &["core.fsmonitor"])];
        assert_eq!(undone, [&expected, &expected], "{place}");
    }
}

#[test]
fn what_is_planted_is_found_when_the_folder_s_time_of_writing_is_set_back() {
    let undone = Objects::undone(|objects| {
        let folder = objects.path(LARGE);
        let written = fs::metadata(&folder).unwrap().modified().unwrap();
        objects.0.plant(&format!("{LARGE}/new/.git"));
        let times = FileTimes::new().set_modified(written);
        fs::File::open(&folder).unwrap().set_times(times).unwrap();
        assert_eq!(fs::metadata(&folder).unwrap().modified().unwrap(), written);
    });
    let expected = [found("lib/.git/objects/00/new", &["core.fsmonitor"])];
    assert_eq!(undone, [&expected, &expected]);
}

#[test]
fn a_folder_that_took_the_place_of_a_known_one_is_read() {
    let undone = Objects::undone(|objects| {
        let other = objects.path("work/lib/.git/other");
        fill(&other, 100);
        objects.0.plant("work/lib/.git/other/.git");
        fs::rename(objects.path(LARGE), objects.path("work/lib/.git/away")).unwrap();
        fs::rename(other, objects.path(LARGE)).unwrap();
    });
    let expected = [found("lib/.git/objects/00", &["core.fsmonitor"])];
    assert_eq!(undone, [&expected, &expected]);
}

#[test]
fn a_folder_that_just_changed_is_not_known() {
    let objects = Objects::new();
    let changed = fs::metadata(objects.path(LARGE)).unwrap().ctime();
    let changed = Duration::from_secs(changed.try_into().unwrap());
    let known_at = |later: u64| {
        let now = SystemTime::UNIX_EPOCH + changed + Duration::from_secs(later);
        let request = whole(&objects.0.places, WatchStep::Look);
        let looked = objects.0.project.ask_at::<Repositories>(now, &request);
        looked.known.len()
    };
    assert_eq!([0, 1, 2].map(known_at), [0, 0, 1]);
}

#[test]
fn only_a_large_folder_with_nothing_to_look_for_is_known() {
    let objects = Objects::new();
    fill(&objects.path("work/small"), 99);
    fill(&objects.path("work/with-link"), 100);
    symlink("0", objects.path("work/with-link/link")).unwrap();
    fill(&objects.path("work/with-lead"), 100);
    objects
        .0
        .project
        .write("work/with-lead/.git", "gitdir: ../lib/.git\n");
    fill(&objects.path("work/with-repository"), 100);
    objects
        .0
        .project
        .repository("work/with-repository/.GIT", CLONED);
    fill(&objects.path("work/hub"), 100);
    objects.0.project.repository("work/hub", CLONED);
    fill(&objects.path("work/plain"), 100);
    let no_text = OsStr::from_bytes(b"\xff");
    // A Mac's disk takes no such name.
    if cfg!(target_os = "linux") {
        fill(&objects.path("work/no-text"), 100);
        fs::create_dir(objects.path("work/no-text").join(no_text)).unwrap();
    }
    let (_, (_, known)) = objects.look();
    let mut known = paths(&known);
    known.sort();
    assert_eq!(known, [objects.path(LARGE), objects.path("work/plain")]);
}

#[test]
fn a_closed_folder_in_a_known_one_is_searched_only_once_it_is_open() {
    let mut objects = Objects::new();
    let closed = objects.path(LARGE).join("inner");
    objects.0.places.closed.push(closed);
    objects
        .0
        .project
        .repository(&format!("{LARGE}/inner/lib/.git"), CLONED);
    let (_, (_, known)) = objects.look();
    let searched = |objects: &Objects| {
        let (found, _) = objects.look_with(known.clone());
        serde_json::to_string(&found).unwrap().len()
    };
    let while_closed = searched(&objects);
    objects.0.places.closed.pop();
    assert!(searched(&objects) > while_closed);
}
