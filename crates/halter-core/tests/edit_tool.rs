//! Edits real files in a scratch folder through the edit tool.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::tool::edit::{EditInput, EditPlan, apply_edit, plan_edit, temporary_path};
use halter_core::tool::edit_step::{EditReply, EditRequest, EditStep, answer};
use sha2::{Digest, Sha256};

const SESSION: &str = "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90";
const DATES: &str = "def days_between(start, end):\n    return end - start\n";

/// A folder under the system's temporary folder, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-edit-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(path.join("src")).expect("the temporary folder is writable");
        Scratch(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).expect("the scratch file can be written");
        path
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("the scratch file can be read")
    }

    /// The names in a folder of the workspace, sorted.
    fn names_in(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.0.join(folder))
            .expect("the folder can be listed")
            .map(|entry| {
                entry
                    .expect("the entry can be read")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn input(path: &str, old_text: &str, new_text: &str) -> EditInput {
    EditInput {
        path: path.to_owned(),
        old_text: old_text.to_owned(),
        new_text: new_text.to_owned(),
    }
}

fn plan(scratch: &Scratch, input: &EditInput) -> Result<EditPlan, String> {
    plan_edit(input, scratch.path(), SESSION, "call_1").map_err(|error| error.to_string())
}

fn apply(plan: &EditPlan) -> Result<String, String> {
    apply_edit(plan).map_err(|error| error.to_string())
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .concat()
}

#[test]
fn one_exact_match_is_replaced() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());
    let edit = input(
        "src/dates.py",
        "return end - start",
        "return (end - start).days",
    );

    let plan = plan(&scratch, &edit).unwrap();
    let shown = apply(&plan);

    let edited = "def days_between(start, end):\n    return (end - start).days\n";
    assert_eq!(
        shown.as_deref(),
        Ok("edited src/dates.py: replaced 1 line with 1 line")
    );
    assert_eq!(scratch.read("src/dates.py"), edited);
    assert_eq!(plan.before_sha256, Some(sha256(DATES.as_bytes())));
    assert_eq!(plan.after_sha256, sha256(edited.as_bytes()));
    assert_eq!(scratch.names_in("src"), ["dates.py"]);
}

#[test]
fn planning_writes_nothing() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());

    plan(&scratch, &input("src/dates.py", "end - start", "0")).unwrap();
    plan(&scratch, &input("src/new.py", "", "x = 1\n")).unwrap();

    assert_eq!(scratch.read("src/dates.py"), DATES);
    assert_eq!(scratch.names_in("src"), ["dates.py"]);
}

#[test]
fn line_counts_in_the_summary_follow_the_texts() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());

    let plan = plan(&scratch, &input("src/dates.py", DATES, "")).unwrap();

    assert_eq!(
        apply(&plan).as_deref(),
        Ok("edited src/dates.py: replaced 2 lines with nothing")
    );
    assert_eq!(scratch.read("src/dates.py"), "");
}

#[test]
fn text_that_is_not_there_is_refused() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());

    let refused = plan(&scratch, &input("src/dates.py", "return start", "x"));

    assert_eq!(
        refused,
        Err("old_text was not found in src/dates.py".to_owned())
    );
}

#[test]
fn text_that_appears_more_than_once_is_refused_with_the_count() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", b"a = 1\na = 1\na = 1\n");

    let refused = plan(&scratch, &input("src/dates.py", "a = 1", "a = 2"));

    assert_eq!(
        refused,
        Err(
            "old_text appears 3 times in src/dates.py, so add surrounding lines until it \
             matches once"
                .to_owned()
        )
    );
}

#[test]
fn overlapping_matches_count_as_more_than_one() {
    let scratch = Scratch::new();
    scratch.write("src/word.txt", "aéaéa".as_bytes());

    let refused = plan(&scratch, &input("src/word.txt", "aéa", "b"));

    assert_eq!(
        refused,
        Err(
            "old_text appears 2 times in src/word.txt, so add surrounding lines until it \
             matches once"
                .to_owned()
        )
    );
}

#[test]
fn a_missing_file_is_refused_unless_old_text_is_empty() {
    let scratch = Scratch::new();

    let refused = plan(&scratch, &input("src/dates.py", "x", "y"));

    assert_eq!(refused, Err("src/dates.py does not exist".to_owned()));
}

