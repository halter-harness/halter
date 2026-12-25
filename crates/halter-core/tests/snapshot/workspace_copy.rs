//! Tests of the copy of a workspace that is made group by group.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

use halter_core::checkpoint_store::changed_files::ToSnapshot;
use halter_core::checkpoint_store::not_known::NotKnown;
use halter_core::checkpoint_store::snapshot_note::LeftOutReason;
use halter_core::checkpoint_store::workspace_copy::{
    CopiedGroup, GroupSize, WorkspaceCopy, take_snapshot_on_copy,
};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::workspace_path::WorkspacePath;
use jiff::Timestamp;

use crate::changed_files::{Changer, MANY, Numbers};
use crate::{Project, SESSION, path, set_mode, write_program};

/// A time long after every file here was last changed.
pub(crate) const LATER: Timestamp = Timestamp::MAX;

pub(crate) const FEW: GroupSize = GroupSize {
    files: 2,
    bytes: 1_000,
};

impl Project {
    pub(crate) fn copy(&self, program: &str, enough: GroupSize) -> WorkspaceCopy {
        WorkspaceCopy::new(&self.store(), program, &self.coverage, enough)
    }

    /// Adds groups until the copy is whole. Returns how many files were read for it.
    pub(crate) fn copy_all(&self, program: &str, now: Timestamp) -> usize {
        let mut copy = self.copy(program, FEW);
        let mut read = 0;
        for _ in 0..1_000 {
            let group = copy.add_group(&self.on_work(), now);
            let group = group.expect("the group is copied");
            read += group.read;
            if group.is_whole {
                return read;
            }
        }
        panic!("the copy never ends");
    }

    pub(crate) fn copied(&self, program: &str) -> String {
        let id = fs::read_to_string(self.store().join("refs/programs").join(program));
        id.expect("the copy has begun").trim().to_owned()
    }

    fn try_on_copy(&self, changed: &[&str]) -> Result<Option<String>, CheckpointFailure> {
        self.on_copy(&ToSnapshot {
            changed: changed.iter().map(|text| path(text)).collect(),
            ..ToSnapshot::default()
        })
    }

    /// Takes a snapshot for an edit of `file`.
    fn before_an_edit(&self, file: &str) -> String {
        let taken = self.on_copy(&ToSnapshot {
            wanted: vec![path(file)],
            since_last: Some(Vec::new()),
            ..ToSnapshot::default()
        });
        let taken = taken.expect("the snapshot is taken");
        taken.expect("the copy has begun")
    }

    fn on_copy(&self, paths: &ToSnapshot) -> Result<Option<String>, CheckpointFailure> {
        self.on_copy_of("one", paths)
    }

    pub(crate) fn on_copy_of(
        &self,
        program: &str,
        paths: &ToSnapshot,
    ) -> Result<Option<String>, CheckpointFailure> {
        let git = self.on_work();
        let whose = (SESSION, program);
        take_snapshot_on_copy(&git, whose, paths, &self.coverage, LATER, &mut |_| ())
    }
}

// A test for each seed keeps every one of them short.

/// Changes a workspace at random, as `seed` has it, while it is copied, and checks that the copy
/// holds in the end what a snapshot of the whole workspace does.
fn assert_copy_is_whole(seed: u64) {
    let mut project = Project::new();
    project.coverage.limits.file_bytes = 10;
    project.coverage.limits.ignored_file_bytes = Some(5);
    project.coverage.hidden = vec![path("a/z")];
    project.write("a/z", "hidden");
    let mut changer = Changer {
        project: &project,
        numbers: Numbers(seed),
        changed: BTreeSet::new(),
        gives_names: true,
    };
    let mut done: Vec<String> = (0..25).map(|_| changer.change()).collect();
    changer.changed.clear();
    let mut copy = project.copy("one", FEW);
    let mut groups = 0;
    loop {
        let group = copy
            .add_group(&project.on_work(), LATER)
            .expect("a group is copied");
        groups += 1;
        let id = project.copied("one");
        assert_eq!(project.note(&id).not_known.is_empty(), group.is_whole);
        if group.is_whole {
            break;
        }
        if groups < 12 {
            done.push(changer.change());
        }
        let wanted = WorkspacePath::new(changer.any_path().as_os_str().as_bytes());
        let wanted = wanted.expect("the path is in the workspace");
        done.push(format!("want {wanted}"));
        let paths = ToSnapshot {
            changed: std::mem::take(&mut changer.changed).into_iter().collect(),
            wanted: vec![wanted.clone()],
            ..ToSnapshot::default()
        };
        let taken = project.on_copy(&paths).expect("a snapshot is taken");
        assert_eq!(taken.is_none(), paths.changed.contains(&path(".gitignore")));
        if let Some(id) = taken {
            assert_eq!(project.copied("one"), id);
            project.assert_is_whole(&id, &format!("seed {seed}: {done:#?}"));
            if !project.work.join(wanted.as_path()).is_dir() {
                assert!(!project.note(&id).not_known.holds(&wanted), "{wanted}");
            }
        }
    }
    assert!(groups > 3, "{groups}");
    let id = project.copied("one");
    project.assert_is_whole(&id, &format!("seed {seed}: {done:#?}"));
}

#[test]
fn a_copy_with_changes_on_the_way_holds_what_one_of_the_whole_workspace_does() {
    assert_copy_is_whole(1);
}

#[test]
fn a_copy_with_other_changes_on_the_way_is_whole_too() {
    assert_copy_is_whole(42);
}

#[test]
fn a_copy_with_yet_other_changes_on_the_way_is_whole_too() {
    assert_copy_is_whole(54);
}

#[test]
fn a_later_program_reads_only_what_changed_since() {
    let project = Project::new();
    for folder in 0..5 {
        for file in 0..3 {
            project.write(format!("{folder}/deep/{file}"), format!("{folder}{file}"));
        }
    }
    symlink("0", project.work.join("link")).unwrap();
    // The first program is stopped part way.
    let mut copy = project.copy("one", FEW);
    let groups = [(), ()].map(|()| copy.add_group(&project.on_work(), LATER).unwrap());
    let read = groups[0].read + groups[1].read;
    assert!(!groups[1].is_whole && read > 0, "{groups:?}");
    assert_eq!(project.copy_all("two", LATER), 15 - read);
    assert_eq!(project.held(&project.copied("two")), project.on_disk());
    project.write("3/deep/1", "changed");
    assert_eq!(project.copy_all("three", LATER), 1);
    assert_eq!(project.held(&project.copied("three")), project.on_disk());
    // A whole copy is not made again.
    let again = project
        .copy("three", FEW)
        .add_group(&project.on_work(), LATER);
    let nothing = CopiedGroup {
        has_begun: true,
        files: 0,
        read: 0,
        is_whole: true,
    };
    assert_eq!(again, Ok(nothing));
}

