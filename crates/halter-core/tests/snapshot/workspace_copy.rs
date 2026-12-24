//! Tests of the copy of a workspace that is made group by group.

use std::collections::BTreeSet;
use std::fs;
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

use crate::changed_files::{Changer, Numbers};
use crate::{Project, SESSION, path};

/// A time long after every file here was last changed.
const LATER: Timestamp = Timestamp::MAX;

const FEW: GroupSize = GroupSize {
    files: 2,
    bytes: 1_000,
};

impl Project {
    fn copy(&self, program: &str, enough: GroupSize) -> WorkspaceCopy {
        WorkspaceCopy::new(&self.store(), program, &self.coverage, enough)
    }

    /// Adds groups until the copy is whole. Returns how many files were read for it.
    fn copy_all(&self, program: &str, now: Timestamp) -> usize {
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

    fn copied(&self, program: &str) -> String {
        let id = fs::read_to_string(self.store().join("refs/programs").join(program));
        id.expect("the copy has begun").trim().to_owned()
    }

    fn try_on_copy(&self, changed: &[&str]) -> Result<Option<String>, CheckpointFailure> {
        self.on_copy(&ToSnapshot {
            changed: changed.iter().map(|text| path(text)).collect(),
            wanted: Vec::new(),
        })
    }

    /// Takes a snapshot for an edit of `file`.
    fn before_an_edit(&self, file: &str) -> String {
        let taken = self.on_copy(&ToSnapshot {
            changed: Vec::new(),
            wanted: vec![path(file)],
        });
        let taken = taken.expect("the snapshot is taken");
        taken.expect("the copy has begun")
    }

    fn on_copy(&self, paths: &ToSnapshot) -> Result<Option<String>, CheckpointFailure> {
        let git = self.on_work();
        let whose = (SESSION, "one");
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
    };
    let mut done: Vec<String> = (0..80).map(|_| changer.change()).collect();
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
    assert_copy_is_whole(125);
}

#[test]
fn a_copy_with_yet_other_changes_on_the_way_is_whole_too() {
    assert_copy_is_whole(254);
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
    let first = copy.add_group(&project.on_work(), LATER).unwrap();
    assert!(!first.is_whole && first.read > 0, "{first:?}");
    assert_eq!(project.copy_all("two", LATER), 15 - first.read);
    assert_eq!(project.held(&project.copied("two")), project.on_disk());
    project.write("3/deep/1", "changed");
    assert_eq!(project.copy_all("three", LATER), 1);
    assert_eq!(project.held(&project.copied("three")), project.on_disk());
    // A whole copy is not made again.
    let again = project
        .copy("three", FEW)
        .add_group(&project.on_work(), LATER);
    let nothing = CopiedGroup {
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
    assert_eq!(project.copy_all("two", LATER), 2);
    assert_eq!(project.held(&project.copied("two")), project.on_disk());
}

#[test]
fn ignored_files_count_towards_a_group_too() {
    let project = Project::new();
    project.write(".gitignore", "*.log\n");
    for folder in 0..40 {
        project.write(format!("{folder}/some.log"), "large");
    }
    // Each group is over once the top folder, one more or all that are opened at once are listed.
    for (files, bytes, groups) in [(1, 1_000, 41), (1_000, 7, 2)] {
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
    for number in 0..101 {
        project.write(format!("{number}"), format!("{number}"));
    }
    let mut copy = project.copy("two", many);
    assert!(copy.add_group(&project.on_work(), LATER).unwrap().is_whole);
    assert!(is_to_pack());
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