#[test]
fn a_file_that_is_not_utf8_is_refused() {
    let scratch = Scratch::new();
    scratch.write("src/data.bin", b"a\xffb");

    let refused = plan(&scratch, &input("src/data.bin", "a", "c"));

    assert_eq!(refused, Err("src/data.bin is not valid UTF-8".to_owned()));
}

#[test]
fn a_folder_or_an_empty_path_is_refused() {
    let scratch = Scratch::new();

    assert_eq!(
        plan(&scratch, &input("src", "x", "y")),
        Err("src is not a file".to_owned())
    );
    assert_eq!(
        plan(&scratch, &input("", "x", "y")),
        Err("\"\" does not name a file".to_owned())
    );
}

#[test]
fn empty_old_text_creates_the_file_and_its_folders() {
    let scratch = Scratch::new();

    let plan = plan(&scratch, &input("pkg/sub/new.py", "", "x = 1\ny = 2\n")).unwrap();
    let shown = apply(&plan);

    assert_eq!(shown.as_deref(), Ok("created pkg/sub/new.py with 2 lines"));
    assert_eq!(scratch.read("pkg/sub/new.py"), "x = 1\ny = 2\n");
    assert_eq!(plan.before_sha256, None);
    assert_eq!(plan.after_sha256, sha256(b"x = 1\ny = 2\n"));
    assert_eq!(scratch.names_in("pkg/sub"), ["new.py"]);
}

#[test]
fn empty_old_text_on_a_file_that_exists_is_refused() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());

    let refused = plan(&scratch, &input("src/dates.py", "", "x"));

    assert_eq!(
        refused,
        Err(
            "old_text is empty or missing, which creates a file, but src/dates.py already exists"
                .to_owned()
        )
    );
    assert_eq!(scratch.read("src/dates.py"), DATES);
}

#[test]
fn an_absolute_path_is_used_as_given() {
    let scratch = Scratch::new();
    let elsewhere = Scratch::new();
    let file = elsewhere.write("notes.txt", b"draft\n");
    let shown = file.display().to_string();

    let plan = plan(&scratch, &input(&shown, "draft", "final")).unwrap();
    apply(&plan).unwrap();

    assert_eq!(elsewhere.read("notes.txt"), "final\n");
}

#[test]
fn a_symbolic_link_is_followed_and_stays_a_link() {
    let scratch = Scratch::new();
    scratch.write("src/real.py", DATES.as_bytes());
    symlink("real.py", scratch.path().join("src/link.py")).unwrap();

    let plan = plan(&scratch, &input("src/link.py", "end - start", "0")).unwrap();
    apply(&plan).unwrap();

    let link = fs::symlink_metadata(scratch.path().join("src/link.py")).unwrap();
    assert!(link.file_type().is_symlink());
    assert_eq!(
        scratch.read("src/real.py"),
        "def days_between(start, end):\n    return 0\n"
    );
}

#[test]
fn a_link_to_a_missing_file_is_refused() {
    let scratch = Scratch::new();
    symlink("missing.py", scratch.path().join("src/link.py")).unwrap();

    let refused = plan(&scratch, &input("src/link.py", "", "x"));

    assert_eq!(
        refused,
        Err("src/link.py is a symbolic link to a file that does not exist".to_owned())
    );
}

#[test]
fn the_file_keeps_its_permissions() {
    let scratch = Scratch::new();
    let script = scratch.write("src/run.sh", b"echo one\n");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o751)).unwrap();

    let plan = plan(&scratch, &input("src/run.sh", "one", "two")).unwrap();
    apply(&plan).unwrap();

    let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o751);
    assert_eq!(scratch.read("src/run.sh"), "echo two\n");
}

#[test]
fn the_temporary_file_sits_beside_the_file_whatever_the_call_id() {
    let target = Path::new("/work/src/dates.py");

    let hostile = temporary_path(target, SESSION, "../../etc/passwd");
    let same = temporary_path(target, SESSION, "../../etc/passwd");
    let other_call = temporary_path(target, SESSION, "call_2");

    assert_eq!(hostile.parent(), Some(Path::new("/work/src")));
    assert_eq!(hostile, same);
    assert_ne!(hostile, other_call);
    let name = hostile.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with(".halter-edit-"), "{name}");
    assert_eq!(hostile.extension(), Some("tmp".as_ref()));
}