#[test]
fn a_file_that_changed_just_before_it_was_read_is_read_again() {
    let project = Project::new();
    project.write("a", "1");
    let changed = fs::metadata(project.work.join("a")).unwrap().modified();
    let changed = Timestamp::try_from(changed.unwrap()).unwrap();
    let after = |milliseconds| changed + jiff::SignedDuration::from_millis(milliseconds);
    // A second change in the same moment would not show.
    assert_eq!(project.copy_all("one", after(1_000)), 1);
    assert_eq!(project.copy_all("two", after(3_000)), 1);
    assert_eq!(project.copy_all("three", after(3_000)), 0);
}

#[test]
fn contents_that_the_store_lost_are_read_again() {
    let project = Project::new();
    project.write("a", "1");
    project.write("b/c", "2");
    assert_eq!(project.copy_all("one", LATER), 2);
    fs::remove_file(project.store().join("refs/programs/one")).unwrap();
    project.read(&["prune", "--expire=now"]);
    assert_eq!(project.copy_all("two", LATER), 2);
    assert_eq!(project.held(&project.copied("two")), project.on_disk());
}

#[test]
fn lost_contents_of_many_files_in_one_folder_are_read_again() {
    let project = Project::new();
    for number in 0..MANY {
        project.write(format!("{number}"), format!("{number}"));
    }
    let all = GroupSize {
        files: MANY,
        bytes: u64::MAX,
    };
    let copy_all = |program: &str| {
        let mut copy = project.copy(program, all);
        let group = copy.add_group(&project.on_work(), LATER).unwrap();
        assert!(group.is_whole);
        group.read
    };
    assert_eq!(copy_all("one"), MANY);
    fs::remove_file(project.store().join("refs/programs/one")).unwrap();
    let packs = project.store().join("objects/pack");
    fs::remove_dir_all(&packs).unwrap();
    fs::create_dir(&packs).unwrap();
    assert_eq!(copy_all("two"), MANY);
    let id = project.copied("two");
    assert_eq!(project.held(&id), project.on_disk());
    // Known contents are not read again.
    assert_eq!(copy_all("three"), 0);
    assert_eq!(project.held(&project.copied("three")), project.on_disk());
}

#[test]
fn contents_that_are_damaged_in_the_store_are_read_and_stored_again() {
    let project = Project::new();
    project.write("a", "one");
    project.write("b", "two");
    project.copy_all("one", LATER);
    let id = project.read(&["rev-parse", &format!("{}:a", project.copied("one"))]);
    let id = String::from_utf8(id).unwrap();
    let object = project
        .store()
        .join("objects")
        .join(&id[..2])
        .join(&id[2..40]);
    // As a power cut can leave it.
    fs::remove_file(&object).unwrap();
    fs::write(&object, "").unwrap();
    assert_eq!(project.copy_all("two", LATER), 1);
    assert_eq!(project.held(&project.copied("two")), project.on_disk());
}

#[test]
fn a_damaged_object_that_cannot_be_removed_fails_the_copy() {
    let project = Project::new();
    project.write("a", "one");
    project.copy_all("one", LATER);
    let id = project.read(&["rev-parse", &format!("{}:a", project.copied("one"))]);
    let id = String::from_utf8(id).unwrap();
    let object = project
        .store()
        .join("objects")
        .join(&id[..2])
        .join(&id[2..40]);
    // Removing a file fails where a folder has its name.
    fs::remove_file(&object).unwrap();
    fs::create_dir(&object).unwrap();
    let size = GroupSize {
        files: 10,
        bytes: 1_000,
    };
    let mut copy = project.copy("two", size);
    let failure = copy.add_group(&project.on_work(), LATER).unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("removing a damaged object failed"),
        "{failure}"
    );
}

#[test]
fn ignored_files_count_towards_a_group_too() {
    let project = Project::new();
    project.write(".gitignore", "*.log\n");
    for folder in 0..16 {
        project.write(format!("{folder}/some.log"), "large");
    }
    // Each group is over once the top folder, one more or all that are opened at once are listed.
    for (files, bytes, groups) in [(1, 1_000, 17), (1_000, 7, 2)] {
        let program = format!("by-{files}");
        let mut copy = project.copy(&program, GroupSize { files, bytes });
        for number in 1..=groups {
            let group = copy.add_group(&project.on_work(), LATER).unwrap();
            assert_eq!(group.is_whole, number == groups, "{program}: {number}");
        }
    }
}

#[test]
fn a_group_of_many_files_has_the_store_packed_and_one_of_a_few_does_not() {
    let project = Project::new();
    let many = GroupSize {
        files: 1_000,
        bytes: 1_000,
    };
    let is_to_pack = || project.store().join("to-pack").exists();
    project.write("few", "1");
    let mut copy = project.copy("one", many);
    assert!(copy.add_group(&project.on_work(), LATER).unwrap().is_whole);
    assert!(!is_to_pack());
    let files = project.objects_with_a_file();
    for number in 0..101 {
        project.write(format!("{number}"), format!("{number}"));
    }
    let mut copy = project.copy("two", many);
    assert!(copy.add_group(&project.on_work(), LATER).unwrap().is_whole);
    assert!(is_to_pack());
    assert_eq!(project.objects_with_a_file(), files);
}

#[test]
fn a_part_of_a_folder_with_many_files_has_the_store_packed() {
    let project = Project::new();
    for number in 0..203 {
        project.write(format!("many/{number}"), "x");
    }
    let part = GroupSize {
        files: 101,
        bytes: 1_000,
    };
    let mut copy = project.copy("one", part);
    let is_to_pack = || project.store().join("to-pack").exists();
    let mut add = || copy.add_group(&project.on_work(), LATER).unwrap().read;
    assert_eq!((add(), is_to_pack()), (0, false));
    assert_eq!((add(), is_to_pack()), (101, true));
}

