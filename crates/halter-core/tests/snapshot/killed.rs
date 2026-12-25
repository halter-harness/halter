//! Tests of what a Halter that was killed between any two writes to the store leaves behind.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use halter_core::checkpoint_store::changed_files::ToSnapshot;
use halter_core::checkpoint_store::workspace_copy::GroupSize;

use crate::workspace_copy::{FEW, LATER, make_long};
use crate::{Project, path};

/// What each file of a store holds, by its place in it.
type StoreFiles = BTreeMap<PathBuf, Vec<u8>>;

/// Enough for the whole project.
const ALL: GroupSize = GroupSize {
    files: 100,
    bytes: 10_000,
};

const READ: &str = "the store can be read";

/// The parts of the store that a snapshot or a group of a copy writes to, in the order in which it
/// does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Linked,
    Names,
    Ledger,
    Contents,
    SessionReference,
    ProgramReference,
}

impl Part {
    fn of(file: &Path) -> Part {
        let starts_with = |start: &str| file.starts_with(start);
        match file.to_str() {
            Some("linked-files") => Part::Linked,
            Some("file-names") => Part::Names,
            Some("file-ledger") => Part::Ledger,
            _ if starts_with("objects") => Part::Contents,
            _ if starts_with("refs/sessions") => Part::SessionReference,
            _ if starts_with("refs/programs") => Part::ProgramReference,
            _ => panic!("nobody expects a write to {}", file.display()),
        }
    }

    /// Whether its file grows in its place, so that a write can stop half way.
    fn can_tear(self) -> bool {
        matches!(self, Part::Linked | Part::Names | Part::Ledger)
    }
}

impl Project {
    fn store_files(&self) -> StoreFiles {
        let mut files = StoreFiles::new();
        let mut folders = vec![self.store()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).expect(READ) {
                let place = entry.expect(READ).path();
                if place.is_dir() {
                    folders.push(place);
                } else {
                    let contents = fs::read(&place).expect(READ);
                    files.insert(
                        place
                            .strip_prefix(self.store())
                            .expect("it lies in the store")
                            .into(),
                        contents,
                    );
                }
            }
        }
        files
    }

    fn put_store_back(&self, files: &StoreFiles) {
        for file in self.store_files().keys() {
            fs::remove_file(self.store().join(file)).expect("the store is writable");
        }
        for (file, contents) in files {
            let place = self.store().join(file);
            fs::create_dir_all(place.parent().expect("it lies in the store"))
                .expect("the store is writable");
            fs::write(place, contents).expect("the store is writable");
        }
    }

    /// What the store held after each write of `job`, the state before the first one included.
    fn states_during(&self, job: impl FnOnce()) -> Vec<StoreFiles> {
        let mut state = self.store_files();
        job();
        let after = self.store_files();
        let is_written = |(file, contents): &(&PathBuf, &Vec<u8>)| {
            state.get(*file).is_none_or(|before| before != *contents)
        };
        let mut writes: Vec<_> = after.iter().filter(is_written).collect();
        writes.sort_by_key(|(file, _)| Part::of(file));
        let last_changes = writes.iter().map(|(file, _)| {
            let found = fs::metadata(self.store().join(file)).expect(READ);
            (Part::of(file), (found.ctime(), found.ctime_nsec()))
        });
        let mut latest = BTreeMap::new();
        for (part, changed) in last_changes {
            let latest = latest.entry(part).or_insert(changed);
            *latest = changed.max(*latest);
        }
        assert!(latest.values().is_sorted(), "{latest:?}");
        let mut states = vec![state.clone()];
        for (file, contents) in writes {
            if Part::of(file).can_tear() {
                let known = state.get(file).map_or(0, Vec::len);
                let half = known + (contents.len() - known) / 2;
                state.insert(file.clone(), contents[..half].to_vec());
                states.push(state.clone());
            }
            state.insert(file.clone(), contents.clone());
            states.push(state.clone());
        }
        states
    }

    /// Has a new program make its copy in the store as `state` has it, after a change that no
    /// program saw, and checks that it misses nothing.
    fn assert_copy_goes_on_from(&self, state: &StoreFiles, at: usize) {
        self.put_store_back(state);
        self.write("a/file", format!("changed while none ran, before {at}"));
        // One group for all of them, since each takes a few starts of git.
        let mut copy = self.copy("next", ALL);
        let group = copy.add_group(&self.on_work(), LATER);
        assert!(group.expect("the group is copied").is_whole);
        assert_eq!(self.held(&self.copied("next")), self.on_disk(), "{at}");
    }
}