#[test]
fn a_temporary_file_left_by_an_interrupted_try_is_replaced() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());
    let plan = plan(&scratch, &input("src/dates.py", "end - start", "0")).unwrap();
    let temporary = temporary_path(
        &scratch.path().join("src/dates.py").canonicalize().unwrap(),
        SESSION,
        "call_1",
    );
    fs::write(&temporary, b"half of an earlier try").unwrap();

    let shown = apply(&plan);

    assert!(shown.is_ok(), "{shown:?}");
    assert_eq!(
        scratch.read("src/dates.py"),
        "def days_between(start, end):\n    return 0\n"
    );
    assert_eq!(scratch.names_in("src"), ["dates.py"]);
}

#[test]
fn a_file_changed_after_planning_is_left_alone() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());
    let plan = plan(&scratch, &input("src/dates.py", "end - start", "0")).unwrap();
    scratch.write("src/dates.py", b"changed by someone else\n");

    let refused = apply(&plan);

    assert_eq!(
        refused,
        Err("src/dates.py changed while the edit was being made, so it was left as it was".into())
    );
    assert_eq!(scratch.read("src/dates.py"), "changed by someone else\n");
    assert_eq!(scratch.names_in("src"), ["dates.py"]);
}

#[test]
fn a_create_never_replaces_a_file_that_appeared_after_planning() {
    let scratch = Scratch::new();
    let plan = plan(&scratch, &input("src/new.py", "", "x = 1\n")).unwrap();
    scratch.write("src/new.py", b"made by someone else\n");

    let refused = apply(&plan);

    assert_eq!(
        refused,
        Err("src/new.py changed while the edit was being made, so it was left as it was".into())
    );
    assert_eq!(scratch.read("src/new.py"), "made by someone else\n");
    assert_eq!(scratch.names_in("src"), ["new.py"]);
}

#[test]
fn an_empty_file_can_be_filled() {
    let scratch = Scratch::new();
    scratch.write("src/__init__.py", b"");

    let plan = plan(&scratch, &input("src/__init__.py", "", "x = 1\n")).unwrap();
    let shown = apply(&plan);

    assert_eq!(
        shown.as_deref(),
        Ok("edited src/__init__.py: replaced nothing with 1 line")
    );
    assert_eq!(scratch.read("src/__init__.py"), "x = 1\n");
    assert_eq!(plan.before_sha256, Some(sha256(b"")));
}

#[test]
fn a_file_that_cannot_be_written_is_not_replaced() {
    let scratch = Scratch::new();
    let file = scratch.write("src/vendored.py", b"x = 1\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    // A process with the power to write any file, such as root in a container, may edit it.
    let writable = fs::OpenOptions::new().append(true).open(&file).is_ok();

    let planned = plan(&scratch, &input("src/vendored.py", "1", "2"));

    if writable {
        assert!(planned.is_ok(), "{planned:?}");
    } else {
        assert_eq!(planned, Err("src/vendored.py is read-only".to_owned()));
    }
}

#[test]
fn a_path_that_does_not_end_in_a_file_name_is_refused() {
    let scratch = Scratch::new();

    let refused = plan(&scratch, &input("new/..", "", "x"));

    assert_eq!(refused, Err("\"new/..\" does not name a file".to_owned()));
    assert_eq!(scratch.names_in(""), ["src"]);
}

#[test]
fn a_path_that_cannot_be_looked_up_says_why() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());

    let refused = plan(&scratch, &input("src/dates.py/inner.py", "", "x"));

    assert!(
        refused
            .as_ref()
            .is_err_and(|text| text.starts_with("src/dates.py/inner.py cannot be read: ")),
        "{refused:?}"
    );
}

#[test]
fn special_mode_bits_do_not_carry_over_to_the_new_file() {
    let scratch = Scratch::new();
    let script = scratch.write("src/tool.sh", b"echo one\n");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o4755)).unwrap();

    let plan = plan(&scratch, &input("src/tool.sh", "one", "two")).unwrap();
    apply(&plan).unwrap();

    let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o755);
}