#[test]
fn many_files_in_the_top_folder_are_copied_with_the_folders_in_it() {
    let project = Project::new();
    for number in 0..MANY {
        project.write(format!("{number}"), format!("{number}"));
    }
    project.write("inside/a", "1");
    let all = GroupSize {
        files: 2 * MANY,
        bytes: u64::MAX,
    };
    let mut copy = project.copy("one", all);
    assert!(copy.add_group(&project.on_work(), LATER).unwrap().is_whole);
    let id = project.copied("one");
    assert_eq!(project.held(&id), project.on_disk());
    assert_eq!(project.objects_with_a_file(), 1);
}

/// A project with a file at the top and more files in a folder than are enough for a few groups.
fn project_with_a_large_folder() -> Project {
    let project = Project::new();
    project.write("top", "1");
    for name in ["a", "b", "c", "d", "e"] {
        project.write(format!("many/{name}"), name);
    }
    project
}

#[test]
fn a_folder_with_too_many_files_for_one_group_is_read_in_parts() {
    let project = project_with_a_large_folder();
    symlink("a", project.work.join("many/link")).unwrap();
    let mut copy = project.copy("one", FEW);
    let mut add = || {
        let group = copy.add_group(&project.on_work(), LATER).unwrap();
        assert!(group.has_begun);
        (group.files, group.read, group.is_whole)
    };
    assert_eq!(add(), (1, 1, false));
    let parts = [(0, 2, false), (0, 2, false), (0, 1, false)];
    assert_eq!([add(), add(), add()], parts);

    // The copy never knew the folder, so nobody tells it of these.
    project.write("many/a", "changed");
    project.write("many/new", "new");
    fs::remove_file(project.work.join("many/b")).unwrap();
    assert_eq!(add(), (6, 2, true));
    project.assert_holds_what_is_on_disk(&project.copied("one"));
}

#[test]
fn many_files_that_come_while_a_folder_is_read_are_read_in_parts_too() {
    let project = project_with_a_large_folder();
    let mut copy = project.copy("one", FEW);
    let mut add = || {
        let group = copy.add_group(&project.on_work(), LATER).unwrap();
        (group.files, group.read)
    };
    let _ = [add(), add(), add(), add()];
    for name in ["f", "g", "h", "i", "j"] {
        project.write(format!("many/{name}"), name);
    }
    // Each is read ahead only once, or a folder that always changes would never be copied.
    project.write("many/a", "changed");
    assert_eq!(
        [add(), add(), add(), add()],
        [(0, 2), (0, 2), (0, 1), (10, 1)]
    );
    project.assert_holds_what_is_on_disk(&project.copied("one"));
}

#[test]
fn a_folder_that_is_ignored_from_now_on_is_read_no_further() {
    let project = project_with_a_large_folder();
    let mut copy = project.copy("one", FEW);
    let mut add = || copy.add_group(&project.on_work(), LATER).unwrap();
    assert_eq!([add().read, add().read], [1, 2]);
    project.write(".gitignore", "many/\n");
    assert_eq!(project.try_on_copy(&[".gitignore"]), Ok(None));
    let group = add();
    assert_eq!((group.files, group.read, group.is_whole), (2, 1, true));
}

#[test]
fn a_copy_begins_only_when_the_top_folders_files_are_in_it() {
    let project = Project::new();
    for name in ["a", "b", "c"] {
        project.write(name, "12345");
    }
    let small = GroupSize {
        files: 100,
        bytes: 5,
    };
    let mut copy = project.copy("one", small);
    let mut add = || {
        let group = copy.add_group(&project.on_work(), LATER).unwrap();
        (group.files, group.read, group.has_begun)
    };
    // One file is a part of its own, however large it is.
    let part = (0, 1, false);
    assert_eq!(
        [add(), add(), add(), add()],
        [part, part, part, (3, 0, true)]
    );
}

#[test]
fn a_damaged_list_of_read_files_costs_only_time() {
    let project = Project::new();
    project.write("a", "1");
    project.write("b", "2");
    project.copy_all("one", LATER);
    let ledger = project.store().join("file-ledger");
    let whole = fs::read(&ledger).unwrap();
    for (number, damaged) in [&whole[..whole.len() - 1], &whole[1..], b"x"]
        .iter()
        .enumerate()
    {
        fs::write(&ledger, damaged).unwrap();
        let program = format!("again-{number}");
        assert_eq!(project.copy_all(&program, LATER), 2);
        assert_eq!(project.held(&project.copied(&program)), project.on_disk());
        assert_eq!(project.copy_all(&format!("then-{number}"), LATER), 0);
    }
}

/// Makes the store's list of read files as long as the one of a large workspace.
pub(crate) fn make_long(project: &Project) {
    let list = File::options()
        .write(true)
        .open(project.store().join("file-ledger"));
    let list = list.expect("a copy was made");
    list.set_len(5 * 1024 * 1024).expect("the disk has room");
}

#[test]
fn a_copy_begins_before_it_reads_a_long_list_of_read_files() {
    let project = Project::new();
    project.write("top", "1");
    for number in 0..150 {
        project.write(format!("a/{number}"), "2");
    }
    project.write("a/deep/inside", "3");
    project.copy_all("one", LATER);
    make_long(&project);
    let first_two = |program: &str, files: usize| {
        let enough = GroupSize {
            files,
            bytes: u64::MAX,
        };
        let mut copy = project.copy(program, enough);
        let mut add = || {
            let group = copy.add_group(&project.on_work(), LATER).unwrap();
            (group.files, group.read, group.is_whole)
        };
        [add(), add()]
    };

    assert_eq!(first_two("two", 100), [(151, 151, false), (1, 0, true)]);
    assert_eq!(project.held(&project.copied("two")), project.on_disk());
    // Files that are too many to be read again wait for the list.
    assert_eq!(first_two("three", 20), [(151, 0, false), (1, 0, true)]);

    // The file that was copied first is known under its name too.
    project.link("top", "a/other");
    project.write("a/other", "new");
    let id = project.on_copy_of(
        "two",
        &ToSnapshot {
            changed: [path("a/other")].into(),
            ..ToSnapshot::default()
        },
    );
    assert_eq!(project.held(&id.unwrap().unwrap()), project.on_disk());
}

#[test]
fn a_copy_that_starts_over_keeps_what_another_program_noted_as_read() {
    let project = Project::new();
    for name in ["top", "a/one", "a/two", "b/deep/three"] {
        project.write(name, name);
    }
    let mut copy = project.copy("one", FEW);
    let mut add = || copy.add_group(&project.on_work(), LATER).unwrap();
    assert!(!add().is_whole);
    assert_eq!(project.copy_all("two", LATER), 1);
    make_long(&project);
    project.write("new", "new");
    fs::remove_file(project.store().join("refs/programs/one")).unwrap();
    let mut read = 0;
    loop {
        let group = add();
        read += group.read;
        if group.is_whole {
            break;
        }
    }
    assert_eq!(read, 1);
}