/// A project with a few files, one of them with two names.
fn project() -> Project {
    let project = Project::new();
    for name in ["a/file", "b/file", "b/deep/file", "file"] {
        project.write(name, name);
    }
    fs::hard_link(project.work.join("file"), project.work.join("linked"))
        .expect("the disk has links");
    project
}

#[test]
fn a_first_copy_that_was_killed_at_any_write_misses_nothing_later() {
    let project = project();
    let mut copy = project.copy("one", FEW);
    let mut states = Vec::new();
    let mut is_whole = false;
    while !is_whole {
        states.extend(project.states_during(|| {
            let group = copy.add_group(&project.on_work(), LATER).unwrap();
            is_whole = group.is_whole;
        }));
    }
    assert!(states.len() > 10, "{}", states.len());
    for (at, state) in states.iter().enumerate() {
        project.assert_copy_goes_on_from(state, at);
    }
}

#[test]
fn a_copy_that_was_killed_in_a_part_of_a_folder_misses_nothing_later() {
    let project = Project::new();
    for name in ["a/file", "many/1", "many/2", "many/3", "many/4"] {
        project.write(name, name);
    }
    fs::hard_link(project.work.join("many/1"), project.work.join("many/5"))
        .expect("the disk has links");
    let mut copy = project.copy("one", FEW);
    let mut add = || copy.add_group(&project.on_work(), LATER).unwrap();
    assert!(!add().is_whole);
    for part in ["first", "second"] {
        let states = project.states_during(|| {
            let group = add();
            assert_eq!((group.files, group.read), (0, 2), "{part}");
        });
        for (at, state) in states.iter().enumerate() {
            project.assert_copy_goes_on_from(state, at);
        }
        let whole = states.last().expect("a part writes to the store");
        project.put_store_back(whole);
    }
}

#[test]
fn a_copy_killed_before_it_read_the_list_of_read_files_misses_nothing_later() {
    let project = project();
    project.copy_all("zero", LATER);
    let ledger = project.store().join("file-ledger");
    let short = fs::read(&ledger).unwrap();
    make_long(&project);
    let mut copy = project.copy("one", ALL);
    let states = project.states_during(|| {
        let group = copy.add_group(&project.on_work(), LATER).unwrap();
        assert_eq!((group.files, group.read), (5, 5));
    });
    assert!(states.len() > 3, "{}", states.len());
    for (at, mut state) in states.into_iter().enumerate() {
        // The next copy is made at once, which a long one would keep it from.
        state.insert("file-ledger".into(), short.clone());
        project.assert_copy_goes_on_from(&state, at);
    }
}

#[test]
fn a_snapshot_that_was_killed_at_any_write_misses_nothing_later() {
    let project = project();
    project.copy_all("one", LATER);
    let take = |program: &str, changed: &str| {
        let paths = ToSnapshot {
            changed: vec![path(changed)],
            ..ToSnapshot::default()
        };
        project.on_copy_of(program, &paths).unwrap().unwrap()
    };
    project.write("new", "first");
    let earlier = take("one", "new");
    project.write("b/deep/new", "second");
    let states = project.states_during(|| {
        take("one", "b/deep/new");
    });
    assert!(states.len() > 6, "{}", states.len());
    let held = project.held(&earlier);
    for (at, state) in states.iter().enumerate() {
        project.assert_copy_goes_on_from(state, at);
        project.write("b/file", format!("changed after {at}"));
        assert_eq!(
            project.held(&take("next", "b/file")),
            project.on_disk(),
            "{at}"
        );
        assert_eq!(project.held(&earlier), held, "{at}");
    }
}

#[test]
fn a_snapshot_that_was_killed_at_any_write_can_be_taken_again() {
    let project = project();
    project.copy_all("one", LATER);
    let paths = ToSnapshot {
        changed: vec![path("linked")],
        ..ToSnapshot::default()
    };
    let take = || project.on_copy_of("one", &paths).unwrap().unwrap();
    project.write("linked", "changed under both names");
    fs::remove_file(project.work.join("linked")).unwrap();
    project.write("linked", "another file");
    let states = project.states_during(|| {
        take();
    });
    assert!(states.len() > 6, "{}", states.len());
    for (at, state) in states.iter().enumerate() {
        project.put_store_back(state);
        assert_eq!(project.held(&take()), project.on_disk(), "{at}");
    }
}
