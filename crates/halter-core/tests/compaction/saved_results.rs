//! Which files hold the results of turns that left the model's view.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use halter_core::active_path::active_path;
use halter_core::attached_files::{Attached, with_attached};
use halter_core::digest::SavedResult;
use halter_core::saved_results::{SavedResults, save_results};
use halter_core::tool::output_file::{OutputFolder, OutputLimits};
use serde_json::json;

use crate::made_up_record::Record;

/// A session folder that is gone when the test ends.
pub(crate) struct SessionFolder(PathBuf);

impl SessionFolder {
    pub(crate) fn new(name: &str) -> SessionFolder {
        let name = format!("halter-saved-results-{name}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).expect("the folder can be made");
        SessionFolder(path)
    }

    pub(crate) fn outputs(&self, per_session: u64) -> OutputFolder {
        let limits = OutputLimits {
            per_session,
            ..OutputLimits::DEFAULT
        };
        OutputFolder::new(&self.0, limits)
    }

    /// The names of the files in the outputs folder with what each holds.
    pub(crate) fn files(&self) -> BTreeMap<String, String> {
        let Ok(entries) = fs::read_dir(self.0.join("outputs")) else {
            return BTreeMap::new();
        };
        let entry = |path: &Path| {
            let name = path.file_name().expect("it has a name").to_string_lossy();
            let text = fs::read_to_string(path).expect("it can be read");
            (name.into_owned(), text)
        };
        entries
            .map(|found| entry(&found.expect("the folder can be read").path()))
            .collect()
    }

    fn put(&self, name: &str, text: &str) {
        let folder = self.0.join("outputs");
        fs::create_dir_all(&folder).expect("the folder can be made");
        fs::write(folder.join(name), text).expect("the file can be written");
    }
}

impl Drop for SessionFolder {
    fn drop(&mut self) {
        // One that is left behind harms no other test.
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ROOM: u64 = 10_000;

fn save(record: &Record, outputs: &OutputFolder, after_seq: u64) -> SavedResults {
    let through_seq = record.lines.len() as u64 - 1;
    save_results(
        outputs,
        &active_path(&record.lines),
        after_seq,
        through_seq,
        20,
    )
}

fn files(of: &[(&str, &str)]) -> BTreeMap<String, String> {
    of.iter()
        .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
        .collect()
}

/// A command whose output was cut to `output`, and whose full output went to `output_file`.
fn long_command(record: &mut Record, output: &str, output_file: Option<&str>) -> u64 {
    let input = json!({"command": "make"});
    record.asks_for("shell", &input);
    let number = record.starts("shell", &input);
    let mut finished = json!({"call_id": "call_1", "status": "completed", "output": output,
        "exit_code": 0, "duration_ms": 5, "bytes_left_out": 900});
    if let Some(file) = output_file {
        finished["output_file"] = json!(file);
    }
    record.add("tool_call_finished", finished);
    number
}

#[test]
fn each_result_that_leaves_is_a_file_named_after_its_call() {
    let folder = SessionFolder::new("each");
    let mut record = Record::new();
    record.run("old", 0, "gone before\n");
    let after_seq = record.lines.len() as u64 - 1;
    let failed = record.run("make", 2, "no rule\n");
    let edit = record.edit("a.rs", "completed", "edited a.rs");
    record.asks_for("shell", &json!({"command": "make"}));
    record.ends("not_run", None, "not run");
    let saved = save(&record, &folder.outputs(ROOM), after_seq);
    assert_eq!((failed, edit), (5, 8));
    assert_eq!(
        folder.files(),
        files(&[
            ("5.txt", "exit code 2\nno rule\n"),
            ("8.txt", "edited a.rs")
        ])
    );
    let results = BTreeMap::from([(failed, SavedResult::Whole), (edit, SavedResult::Whole)]);
    let messages = BTreeSet::new();
    assert_eq!(saved, SavedResults { results, messages });
}

#[test]
fn the_full_output_of_a_long_command_stays_and_a_file_with_less_says_so() {
    let folder = SessionFolder::new("long");
    let mut record = Record::new();
    folder.put("2.txt", "all of it");
    let whole = long_command(
        &mut record,
        "exit code 0\nall\nnpm was refused",
        Some("outputs/2.txt"),
    );
    folder.put("5.txt", "the first bytes");
    let start = "the\n[900 bytes left out. Only the first 15 bytes are in $HALTER_OUTPUTS/5.txt]";
    let started = long_command(&mut record, start, Some("outputs/5.txt"));
    let unsaved = long_command(&mut record, "exit code 0\nshown", None);
    let gone = long_command(
        &mut record,
        "exit code 0\nstill shown",
        Some("outputs/11.txt"),
    );
    assert_eq!((whole, started, unsaved, gone), (2, 5, 8, 11));
    let outputs = folder.outputs(ROOM);
    // The second time stands for a session that was cut off before its next line.
    for _ in 0..2 {
        let saved = save(&record, &outputs, 0);
        assert_eq!(
            folder.files(),
            files(&[
                ("11-shown.txt", "exit code 0\nstill shown"),
                ("2-shown.txt", "exit code 0\nall\nnpm was refused"),
                ("2.txt", "all of it"),
                ("5-shown.txt", start),
                ("5.txt", "the first bytes"),
                ("8-shown.txt", "exit code 0\nshown"),
            ])
        );
        let long = |has_all| SavedResult::Long {
            has_all,
            has_shown: true,
        };
        assert_eq!(
            saved.results,
            BTreeMap::from([
                (whole, long(true)),
                (started, long(false)),
                (unsaved, SavedResult::Shown),
                (gone, SavedResult::Shown),
            ])
        );
    }
}

#[test]
fn a_long_output_of_a_background_job_is_in_the_jobs_own_file() {
    let folder = SessionFolder::new("job");
    folder.put("job-1.txt", "all that job 1 printed");
    let mut record = Record::new();
    let of_job = long_command(&mut record, "the start", Some("outputs/job-1.txt"));
    let gone = long_command(&mut record, "the start", Some("outputs/job-2.txt"));
    let saved = save(&record, &folder.outputs(ROOM), 0);
    let has_shown = true;
    assert_eq!(
        saved.results,
        BTreeMap::from([
            (of_job, SavedResult::OfJob { job: 1, has_shown }),
            (gone, SavedResult::Shown),
        ])
    );
    assert_eq!(folder.files()["job-1.txt"], "all that job 1 printed");
}

#[test]
fn a_long_output_whose_shown_part_has_no_room_says_so() {
    let folder = SessionFolder::new("no-room");
    let mut record = Record::new();
    folder.put("2.txt", "all of it");
    let shown = "x".repeat(200);
    let number = long_command(&mut record, &shown, Some("outputs/2.txt"));
    long_command(&mut record, &shown, None);
    let saved = save(&record, &folder.outputs(100), 0);
    let long = SavedResult::Long {
        has_all: true,
        has_shown: false,
    };
    assert_eq!(saved.results, BTreeMap::from([(number, long)]));
    assert_eq!(folder.files(), files(&[("2.txt", "all of it")]));
}

#[test]
fn a_file_with_less_than_the_model_was_shown_gives_way_to_all_of_it() {
    let folder = SessionFolder::new("less");
    let mut record = Record::new();
    folder.put("2.txt", "the first by");
    let input = json!({"url": "https://example.com"});
    record.asks_for("web_fetch", &input);
    let number = record.starts("web_fetch", &input);
    let finished = json!({"call_id": "call_1", "status": "completed", "exit_code": null,
        "output": "the first bytes and the last", "duration_ms": 5, "bytes_left_out": 0,
        "output_file": "outputs/2.txt"});
    record.add("tool_call_finished", finished);
    let saved = save(&record, &folder.outputs(ROOM), 0);
    assert_eq!(
        saved.results,
        BTreeMap::from([(number, SavedResult::Whole)])
    );
    assert_eq!(
        folder.files(),
        files(&[("2.txt", "the first bytes and the last")])
    );
}

#[test]
fn a_result_that_names_another_file_gets_a_file_of_its_own() {
    let folder = SessionFolder::new("other");
    let mut record = Record::new();
    let input = json!({"path": "plan.pdf"});
    record.asks_for("view", &input);
    let number = record.starts("view", &input);
    let finished = json!({"call_id": "call_1", "status": "completed", "output": "3 pages",
        "exit_code": null, "duration_ms": 5, "bytes_left_out": 0,
        "output_file": "outputs/2-text.txt"});
    record.add("tool_call_finished", finished);
    folder.put("2-text.txt", "the pages");
    let saved = save(&record, &folder.outputs(ROOM), 0);
    assert_eq!(
        saved.results,
        BTreeMap::from([(number, SavedResult::Whole)])
    );
    assert_eq!(
        folder.files(),
        files(&[("2-text.txt", "the pages"), ("2.txt", "3 pages")])
    );
}

#[test]
fn a_long_message_is_a_file_too_also_one_that_left_before() {
    let folder = SessionFolder::new("messages");
    let mut record = Record::new();
    let old = record.prompt("a log of 21 character");
    record.prompt("one of 20 characters");
    let after_seq = record.lines.len() as u64 - 1;
    record.add(
        "user_message",
        json!({"prompt": 1, "text": "another long message, sent later"}),
    );
    let saved = save(&record, &folder.outputs(ROOM), after_seq);
    assert_eq!(saved.messages, BTreeSet::from([old, 3]));
    assert_eq!(
        folder.files(),
        files(&[
            ("1.txt", "a log of 21 character"),
            ("3.txt", "another long message, sent later"),
        ])
    );
}

#[test]
fn what_has_no_room_is_named_by_nobody_and_the_rest_is_saved() {
    let folder = SessionFolder::new("full");
    let mut record = Record::new();
    record.run("long", 0, &"x".repeat(200));
    let short = record.run("short", 0, "ok\n");
    record.prompt(&"y".repeat(200));
    let saved = save(&record, &folder.outputs(100), 0);
    let results = BTreeMap::from([(short, SavedResult::Whole)]);
    let messages = BTreeSet::new();
    assert_eq!(saved, SavedResults { results, messages });
    assert_eq!(folder.files(), files(&[("5.txt", "exit code 0\nok\n")]));
}

#[test]
fn saving_again_replaces_a_file_that_was_cut_off_and_takes_no_more_room() {
    let folder = SessionFolder::new("again");
    let mut record = Record::new();
    let number = record.run("make", 0, &"x".repeat(50));
    folder.put(&format!("{number}.txt"), "exit co");
    let outputs = folder.outputs(100);
    let once = save(&record, &outputs, 0);
    assert_eq!(save(&record, &outputs, 0), once);
    assert_eq!(once.results, BTreeMap::from([(number, SavedResult::Whole)]));
    let text = format!("exit code 0\n{}", "x".repeat(50));
    assert_eq!(folder.files(), files(&[("2.txt", &text)]));
}

#[test]
fn a_file_stays_as_it_was_when_what_would_replace_it_has_no_room() {
    let folder = SessionFolder::new("stays");
    let mut record = Record::new();
    let number = record.run("make", 0, &"x".repeat(50));
    folder.put("2.txt", "the page as it came");
    assert_eq!(number, 2);
    let saved = save(&record, &folder.outputs(80), 0);
    assert_eq!(saved, SavedResults::default());
    assert_eq!(folder.files(), files(&[("2.txt", "the page as it came")]));
}

#[test]
fn a_file_that_is_replaced_no_longer_counts_against_the_sessions_room() {
    let folder = SessionFolder::new("replaced");
    let mut record = Record::new();
    let first = record.run("make", 0, &"x".repeat(38));
    let second = record.run("make", 0, &"y".repeat(38));
    folder.put("2.txt", &"z".repeat(50));
    // What a process that was stopped while it replaced one left behind.
    folder.put("2.txt.new", "exit");
    let saved = save(&record, &folder.outputs(105), 0);
    let whole = SavedResult::Whole;
    assert_eq!(
        saved.results,
        BTreeMap::from([(first, whole), (second, whole)])
    );
    let text = |of: &str| format!("exit code 0\n{}", of.repeat(38));
    assert_eq!(
        folder.files(),
        files(&[("2.txt", &text("x")), ("5.txt", &text("y"))])
    );
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_a_file_gives_way_and_never_took_any_room() {
    let folder = SessionFolder::new("link");
    let mut record = Record::new();
    let first = record.run("make", 0, "one");
    let second = record.run("make", 0, "two");
    let outputs = folder.0.join("outputs");
    fs::create_dir_all(&outputs).expect("the folder can be made");
    let target = "t".repeat(200);
    std::os::unix::fs::symlink(&target, outputs.join("2.txt")).expect("the link can be made");
    let saved = save(&record, &folder.outputs(ROOM), 0);
    let whole = SavedResult::Whole;
    assert_eq!(
        saved.results,
        BTreeMap::from([(first, whole), (second, whole)])
    );
    assert!(!outputs.join(&target).exists());
}

#[test]
fn a_folder_in_the_place_of_a_file_is_left_alone() {
    let folder = SessionFolder::new("folder");
    let mut record = Record::new();
    record.run("make", 0, "ok");
    let there = folder.0.join("outputs").join("2.txt");
    fs::create_dir_all(there.join("inside")).expect("the folder can be made");
    let saved = save(&record, &folder.outputs(ROOM), 0);
    assert_eq!(saved, SavedResults::default());
    assert!(there.join("inside").is_dir());
    assert!(!folder.0.join("outputs").join("2.txt.new").exists());
}

#[test]
fn a_short_message_is_a_file_when_the_text_of_one_that_came_with_it_has_no_other() {
    let folder = SessionFolder::new("attached");
    let attached = |text: Option<&str>| {
        let file = Attached {
            name: "a.pdf".to_owned(),
            uri: "file:///work/a.pdf".to_owned(),
            text: text.map(str::to_owned),
        };
        with_attached("Fix [1].", &[file])
    };
    let copy = json!([{"path": "a.pdf", "bytes": 2, "sha256": "1", "kind": "pdf", "pages": 1,
        "original": "outputs/attached-1.pdf"}]);
    let mut record = Record::new();
    let from_an_editor = record.prompt(&attached(Some("one line")));
    record.prompt(&attached(None));
    let looks_attached =
        "What is\n\n<attached_files>\n[1] \"a\" at \"b\"\n<file number=\"0\">\nc\n</file>\n?";
    record.prompt(looks_attached);
    let copied = json!({"prompt": 1, "text": attached(Some("one line")), "attached": copy});
    record.add("prompt_started", copied);
    let path = active_path(&record.lines);
    let saved = save_results(&folder.outputs(ROOM), &path, 0, 4, 1_000);
    assert_eq!(saved.messages, BTreeSet::from([from_an_editor, 3]));
    assert_eq!(
        folder.files(),
        files(&[
            ("1.txt", &attached(Some("one line"))),
            ("3.txt", looks_attached)
        ])
    );
}