#[test]
fn a_folder_that_became_something_else_before_its_turn_is_passed_over() {
    let project = Project::new();
    project.write("a/file", "1");
    project.write("b/deep/file", "1");
    project.write("z/1", "1");
    project.write("z/2", "1");
    fs::create_dir(project.root.join("outside")).unwrap();
    fs::write(project.root.join("outside/file"), "outside").unwrap();
    let mut copy = project.copy("one", GroupSize { files: 1, ..FEW });
    let first = copy.add_group(&project.on_work(), LATER).unwrap();
    assert!(!first.is_whole);
    for folder in ["a", "b/deep"] {
        fs::remove_dir_all(project.work.join(folder)).unwrap();
        symlink(project.root.join("outside"), project.work.join(folder)).unwrap();
    }
    while !copy.add_group(&project.on_work(), LATER).unwrap().is_whole {}
    let id = project.try_on_copy(&["a", "b/deep"]).unwrap().unwrap();
    assert_eq!(project.held(&id), project.on_disk());
}

#[test]
fn hidden_folders_are_named_once_and_never_opened() {
    let mut project = Project::new();
    project.write("a/key", "1");
    project.write("secret/deep/key", "1");
    project.write("z/file", "1");
    project.coverage.hidden = vec![path("secret"), path("a/key"), path("gone")];
    assert_eq!(project.copy_all("one", LATER), 1);
    let id = project.copied("one");
    assert_eq!(project.names(&id), ["z/file"]);
    let hidden = |name: &str| (name.to_owned(), LeftOutReason::Hidden);
    assert_eq!(project.left_out(&id), [hidden("a/key"), hidden("secret")]);
}

#[test]
fn a_change_in_a_folder_not_looked_at_yet_waits_for_its_turn() {
    let project = Project::new();
    project.write("a/deep/file", "1");
    project.write("top", "1");
    let mut copy = project.copy("one", GroupSize { files: 1, ..FEW });
    assert_eq!(project.try_on_copy(&["top"]), Ok(None));
    copy.add_group(&project.on_work(), LATER).unwrap();
    project.write("a/deep/file", "2");
    project.write("a/other", "2");
    let id = project.try_on_copy(&["a", "a/deep/file", "a/other"]);
    let id = id.unwrap().unwrap();
    assert_eq!(project.names(&id), ["top"]);
    assert_eq!(
        project.note(&id).not_known,
        NotKnown::new(&[path("a")], &[])
    );
    // Nothing is left to look at in a folder that is gone.
    fs::remove_dir_all(project.work.join("a")).unwrap();
    let id = project.try_on_copy(&["a"]).unwrap().unwrap();
    assert_eq!(project.note(&id).not_known, NotKnown::default());
    // Another set of rules for the whole workspace needs another copy.
    project.write(".gitignore", "top\n");
    assert_eq!(project.try_on_copy(&[".gitignore"]), Ok(None));
    assert_eq!(project.try_on_copy(&["top"]), Ok(None));
    project.copy_all("one", LATER);
    assert_eq!(project.held(&project.copied("one")), project.on_disk());
}

/// A project of which the program `one` has not copied the folder `src` yet.
fn without_src() -> Project {
    let project = Project::new();
    for file in ["src/one", "src/two", "top"] {
        project.write(file, "1");
    }
    let mut copy = project.copy("one", GroupSize { files: 1, ..FEW });
    copy.add_group(&project.on_work(), LATER)
        .expect("a group is copied");
    project
}

/// Where the next snapshot by `program` says that something may have changed unseen, when the
/// watch told of `since_last` since the one before.
fn changed_since(
    project: &Project,
    since_last: Option<&[&str]>,
    program: &str,
) -> Vec<WorkspacePath> {
    let since_last = since_last.map(|names| names.iter().map(|name| path(name)).collect());
    let taken = project.on_copy_of(
        program,
        &ToSnapshot {
            since_last,
            ..ToSnapshot::default()
        },
    );
    let note = project.note(
        &taken
            .expect("the snapshot is taken")
            .expect("the copy has begun"),
    );
    note.changed_unknown.places().to_vec()
}

#[test]
fn a_snapshot_names_what_changed_where_its_last_one_had_not_looked() {
    let project = without_src();
    // Nothing is known of the time before a session's first one.
    assert_eq!(changed_since(&project, None, "one"), []);
    let some = ["src/one", "src/two/deep", "top"];
    let named = [path("src/one"), path("src/two/deep")];
    assert_eq!(changed_since(&project, Some(&some), "one"), named);
    assert_eq!(changed_since(&project, Some(&[]), "one"), []);
    assert_eq!(
        changed_since(&project, Some(&["src"]), "one"),
        [path("src")]
    );
}

#[test]
fn more_than_a_thousand_changes_are_named_by_their_folder() {
    let project = without_src();
    assert_eq!(changed_since(&project, None, "one"), []);
    let many: Vec<String> = (0..1_001).map(|number| format!("src/{number}")).collect();
    let mut many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(changed_since(&project, Some(&many), "one"), [path("src")]);
    many.pop();
    assert_eq!(changed_since(&project, Some(&many), "one").len(), 1_000);
}

#[test]
fn another_program_names_all_that_the_last_one_did_not_know() {
    let project = without_src();
    assert_eq!(changed_since(&project, None, "one"), []);
    project.copy_all("two", LATER);
    assert_eq!(changed_since(&project, None, "two"), [path("src")]);
    // By now everything is known.
    assert_eq!(changed_since(&project, None, "two"), []);
}

#[test]
fn a_snapshot_names_the_other_names_of_what_an_earlier_one_of_another_session_took_in() {
    let project = Project::new();
    project.write("src/one", "1");
    project.write("top", "1");
    project.link("src/one", "linked");
    project.copy_all("before", LATER);
    let mut copy = project.copy("one", GroupSize { files: 1, ..FEW });
    copy.add_group(&project.on_work(), LATER).unwrap();
    let since_last = |names: &[&str]| ToSnapshot {
        since_last: Some(names.iter().map(|name| path(name)).collect()),
        ..ToSnapshot::default()
    };
    let first = project.on_copy(&since_last(&[])).unwrap().unwrap();
    assert!(project.note(&first).not_known.holds(&path("src/one")));
    let second = project.on_copy(&since_last(&["linked"])).unwrap().unwrap();
    assert_eq!(
        project.note(&second).changed_unknown.places(),
        [path("src/one")]
    );
    // The same change again is told by a snapshot of its own.
    let third = project.on_copy(&since_last(&["linked"])).unwrap().unwrap();
    assert_ne!(second, third);
}