fn step_request(scratch: &Scratch, step: EditStep) -> EditRequest {
    EditRequest {
        step,
        input: EditInput {
            path: "src/dates.py".to_owned(),
            old_text: "end - start".to_owned(),
            new_text: "(end - start).days".to_owned(),
        },
        workspace: scratch.path().to_owned(),
        session_id: SESSION.to_owned(),
        call_id: "call_1".to_owned(),
    }
}

/// The two hashes the plan step gives.
fn planned(scratch: &Scratch) -> (Option<String>, String) {
    match answer(&step_request(scratch, EditStep::Plan)) {
        EditReply::Planned {
            before_sha256,
            after_sha256,
        } => (before_sha256, after_sha256),
        other => panic!("the edit should plan: {other:?}"),
    }
}

#[test]
fn a_step_by_step_edit_is_made_when_the_file_is_as_planned() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());
    let (before_sha256, after_sha256) = planned(&scratch);

    let reply = answer(&step_request(
        &scratch,
        EditStep::Apply {
            before_sha256,
            after_sha256,
        },
    ));

    assert!(matches!(reply, EditReply::Made { .. }), "{reply:?}");
    assert!(scratch.read("src/dates.py").contains("(end - start).days"));
}

#[test]
fn a_step_by_step_edit_writes_nothing_when_the_file_changed_after_the_plan() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());
    let (before_sha256, after_sha256) = planned(&scratch);
    let changed = format!("{DATES}# changed by someone else\n");
    scratch.write("src/dates.py", changed.as_bytes());

    let reply = answer(&step_request(
        &scratch,
        EditStep::Apply {
            before_sha256,
            after_sha256,
        },
    ));

    assert_eq!(
        reply,
        EditReply::Refused {
            text: "src/dates.py changed while the edit was being made, so it was left as it was"
                .to_owned()
        }
    );
    assert_eq!(scratch.read("src/dates.py"), changed);
}

#[test]
fn the_landing_step_tells_a_made_edit_from_one_not_made() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());
    let (before_sha256, after_sha256) = planned(&scratch);
    let landing = EditStep::Landing {
        before_sha256: before_sha256.clone(),
        after_sha256: Some(after_sha256.clone()),
    };
    assert_eq!(
        answer(&step_request(&scratch, landing.clone())),
        EditReply::NotLanded
    );
    answer(&step_request(
        &scratch,
        EditStep::Apply {
            before_sha256,
            after_sha256,
        },
    ));
    assert_eq!(answer(&step_request(&scratch, landing)), EditReply::Landed);
    scratch.write("src/dates.py", b"something else\n");
    assert!(matches!(
        answer(&step_request(
            &scratch,
            EditStep::Landing {
                before_sha256: None,
                after_sha256: Some("0".repeat(64)),
            }
        )),
        EditReply::Unknown { .. }
    ));
}

#[test]
fn a_refused_plan_says_why() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());
    let mut request = step_request(&scratch, EditStep::Plan);
    request.input.old_text = "not in the file".to_owned();
    assert_eq!(
        answer(&request),
        EditReply::Refused {
            text: "old_text was not found in src/dates.py".to_owned()
        }
    );
}

#[test]
fn a_step_by_step_edit_writes_nothing_when_only_the_after_hash_differs() {
    let scratch = Scratch::new();
    scratch.write("src/dates.py", DATES.as_bytes());
    let (before_sha256, _) = planned(&scratch);

    let reply = answer(&step_request(
        &scratch,
        EditStep::Apply {
            before_sha256,
            after_sha256: "0".repeat(64),
        },
    ));

    assert!(matches!(reply, EditReply::Refused { .. }), "{reply:?}");
    assert_eq!(scratch.read("src/dates.py"), DATES);
}

#[test]
fn a_path_that_starts_with_a_variable_makes_no_folder_of_that_name() {
    let scratch = Scratch::new();
    for path in ["$HALTER_PAGES/a.md", "${HALTER_OUTPUTS}/a.md"] {
        let error = plan(&scratch, &input(path, "", "words")).unwrap_err();
        let start = format!("{path} starts with a variable, which this tool doesn't know.");
        assert!(error.starts_with(&start), "{error}");
    }
    // Any other name with a dollar is a name.
    assert!(plan(&scratch, &input("$notes/a.md", "", "words")).is_ok());
}
