//! Tests of putting files back: each step changes only what it expected to find, never passes
//! through a link, and can be taken again.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::restore_files::restorer::Restorer;
use halter_core::restore_files::serve_steps::serve_steps;
use halter_core::restore_files::{
    Expected, LeftAlone, RestoreStep, StepOutcome, is_temporary_name,
};
use halter_core::sha256::sha256_hex;
use halter_core::workspace_path::WorkspacePath;

/// A made-up workspace with a folder outside it, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "restore-files-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        for folder in ["work", "outside"] {
            fs::create_dir_all(root.join(folder))
                .expect("the build's temporary folder is writable");
        }
        Scratch(root)
    }

    fn work(&self, inside: &str) -> PathBuf {
        self.0.join("work").join(inside)
    }

    fn write(&self, inside: &str, text: &str) {
        let file = self.work(inside);
        let folder = file.parent().expect("a file in the workspace has a folder");
        fs::create_dir_all(folder).expect("the scratch folder is writable");
        fs::write(file, text).expect("the scratch folder is writable");
    }

    fn read(&self, inside: &str) -> Option<String> {
        fs::read_to_string(self.work(inside)).ok()
    }

    /// Takes one step in a restore of its own.
    fn take(&self, step: &RestoreStep, contents: &str) -> StepOutcome {
        let mut restorer = Restorer::new(&self.work("")).expect("the workspace can be opened");
        let outcome = restorer.take(step, contents.as_bytes());
        restorer.finish().expect("the changes can be flushed");
        outcome
    }

    /// Every name in the workspace's top folder.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.work(""))
            .expect("the workspace can be listed")
            .map(|entry| {
                let name = entry.expect("the workspace can be listed").file_name();
                name.to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A folder left in the build's temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn path(text: &str) -> WorkspacePath {
    WorkspacePath::new(text).expect("the made-up path is sound")
}

fn file(text: &str) -> Expected {
    Expected::File {
        sha256: sha256_hex(text.as_bytes()),
    }
}

fn remove(at: &str, expected: Expected) -> RestoreStep {
    RestoreStep::Remove {
        path: path(at),
        expected,
        stays: Vec::new(),
    }
}

fn write_file(at: &str, expected: Expected) -> RestoreStep {
    RestoreStep::WriteFile {
        path: path(at),
        expected,
        mode: 0o644,
    }
}

fn write_link(at: &str, expected: Expected, target: &str) -> RestoreStep {
    RestoreStep::WriteLink {
        path: path(at),
        expected,
        target: target.into(),
    }
}

fn left_in_the_way(by: &str) -> StepOutcome {
    StepOutcome::LeftAlone(LeftAlone::InTheWay { path: path(by) })
}

const CHANGED: StepOutcome = StepOutcome::LeftAlone(LeftAlone::Changed);

#[test]
fn a_changed_file_gets_its_old_contents_and_bits_back() {
    let scratch = Scratch::new();
    scratch.write("a.txt", "new\r\n");
    let step = RestoreStep::WriteFile {
        path: path("a.txt"),
        expected: file("new\r\n"),
        // The set-user bit is not given back.
        mode: 0o4750,
    };
    assert_eq!(scratch.take(&step, "old\r\n"), StepOutcome::Done);
    assert_eq!(scratch.read("a.txt").as_deref(), Some("old\r\n"));
    let mode = fs::metadata(scratch.work("a.txt")).unwrap().mode();
    assert_eq!(mode & 0o7777, 0o750);
    assert_eq!(scratch.names(), ["a.txt"]);
}

#[test]
fn a_file_whose_bits_alone_changed_gets_them_back() {
    let scratch = Scratch::new();
    scratch.write("run.sh", "same");
    fs::set_permissions(scratch.work("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    let step = write_file("run.sh", file("same"));
    assert_eq!(scratch.take(&step, "same"), StepOutcome::Done);
    let mode = fs::metadata(scratch.work("run.sh")).unwrap().mode();
    assert_eq!(mode & 0o777, 0o644);
}

#[test]
fn a_file_given_the_set_user_bit_loses_it_again() {
    let scratch = Scratch::new();
    scratch.write("run.sh", "x");
    let set_user = fs::Permissions::from_mode(0o4644);
    fs::set_permissions(scratch.work("run.sh"), set_user).unwrap();
    let step = write_file("run.sh", file("x"));
    assert_eq!(scratch.take(&step, "x"), StepOutcome::Done);
    let mode = fs::metadata(scratch.work("run.sh")).unwrap().mode();
    assert_eq!(mode & 0o7777, 0o644);
}

#[test]
fn a_deleted_file_comes_back_with_the_folders_it_lay_in() {
    let scratch = Scratch::new();
    let step = write_file("a/b/c.txt", Expected::Nothing);
    assert_eq!(scratch.take(&step, "back"), StepOutcome::Done);
    assert_eq!(scratch.read("a/b/c.txt").as_deref(), Some("back"));
}

#[test]
fn a_created_file_is_removed_and_then_its_emptied_folder() {
    let scratch = Scratch::new();
    scratch.write("made/deep/a.txt", "a");
    let folder = |at: &str| RestoreStep::RemoveEmptyFolder { path: path(at) };
    assert_eq!(
        scratch.take(&folder("made/deep"), ""),
        left_in_the_way("made/deep")
    );
    let mut restorer = Restorer::new(&scratch.work("")).unwrap();
    for step in [
        remove("made/deep/a.txt", file("a")),
        folder("made/deep"),
        folder("made"),
    ] {
        assert_eq!(restorer.take(&step, b""), StepOutcome::Done, "{step:?}");
    }
    restorer.finish().unwrap();
    assert_eq!(scratch.names(), [] as [&str; 0]);
    assert_eq!(
        scratch.take(&folder("made"), ""),
        StepOutcome::AlreadyInPlace
    );
    assert_eq!(
        scratch.take(&folder("made/deep"), ""),
        StepOutcome::AlreadyInPlace
    );
}

#[test]
fn a_path_that_changed_since_the_plan_is_left_alone() {
    let scratch = Scratch::new();
    scratch.write("a.txt", "someone's");
    symlink("elsewhere", scratch.work("link")).unwrap();
    fs::create_dir(scratch.work("folder")).unwrap();
    for step in [
        write_file("a.txt", file("planned")),
        write_file("a.txt", Expected::Nothing),
        write_link("a.txt", file("planned"), "x"),
        remove("a.txt", file("planned")),
        remove("a.txt", Expected::Nothing),
        write_file("link", file("planned")),
        remove(
            "link",
            Expected::Link {
                target: b"other".into(),
            },
        ),
        write_file("folder", file("planned")),
        remove("folder", file("planned")),
        write_file("missing", file("planned")),
        write_file("missing/below", file("planned")),
    ] {
        assert_eq!(scratch.take(&step, "old"), CHANGED, "{step:?}");
    }
    assert_eq!(scratch.read("a.txt").as_deref(), Some("someone's"));
    assert_eq!(scratch.names(), ["a.txt", "folder", "link"]);
}

#[test]
fn taking_every_step_again_changes_nothing() {
    let scratch = Scratch::new();
    scratch.write("changed", "new");
    scratch.write("made", "made");
    symlink("new", scratch.work("link")).unwrap();
    let steps = [
        (remove("made", file("made")), ""),
        (remove("gone/for/good", file("x")), ""),
        (write_file("changed", file("new")), "old"),
        (write_file("back", Expected::Nothing), "back"),
        (
            write_link(
                "link",
                Expected::Link {
                    target: b"new".into(),
                },
                "old",
            ),
            "",
        ),
    ];
    let outcomes: Vec<StepOutcome> = steps
        .iter()
        .map(|(step, text)| scratch.take(step, text))
        .collect();
    assert_eq!(
        outcomes,
        [
            StepOutcome::Done,
            StepOutcome::AlreadyInPlace,
            StepOutcome::Done,
            StepOutcome::Done,
            StepOutcome::Done,
        ]
    );
    let number = fs::metadata(scratch.work("changed")).unwrap().ino();
    for (step, text) in &steps {
        assert_eq!(
            scratch.take(step, text),
            StepOutcome::AlreadyInPlace,
            "{step:?}"
        );
    }
    assert_eq!(fs::metadata(scratch.work("changed")).unwrap().ino(), number);
    assert_eq!(scratch.names(), ["back", "changed", "link"]);
}

#[test]
fn links_are_put_back_as_links_and_never_followed() {
    let scratch = Scratch::new();
    scratch.write("target.txt", "kept");
    symlink("target.txt", scratch.work("link")).unwrap();
    let expected = Expected::Link {
        target: b"target.txt".into(),
    };
    let step = write_link("link", expected.clone(), "old-target");
    assert_eq!(scratch.take(&step, ""), StepOutcome::Done);
    assert_eq!(
        fs::read_link(scratch.work("link")).unwrap(),
        Path::new("old-target")
    );

    symlink("target.txt", scratch.work("second")).unwrap();
    assert_eq!(
        scratch.take(&write_file("second", expected.clone()), "now a file"),
        StepOutcome::Done
    );
    assert_eq!(scratch.read("second").as_deref(), Some("now a file"));

    symlink("target.txt", scratch.work("third")).unwrap();
    assert_eq!(
        scratch.take(&remove("third", expected), ""),
        StepOutcome::Done
    );
    assert_eq!(scratch.read("target.txt").as_deref(), Some("kept"));
    assert_eq!(
        scratch.take(&write_link("fourth", Expected::Nothing, "x"), ""),
        StepOutcome::Done
    );
    assert_eq!(
        fs::read_link(scratch.work("fourth")).unwrap(),
        Path::new("x")
    );
}

#[test]
fn a_planted_link_does_not_carry_a_change_outside() {
    let scratch = Scratch::new();
    let outside = scratch.0.join("outside/a.txt");
    fs::write(&outside, "outside").unwrap();
    symlink(scratch.0.join("outside"), scratch.work("folder")).unwrap();

    let into = |step: &RestoreStep| scratch.take(step, "stolen");
    assert_eq!(
        into(&write_file("folder/new.txt", Expected::Nothing)),
        left_in_the_way("folder")
    );
    assert_eq!(into(&write_file("folder/a.txt", file("outside"))), CHANGED);
    assert_eq!(
        into(&remove("folder/a.txt", file("outside"))),
        StepOutcome::AlreadyInPlace
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
    assert_eq!(fs::read_dir(scratch.0.join("outside")).unwrap().count(), 1);
}

#[test]
fn a_file_goes_where_a_folder_stood_once_nothing_is_left_in_it() {
    let scratch = Scratch::new();
    scratch.write("thing/sub/made.txt", "made");
    fs::create_dir_all(scratch.work("thing/empty/deeper")).unwrap();
    let put_back = write_file("thing", Expected::Nothing);
    assert_eq!(
        scratch.take(&put_back, "a file"),
        left_in_the_way("thing/sub/made.txt")
    );
    assert!(scratch.work("thing/empty/deeper").is_dir());

    assert_eq!(
        scratch.take(&remove("thing/sub/made.txt", file("made")), ""),
        StepOutcome::Done
    );
    assert_eq!(scratch.take(&put_back, "a file"), StepOutcome::Done);
    assert_eq!(scratch.read("thing").as_deref(), Some("a file"));
}

#[test]
fn a_write_that_fails_leaves_the_empty_folder_in_its_place() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.work("thing/inner")).unwrap();
    // Longer than either system lets a link's target be.
    let step = write_link("thing", Expected::Nothing, &"x".repeat(5_000));
    assert!(matches!(
        scratch.take(&step, ""),
        StepOutcome::LeftAlone(LeftAlone::Failed { .. })
    ));
    assert!(scratch.work("thing/inner").is_dir());
    assert_eq!(scratch.names(), ["thing"]);
}

#[test]
fn a_file_where_a_folder_goes_stops_what_lies_below_it() {
    let scratch = Scratch::new();
    scratch.write("dir", "made by someone");
    let put_back = write_file("dir/a.txt", Expected::Nothing);
    assert_eq!(scratch.take(&put_back, "a"), left_in_the_way("dir"));
    assert_eq!(
        scratch.take(&remove("dir", file("made by someone")), ""),
        StepOutcome::Done
    );
    assert_eq!(scratch.take(&put_back, "a"), StepOutcome::Done);
    assert_eq!(scratch.read("dir/a.txt").as_deref(), Some("a"));
}

#[test]
fn a_named_pipe_is_neither_read_nor_replaced() {
    let scratch = Scratch::new();
    let made = std::process::Command::new("mkfifo")
        .arg(scratch.work("pipe"))
        .status();
    assert!(made.unwrap().success());
    assert_eq!(
        scratch.take(&write_file("pipe", Expected::Nothing), "x"),
        left_in_the_way("pipe")
    );
    assert_eq!(scratch.take(&write_file("pipe", file("x")), "x"), CHANGED);
    assert_eq!(scratch.take(&remove("pipe", file("x")), ""), CHANGED);
}

#[test]
fn a_leftover_temporary_file_is_removed_whatever_the_step_does_next() {
    let scratch = Scratch::new();
    scratch.write("a.txt", "new");
    let name = format!(".halter-restore-{}.tmp", &sha256_hex(b"a.txt")[..16]);
    assert!(is_temporary_name(name.as_bytes()));
    for (contents, outcome) in [
        ("new", StepOutcome::AlreadyInPlace),
        ("old", StepOutcome::Done),
        ("older", CHANGED),
    ] {
        scratch.write(&name, "half a fi");
        assert_eq!(
            scratch.take(&write_file("a.txt", file("new")), contents),
            outcome
        );
        assert_eq!(scratch.names(), ["a.txt"], "{contents}");
    }
}

#[test]
fn only_a_restores_own_names_are_taken_for_temporary_ones() {
    assert!(is_temporary_name(b".halter-restore-0123456789abcdef.tmp"));
    for name in [
        &b".halter-restore-0123456789abcde.tmp"[..],
        b".halter-restore-0123456789abcdefg.tmp",
        b".halter-restore-0123456789abcdeg.tmp",
        b".halter-restore-0123456789abcdef",
        b"halter-restore-0123456789abcdef.tmp",
    ] {
        assert!(!is_temporary_name(name));
    }
}

#[test]
fn a_hard_link_to_a_file_that_stays_does_not_stop_a_removal() {
    let scratch = Scratch::new();
    scratch.write("made", "same");
    fs::hard_link(scratch.work("made"), scratch.work("MADE2")).unwrap();
    let step = RestoreStep::Remove {
        path: path("made"),
        expected: file("same"),
        stays: vec![path("MADE2"), path("missing"), path("no/folder")],
    };
    assert_eq!(scratch.take(&step, ""), StepOutcome::Done);
    assert_eq!(scratch.names(), ["MADE2"]);
}

#[test]
fn a_name_that_stays_and_leads_to_the_same_file_keeps_it() {
    let scratch = Scratch::new();
    scratch.write("Folder/Readme.md", "text");
    let step = RestoreStep::Remove {
        path: path("Folder/Readme.md"),
        expected: file("text"),
        stays: vec![path("folder/README.md")],
    };
    // Only a disk that ignores letter case has one file for both names.
    let one_file = scratch.work("folder/README.md").exists();
    let outcome = scratch.take(&step, "");
    if one_file {
        let stays = path("folder/README.md");
        assert_eq!(
            outcome,
            StepOutcome::LeftAlone(LeftAlone::SameFile { stays })
        );
        assert_eq!(scratch.read("Folder/Readme.md").as_deref(), Some("text"));
    } else {
        assert_eq!(outcome, StepOutcome::Done);
    }
}

#[test]
fn a_change_the_system_does_not_allow_is_named_and_the_path_stays() {
    if nix::unistd::geteuid().is_root() {
        // Root may write a read-only folder. The sandbox's tests cover a refusal for root too.
        return;
    }
    let scratch = Scratch::new();
    scratch.write("locked/a.txt", "new");
    fs::set_permissions(scratch.work("locked"), fs::Permissions::from_mode(0o555)).unwrap();
    let outcome = scratch.take(&remove("locked/a.txt", file("new")), "");
    fs::set_permissions(scratch.work("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        matches!(outcome, StepOutcome::LeftAlone(LeftAlone::Refused { .. })),
        "{outcome:?}"
    );
    assert_eq!(scratch.read("locked/a.txt").as_deref(), Some("new"));
}

#[test]
fn steps_are_read_with_their_contents_and_answered_one_by_one() {
    let scratch = Scratch::new();
    let odd = r#"{"request":"take","step":{"step":"write_file","path":"odd\\x0aname","expected":{"expected":"nothing"},"mode":420},"bytes":4}"#;
    let link = r#"{"request":"take","step":{"step":"write_link","path":"link","expected":{"expected":"nothing"},"target":"\\xff"},"bytes":0}"#;
    let input = format!("{odd}\na\nb\n{link}\n{{\"request\":\"finish\"}}\n");
    let mut output = Vec::new();
    serve_steps(&scratch.work(""), &mut input.as_bytes(), &mut output).unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "{\"outcome\":\"done\"}\n{\"outcome\":\"done\"}\nnull\n"
    );
    assert_eq!(scratch.read("odd\nname").as_deref(), Some("a\nb\n"));
    assert_eq!(scratch.names(), ["link", "odd\nname"]);
}

#[test]
fn a_restore_that_is_cut_off_or_misread_stops_with_the_reason() {
    let scratch = Scratch::new();
    let serve = |input: &str| {
        let mut output = Vec::new();
        serve_steps(&scratch.work(""), &mut input.as_bytes(), &mut output).unwrap_err()
    };
    assert!(serve("").contains("cannot be understood"));
    assert!(serve("{}\n").contains("cannot be understood"));
    let short = r#"{"request":"take","step":{"step":"write_file","path":"a","expected":{"expected":"nothing"},"mode":420},"bytes":9}"#;
    assert!(serve(&format!("{short}\nabc")).contains("contents cannot be read"));
    let outside = short.replace("\"a\"", "\"../a\"");
    assert!(serve(&format!("{outside}\n123456789")).contains("does not lie below"));
    assert_eq!(scratch.names(), [] as [&str; 0]);
}