#[test]
fn a_session_whose_last_snapshot_has_no_readable_note_gets_another_one() {
    let project = Project::new();
    project.write("a", "1");
    project.copy_all("one", LATER);
    let first = project.try_on_copy(&[]).unwrap().unwrap();
    let tree = format!("{first}^{{tree}}");
    let someone = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    let commit = ["commit-tree", "-m", "no note", &tree];
    let made = project.read(&[&someone[..], &commit].concat());
    let made = String::from_utf8(made).unwrap();
    let reference = format!("refs/sessions/{SESSION}");
    project.read(&["update-ref", &reference, made.trim()]);
    let next = project.try_on_copy(&[]).unwrap().unwrap();
    assert_eq!(project.held(&next), project.on_disk());
}

#[test]
fn a_copy_that_lost_track_of_the_changes_starts_over() {
    let project = project_with_a_copied_file();
    let lost = ToSnapshot {
        lost_track: true,
        ..ToSnapshot::default()
    };
    assert_eq!(project.on_copy(&lost), Ok(None));
    assert!(!project.store().join("refs/programs/one").exists());
}

#[test]
fn a_snapshot_does_not_know_what_is_where_nobody_tells_of_changes() {
    let project = Project::new();
    project.write(".gitignore", "build/\n");
    for file in ["build/deep/x", "far/one", "top"] {
        project.write(file, "1");
    }
    project.copy_all("one", LATER);
    let never_told = ["build/deep", ".git/refs", "far"];
    let paths = ToSnapshot {
        never_told: never_told.map(path).into(),
        since_last: Some(Vec::new()),
        ..ToSnapshot::default()
    };
    let first = project.on_copy(&paths).unwrap().unwrap();
    // What no snapshot holds anyway is not named.
    let note = project.note(&first);
    assert_eq!(note.not_known.places(), [path("far")]);
    assert_eq!(note.not_watched, 1);
    let second = project.on_copy(&paths).unwrap().unwrap();
    let note = project.note(&second);
    assert_eq!(note.changed_unknown.places(), [path("far")]);
}

#[test]
fn a_file_that_a_sandbox_puts_in_the_place_of_a_git_folder_leaves_the_copy_as_it_is() {
    let project = project_with_a_copied_file();
    project.assert_copy_is_right_after(&[".git"]);
    // It can still be there.
    project.write(".git", "");
    let taken = project.try_on_copy(&[".git"]).unwrap();
    assert!(taken.is_some());
    fs::remove_file(project.work.join(".git")).unwrap();
    project.users_git(&project.work, &["init", "--quiet"]);
    assert_eq!(project.try_on_copy(&[".git"]), Ok(None));
}

#[test]
fn a_change_through_a_name_that_nobody_watches_is_seen_under_the_known_one() {
    let project = Project::new();
    project.write("a/file", "first");
    project.write(".git/hooks/a", "first");
    let outside = project.work.with_file_name("outside");
    fs::hard_link(project.work.join("a/file"), &outside).unwrap();
    project.write("b", "first");
    project.copy_all("one", LATER);
    fs::write(&outside, "second").unwrap();
    project.assert_copy_is_right_after(&[]);
    // Each program finds it, whoever was first.
    project.copy_all("two", LATER);
    fs::write(&outside, "third").unwrap();
    project.assert_copy_is_right_after(&[]);
    let taken = project.on_copy_of("two", &ToSnapshot::default());
    project.assert_holds_what_is_on_disk(&taken.unwrap().unwrap());
    // The link is made while the program runs, and its new name goes at once.
    project.link("b", ".git/hooks/b");
    project.assert_copy_is_right_after(&["b"]);
    project.write(".git/hooks/b", "second");
    fs::remove_file(project.work.join(".git/hooks/b")).unwrap();
    project.assert_copy_is_right_after(&[]);
    fs::remove_file(outside).unwrap();
}

#[test]
fn a_program_with_an_unsound_id_gets_no_copy() {
    let project = Project::new();
    for id in ["", "../one", "a/b"] {
        let failed = project.copy(id, FEW).add_group(&project.on_work(), LATER);
        assert!(failed.is_err(), "{id}");
    }
}

#[test]
fn a_file_wanted_early_is_known_from_then_on() {
    let project = Project::new();
    for file in ["src/deep/edited", "src/deep/beside", "top"] {
        project.write(file, "1");
    }
    let mut copy = project.copy("one", GroupSize { files: 1, ..FEW });
    copy.add_group(&project.on_work(), LATER).unwrap();
    let not_known = |known: &[&str]| {
        let known: Vec<_> = known.iter().map(|name| path(name)).collect();
        NotKnown::new(&[path("src")], &known)
    };
    let before = project.before_an_edit("src/deep/edited");
    assert_eq!(project.names(&before), ["src/deep/edited", "top"]);
    assert_eq!(
        project.note(&before).not_known,
        not_known(&["src/deep/edited"])
    );
    // One that is not there is known to be missing, and a folder is not looked at.
    let before = project.before_an_edit("src/new");
    let known = not_known(&["src/deep/edited", "src/new"]);
    assert_eq!(project.note(&before).not_known, known);
    assert_eq!(project.before_an_edit("src/deep"), before);

    for file in ["src/deep/edited", "src/deep/beside", "src/new"] {
        project.write(file, "2");
    }
    // A change can be told by the name of the folder above it.
    let after = project.try_on_copy(&["src"]).unwrap().unwrap();
    assert_eq!(project.names(&after), ["src/deep/edited", "src/new", "top"]);
    assert_eq!(project.held(&after)[&b"src/deep/edited"[..]].1, b"2");
    assert_eq!(project.note(&after).not_known, known);
    fs::remove_dir_all(project.work.join("src/deep")).unwrap();
    let id = project.try_on_copy(&["src/deep"]).unwrap().unwrap();
    assert_eq!(project.names(&id), ["src/new", "top"]);

    while !copy.add_group(&project.on_work(), LATER).unwrap().is_whole {}
    let whole = project.copied("one");
    assert_eq!(project.held(&whole), project.on_disk());
    assert_eq!(project.note(&whole).not_known, NotKnown::default());
}

#[test]
fn a_known_file_in_a_folder_that_became_a_repository_is_left_out_with_it() {
    let project = Project::new();
    project.write("src/edited", "1");
    let mut copy = project.copy("one", GroupSize { files: 0, ..FEW });
    copy.add_group(&project.on_work(), LATER).unwrap();
    assert_eq!(
        project.names(&project.before_an_edit("src/edited")),
        ["src/edited"]
    );
    project.users_git(&project.work.join("src"), &["init", "--quiet"]);
    let id = project.try_on_copy(&["src/.git/HEAD"]).unwrap().unwrap();
    assert_eq!(project.names(&id), [""; 0]);
    let nested = ("src".to_owned(), LeftOutReason::NestedRepository);
    assert_eq!(project.left_out(&id), [nested]);
    assert_eq!(project.note(&id).not_known, NotKnown::default());
}

#[test]
fn a_change_of_the_rules_above_the_workspace_starts_the_copy_over() {
    let project = Project::at("top/work");
    let top = project.root.join("top");
    fs::create_dir_all(top.join(".git/info")).unwrap();
    fs::write(top.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    for name in ["a/build/out", "b/build/out", "c"] {
        project.write(name, "1");
    }
    project.copy_all("one", LATER);
    let id = project.try_on_copy(&["c"]).unwrap().unwrap();
    assert_eq!(project.names(&id), ["a/build/out", "b/build/out", "c"]);

    for (number, rules) in [".gitignore", ".git/info/exclude"].iter().enumerate() {
        fs::write(top.join(rules), format!("build/\n#{number}\n")).unwrap();
        assert_eq!(project.try_on_copy(&["c"]), Ok(None), "{rules}");
        // The copy forgets where it was, and that it was whole.
        project.copy_all("one", LATER);
        let id = project.try_on_copy(&["c"]).unwrap().unwrap();
        assert_eq!(project.names(&id), ["c"], "{rules}");

        fs::remove_file(top.join(rules)).unwrap();
        project.copy_all("one", LATER);
        let id = project.try_on_copy(&["c"]).unwrap().unwrap();
        assert_eq!(project.names(&id).len(), 3, "{rules}");
    }
}

#[test]
fn a_folder_with_other_permissions_is_looked_at_only_when_it_opened_or_closed() {
    let project = Project::new();
    for name in ["src/a", "shut/b"] {
        project.write(name, "1");
    }
    project.copy_all("one", LATER);
    let with_new_permissions = |folder: &str| {
        let taken = project.on_copy(&ToSnapshot {
            permissions: vec![path(folder)],
            ..ToSnapshot::default()
        });
        taken.unwrap().unwrap()
    };

    // Nobody told of this file, so it shows whether the folder was looked at.
    project.write("src/new", "1");
    set_mode(project.work.join("src"), 0o700);
    let id = with_new_permissions("src");
    assert_eq!(project.names(&id), ["shut/b", "src/a"]);

    if nix::unistd::geteuid().is_root() {
        // Root can read every folder.
        return;
    }
    for mode in [0o000, 0o600] {
        set_mode(project.work.join("shut"), mode);
        let id = with_new_permissions("shut");
        assert_eq!(project.names(&id), ["src/a"]);
        set_mode(project.work.join("shut"), 0o755);
        let id = with_new_permissions("shut");
        assert_eq!(project.names(&id), ["shut/b", "src/a"]);
    }
}

#[test]
fn a_change_through_one_name_of_a_file_is_seen_under_its_other_ones() {
    // The files count as settled when the copy is made, or as changed just before.
    for copied in [LATER, Timestamp::UNIX_EPOCH] {
        let project = Project::new();
        project.write("a/file", "first");
        project.write("b/alone", "alone");
        let link = |from: &str, to: &str| {
            fs::hard_link(project.work.join(from), project.work.join(to)).unwrap();
        };
        project.copy_all("one", copied);
        let assert_whole_after = |changed: &[&str]| {
            let id = project.try_on_copy(changed).unwrap().unwrap();
            assert_eq!(project.held(&id), project.on_disk());
        };

        // A command gave the file another name, and nobody tells of the first one.
        link("a/file", "b/other");
        project.write("b/other", "second");
        assert_whole_after(&["b/other"]);
        // A file that a snapshot stored gets one too.
        project.write("new", "new");
        assert_whole_after(&["new"]);
        link("new", "b/new");
        project.write("b/new", "newer");
        assert_whole_after(&["b/new"]);
        // The names that were written through are gone by now, with their folder.
        project.write("b/other", "third");
        project.write("b/new", "newest");
        fs::remove_dir_all(project.work.join("b")).unwrap();
        assert_whole_after(&["b"]);
    }
}

#[test]
fn the_names_a_file_had_before_the_copy_are_known_when_one_is_gone() {
    let project = Project::new();
    project.write("a", "first");
    fs::hard_link(project.work.join("a"), project.work.join("b")).unwrap();
    // The second program finds every file read already.
    project.copy_all("zero", LATER);
    assert_eq!(project.copy_all("one", LATER), 0);

    project.write("b", "second");
    fs::remove_file(project.work.join("b")).unwrap();
    let id = project.try_on_copy(&["b"]).unwrap().unwrap();

    assert_eq!(project.held(&id), project.on_disk());
}

#[test]
fn only_what_was_told_of_and_the_files_with_other_names_are_looked_at() {
    let project = Project::new();
    for name in ["one", "two", "three"] {
        project.write(name, "old");
    }
    project.link("one", "other-one");
    project.link("two", "other-two");
    project.copy_all("one", LATER);
    project.write("one", "new");
    project.write("two", "changed");
    project.write("three", "missed");

    let id = project.try_on_copy(&["one"]).unwrap().unwrap();

    let held = project.held(&id);
    let held = held.into_iter().map(|(name, (_, contents))| {
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (text(name), text(contents))
    });
    let expected = [
        ("one", "new"),
        ("other-one", "new"),
        ("other-two", "changed"),
        ("three", "old"),
        ("two", "changed"),
    ];
    let expected = expected.map(|(name, contents)| (name.to_owned(), contents.to_owned()));
    assert_eq!(held.collect::<Vec<_>>(), expected);
}

/// A project whose copy knows `a/file`, which is told of under no name.
fn project_with_a_copied_file() -> Project {
    let project = Project::new();
    project.write("a/file", "first");
    project.copy_all("one", LATER);
    project
}

impl Project {
    fn link(&self, from: &str, to: &str) {
        fs::hard_link(self.work.join(from), self.work.join(to)).expect("the disk has links");
    }

    /// Git's own files are in no snapshot.
    fn assert_holds_what_is_on_disk(&self, id: &str) {
        let mut on_disk = self.on_disk();
        on_disk.retain(|name, _| !name.starts_with(b".git/"));
        assert_eq!(self.held(id), on_disk);
    }

    fn assert_copy_is_right_after(&self, changed: &[&str]) {
        let taken = self.try_on_copy(changed);
        let id = taken.expect("the snapshot is taken");
        let id = id.expect("the copy goes on");
        self.assert_holds_what_is_on_disk(&id);
    }
}

#[test]
fn a_change_through_a_name_deep_in_a_new_folder_is_seen_under_the_other_one() {
    let project = project_with_a_copied_file();
    fs::create_dir_all(project.work.join("new/deep")).unwrap();
    project.link("a/file", "new/deep/other");
    project.write("new/deep/other", "second");
    project.assert_copy_is_right_after(&["new"]);
}

#[test]
fn a_snapshot_that_failed_can_be_taken_again_with_the_other_names() {
    let project = project_with_a_copied_file();
    project.link("a/file", "other");
    project.assert_copy_is_right_after(&["other"]);

    // The name leads to a new file by the time anyone looks.
    project.write("other", "through the link");
    fs::remove_file(project.work.join("other")).unwrap();
    project.write("other", "new");
    let in_the_way = project
        .store()
        .join(format!("refs/sessions/{SESSION}.lock"));
    let sessions = in_the_way.parent().unwrap();
    set_mode(sessions.to_owned(), 0o555);
    let failed = project.try_on_copy(&["other"]);
    set_mode(sessions.to_owned(), 0o755);
    if nix::unistd::geteuid().is_root() {
        // Root can write to every folder.
        return;
    }
    assert!(failed.is_err(), "{failed:?}");
    project.assert_copy_is_right_after(&["other"]);
}

#[test]
fn a_file_keeps_its_name_when_the_contents_of_another_were_lost() {
    let project = Project::new();
    project.write("a/file", "first");
    project.write("b/lost", "lost");
    project.copy_all("one", LATER);
    let id = project.read(&["rev-parse", &format!("{}:b/lost", project.copied("one"))]);
    let id = String::from_utf8(id).unwrap();
    let object = format!("objects/{}/{}", &id[..2], &id[2..40]);
    fs::remove_file(project.store().join(object)).unwrap();

    // The files come in groups of their own, and only the second one finds something missing.
    let mut copy = project.copy("one", GroupSize { files: 1, bytes: 1 });
    fs::remove_file(project.store().join("refs/programs/one")).unwrap();
    let mut read = Vec::new();
    loop {
        let group = copy.add_group(&project.on_work(), LATER).unwrap();
        read.push(group.read);
        if group.is_whole {
            break;
        }
    }
    assert_eq!(read.iter().sum::<usize>(), 1, "{read:?}");
    project.link("a/file", "other");
    project.write("other", "second");
    project.assert_copy_is_right_after(&["other"]);
}

#[test]
fn a_file_that_was_left_out_is_seen_when_it_fits_after_a_change_through_a_new_name() {
    let mut project = Project::new();
    project.coverage.limits.file_bytes = 10;
    project.write("a/file", "more than ten bytes");
    project.copy_all("one", LATER);
    project.link("a/file", "other");
    project.write("other", "few");
    project.assert_copy_is_right_after(&["other"]);
}

#[test]
fn a_name_told_of_in_a_folder_not_looked_at_yet_is_known_when_it_is_gone() {
    let project = Project::new();
    project.write("a", "first");
    project.write("folder/file", "1");
    project.write("folder/more", "1");
    // The copy knows the top folder only.
    let one_file = GroupSize {
        files: 1,
        bytes: 100,
    };
    let mut copy = project.copy("one", one_file);
    let group = copy.add_group(&project.on_work(), LATER).unwrap();
    assert!(!group.is_whole);
    project.link("a", "folder/other");
    project.try_on_copy(&["folder/other"]).unwrap().unwrap();

    project.write("folder/other", "second");
    fs::remove_file(project.work.join("folder/other")).unwrap();
    let id = project.try_on_copy(&["folder/other"]).unwrap().unwrap();
    assert_eq!(project.held(&id)[&b"a"[..]].1, b"second");
}

#[test]
fn a_group_that_finds_a_new_file_under_a_name_forgets_no_earlier_one() {
    let project = Project::new();
    project.write("a", "first");
    project.write("folder/more", "1");
    project.link("a", "folder/other");
    project.copy_all("zero", LATER);
    let one_file = GroupSize {
        files: 1,
        bytes: 100,
    };
    let mut copy = project.copy("one", one_file);
    let group = copy.add_group(&project.on_work(), LATER).unwrap();
    assert!(!group.is_whole);

    project.write("folder/other", "second");
    fs::remove_file(project.work.join("folder/other")).unwrap();
    project.write("folder/other", "another file");
    // The copy comes by the folder before anyone tells of the change. The new file is too young for
    // the list of read files.
    let group = copy.add_group(&project.on_work(), Timestamp::UNIX_EPOCH);
    assert!(group.unwrap().is_whole);
    project.assert_copy_is_right_after(&["folder/other"]);
}

#[test]
fn a_name_that_leads_to_a_new_file_is_known_as_a_name_of_that_one() {
    let project = project_with_a_copied_file();
    project.link("a/file", "b");
    project.assert_copy_is_right_after(&["a/file", "b"]);
    fs::remove_file(project.work.join("a/file")).unwrap();
    project.write("a/file", "new");
    project.link("a/file", "c");
    project.assert_copy_is_right_after(&["a/file", "c"]);
    project.write("c", "newer");
    fs::remove_file(project.work.join("c")).unwrap();
    project.assert_copy_is_right_after(&["c"]);
}

#[test]
fn a_name_told_of_before_the_copy_came_by_its_file_is_known_when_it_is_gone() {
    let project = Project::new();
    project.write("a/more", "1");
    project.write("top", "1");
    project.write("z/file", "first");
    let mut copy = project.copy("one", GroupSize { files: 1, bytes: 1 });
    copy.add_group(&project.on_work(), LATER).unwrap();
    project.link("z/file", "a/link");
    project.try_on_copy(&["a/link"]).unwrap().unwrap();
    let is_copied = || {
        let taken = project.try_on_copy(&["nothing"]).unwrap().unwrap();
        let held = project.held(&taken);
        held.contains_key(&b"z/file"[..])
    };
    while !is_copied() {
        copy.add_group(&project.on_work(), LATER).unwrap();
    }

    project.write("a/link", "second");
    fs::remove_file(project.work.join("a/link")).unwrap();
    let id = project.try_on_copy(&["a/link"]).unwrap().unwrap();
    assert_eq!(project.held(&id)[&b"z/file"[..]].1, b"second");
}

#[test]
fn linked_files_that_no_snapshot_holds_leave_no_names() {
    let project = Project::new();
    project.write(".gitignore", "build/\n");
    project.write("a", "1");
    project.copy_all("one", LATER);
    let names = || fs::read(project.store().join("file-names")).unwrap();
    let before = names();
    project.write("build/deep/program", "1");
    project.link("build/deep/program", "build/program");
    let id = project.try_on_copy(&["build"]).unwrap().unwrap();
    assert_eq!(project.names(&id), [".gitignore", "a"]);
    assert_eq!(names(), before);
}

#[test]
fn a_change_below_a_link_is_not_looked_for_behind_it() {
    let project = project_with_a_copied_file();
    let outside = project.root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::hard_link(project.work.join("a/file"), outside.join("other")).unwrap();
    symlink(&outside, project.work.join("way")).unwrap();
    project.write("a/file", "nobody tells of this");
    let id = project.try_on_copy(&["way/other"]).unwrap().unwrap();
    assert_eq!(project.held(&id)[&b"a/file"[..]].1, b"first");
}

#[test]
fn many_lost_contents_cost_no_git_for_each() {
    let mut project = Project::new();
    for name in 0..20 {
        project.write(format!("{name}"), format!("{name}"));
    }
    let whole = |project: &Project| {
        let all = GroupSize {
            files: 100,
            bytes: 1_000,
        };
        let mut copy = project.copy("one", all);
        copy.add_group(&project.on_work(), LATER).unwrap()
    };
    assert_eq!(whole(&project).read, 20);
    fs::remove_file(project.store().join("refs/programs/one")).unwrap();
    project.read(&["prune", "--expire=now"]);

    let real = project.git.clone();
    let started = project.root.join("started");
    let git = project.root.join("git");
    let script = format!(
        "#!/bin/sh\necho >> '{}'\nexec '{}' \"$@\"\n",
        started.display(),
        real.display()
    );
    write_program(&git, &script);
    project.git = git;
    assert_eq!(whole(&project).read, 20);
    project.git = real;
    let started = fs::read(started).unwrap().len();
    assert!(started < 20, "{started}");
    assert_eq!(project.held(&project.copied("one")), project.on_disk());
}

#[test]
fn a_snapshot_on_a_copy_has_git_go_through_no_earlier_ones() {
    let mut project = Project::new();
    project.write("file", "1");
    project.copy_all("other", LATER);
    project.copy_all("one", LATER);
    project.write("file", "2");
    let real = project.git.clone();
    let git = project.root.join("git");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *for-each-ref*) exit 1;; esac\nexec '{}' \"$@\"\n",
        real.display()
    );
    write_program(&git, &script);
    project.git = git;
    let id = project.try_on_copy(&["file"]);
    project.git = real;
    let id = id.unwrap().expect("no git has to look for the copy");
    assert_eq!(project.held(&id), project.on_disk());
}

#[test]
fn an_ignored_folder_that_could_not_be_told_from_a_file_is_looked_at_again() {
    if nix::unistd::geteuid().is_root() {
        // Root can enter every folder.
        return;
    }
    let mut project = Project::new();
    project.coverage.limits.ignored_file_bytes = None;
    project.write(".gitignore", "build\n");
    project.write("folder/build/out", "1");
    project.copy_all("one", LATER);
    for mode in [0o600, 0o755] {
        set_mode(project.work.join("folder"), mode);
        let taken = project.on_copy(&ToSnapshot {
            permissions: vec![path("folder")],
            ..ToSnapshot::default()
        });
        let id = taken.unwrap().unwrap();
        assert!(
            project.note(&id).may_leave_out(&path("folder/build/out")),
            "{mode:o}"
        );
        if mode == 0o755 {
            let left_out = [("folder/build".to_owned(), LeftOutReason::IgnoredFolder)];
            assert_eq!(project.left_out(&id), left_out);
        }
    }
}

#[test]
fn rules_that_change_behind_a_link_start_the_copy_over() {
    let project = Project::at("top/work");
    let top = project.root.join("top");
    fs::create_dir_all(top.join(".git/info")).unwrap();
    fs::write(top.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let rules = project.root.join("rules");
    fs::write(&rules, "").unwrap();
    symlink(&rules, top.join(".git/info/exclude")).unwrap();
    project.write("build/out", "1");
    project.write("c", "1");
    project.copy_all("one", LATER);
    fs::write(&rules, "build/\n").unwrap();
    assert_eq!(project.try_on_copy(&["c"]), Ok(None));
}

#[test]
fn a_git_folder_that_opens_or_closes_changes_what_is_a_repository() {
    if nix::unistd::geteuid().is_root() {
        // Root can read every folder.
        return;
    }
    let project = Project::new();
    project.write("inner/.git/HEAD", "ref: refs/heads/main\n");
    for folder in ["objects", "refs"] {
        fs::create_dir(project.work.join("inner/.git").join(folder)).unwrap();
    }
    project.write("inner/file", "1");
    project.write("c", "1");
    project.copy_all("one", LATER);
    let git = project.work.join("inner/.git");
    for mode in [0o000, 0o755] {
        set_mode(git.clone(), mode);
        let taken = project.on_copy(&ToSnapshot {
            permissions: vec![path("inner/.git")],
            ..ToSnapshot::default()
        });
        let id = taken.unwrap().unwrap();
        project.assert_is_whole(&id, &format!("{mode:o}"));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_change_through_a_name_told_in_other_letters_is_seen_under_the_other_one() {
    let project = Project::new();
    project.write("a", "first");
    fs::create_dir(project.work.join("Folder")).unwrap();
    project.link("a", "Folder/Other");
    project.copy_all("one", LATER);
    project.write("Folder/Other", "second");
    fs::remove_file(project.work.join("Folder/Other")).unwrap();
    project.assert_copy_is_right_after(&["folder/other"]);
}
