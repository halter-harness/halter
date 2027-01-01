//! What a part of the work changed, read from a real checkpoint store.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::sorting::SnapshotLimits;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::clock::SystemClock;
use halter_core::event::Line;
use halter_core::parts::{changed_by_command, part_facts};
use halter_core::policy::CheckpointSettings;
use halter_core::rewind::differences::{FileContents, HeldFile};
use halter_core::rewind::part_changes::{
    ChangedLines, PartChanges, part_changes, part_differences,
};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::steps::Steps;
use serde_json::{Value, json};

use crate::scratch::Scratch;

/// A project with a checkpoint store.
pub(crate) struct Project {
    pub(crate) folder: PathBuf,
    jobs: StoreJobs,
    pub(crate) checkpoints: CheckpointSetup,
}

impl Project {
    pub(crate) async fn new(scratch: &Scratch) -> Project {
        let folder = scratch.path().join("project");
        let store = scratch.path().join("store");
        for folder in [&folder, &store] {
            fs::create_dir(folder).unwrap();
        }
        let entry = Path::new(env!("CARGO_BIN_EXE_halter")).to_owned();
        let paths = StorePaths {
            git: "/usr/bin/git".into(),
            store,
            workspace: folder.clone(),
        };
        let jobs = StoreJobs::new(StorePlace::Outside(entry), paths);
        let settings = CheckpointSettings::default();
        let name = "project-1".to_owned();
        let program = "program-1".to_owned();
        let store =
            CheckpointStore::open(jobs.clone(), name, program, &settings, &SystemClock).await;
        Project {
            folder,
            jobs,
            checkpoints: CheckpointSetup::On(Box::new(store.unwrap())),
        }
    }

    pub(crate) fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        let path = self.folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    pub(crate) async fn snapshot(&self) -> String {
        let limits = SnapshotLimits::DEFAULT;
        let mut ignore = |_| ();
        let taken = self
            .jobs
            .snapshot("session-1", &limits, &SystemClock, &mut ignore);
        taken.await.unwrap()
    }

    /// What the steps with these inputs, tools and snapshots around them changed.
    async fn changes(&self, steps: &[(&str, Value, &str, &str)]) -> Option<PartChanges> {
        let steps = Steps::of_prompt(&record(steps).iter().collect::<Vec<_>>(), 1);
        let all = 0..steps.all().len();
        let snapshots = part_facts(&steps, all).snapshots.unwrap();
        let changes = part_changes(&snapshots, &self.checkpoints, None, &SystemClock);
        changes.await.unwrap()
    }
}

/// The lines of a session with one prompt, on which `steps` were done.
pub(crate) fn record(steps: &[(&str, Value, &str, &str)]) -> Vec<Line> {
    let first = include_str!("../../../halter-core/tests/fixtures/record.jsonl").lines();
    let first: Value = serde_json::from_str(first.take(1).collect::<String>().as_str()).unwrap();
    let mut lines = vec![
        first,
        json!({"type": "prompt_started", "prompt": 1, "text": "add a leap year test"}),
    ];
    for (name, input, before, after) in steps {
        lines.push(
            json!({"type": "tool_call_started", "call_id": "call_1", "name": name,
            "input": input, "before_sha256": null, "after_sha256": null,
            "workspace_before": before}),
        );
        lines.push(
            json!({"type": "tool_call_finished", "call_id": "call_1", "status": "completed",
            "output": "", "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0,
            "workspace_after": after}),
        );
    }
    let numbered = (0u64..).zip(lines).map(|(seq, mut line)| {
        line["seq"] = json!(seq);
        line["parent"] = json!(seq.checked_sub(1));
        line["ts"] = json!("2026-12-24T00:00:00.000Z");
        serde_json::from_value(line).unwrap()
    });
    numbered.collect()
}

fn command() -> Value {
    json!({"command": "make"})
}

fn edit(path: &str) -> Value {
    json!({"path": path, "old_text": "a", "new_text": "b"})
}

/// The files of `changes` with the lines that were added and removed.
fn told(changes: &PartChanges) -> Vec<(&str, Option<(usize, usize)>)> {
    let lines = |ChangedLines { added, removed }| (added, removed);
    let files = changes.files.iter();
    files
        .map(|file| (file.path.as_str(), file.lines.map(lines)))
        .collect()
}

#[tokio::test]
async fn a_part_changed_what_differs_between_its_ends_and_its_steps_did() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    project.write(".gitignore", "cache/\n*.local\n");
    project.write("dates.py", "a\nb\nc\n");
    project.write("theirs.txt", "one\n");
    let start = project.snapshot().await;
    project.write("dates.py", "a\nB\nC\nc\n");
    project.write("draft.txt", "x\n");
    let edited = project.snapshot().await;
    project.write("theirs.txt", "two\n");
    let between = project.snapshot().await;
    fs::remove_file(project.folder.join("draft.txt")).unwrap();
    project.write("cache/made", "x\n");
    project.write("cache/notes.txt", "x\n");
    project.write("made.local", "x\n");
    project.write("own.local", "x\n");
    project.write("logo.png", b"\0\x01\xff");
    let end = project.snapshot().await;

    let first = ("edit", edit("dates.py"), &*start, &*edited);
    let second = ("edit", edit("cache/notes.txt"), &*between, &*end);
    let third = ("edit", edit("own.local"), &*end, &*end);
    let one = project.changes(std::slice::from_ref(&first)).await.unwrap();
    assert_eq!(
        told(&one),
        [("dates.py", Some((2, 1))), ("draft.txt", Some((1, 0)))]
    );
    let both = project.changes(&[first, second, third]).await.unwrap();
    assert_eq!(
        told(&both),
        [
            ("cache/notes.txt", None),
            ("dates.py", Some((2, 1))),
            ("logo.png", None),
            ("own.local", Some((1, 0))),
        ]
    );
    assert_eq!((both.more, both.may_be_more), (0, false));

    let gone = "1".repeat(40);
    let lost = ("shell", command(), &*start, &*gone);
    assert_eq!(project.changes(&[lost]).await, None);
    let back = ("shell", command(), &*gone, &*end);
    let first = ("shell", command(), &*start, &*edited);
    let lost = ("shell", command(), &*edited, &*gone);
    assert_eq!(project.changes(&[first, lost, back]).await, None);
}

#[tokio::test]
async fn an_edited_file_is_named_once_by_its_own_path() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    project.write(".gitignore", "*.local\n");
    project.write("src/a.py", "a\n");
    project.write("own.local", "a\n");
    symlink("own.local", project.folder.join("link")).unwrap();
    let start = project.snapshot().await;
    project.write("src/a.py", "b\n");
    let next = project.snapshot().await;
    project.write("own.local", "b\n");
    let end = project.snapshot().await;
    let dots = ("edit", edit("src/../src/a.py"), &*start, &*next);
    let link = ("edit", edit("link"), &*next, &*end);
    let changes = project.changes(&[dots, link]).await.unwrap();
    assert_eq!(
        told(&changes),
        [("own.local", Some((1, 1))), ("src/a.py", Some((1, 1)))]
    );
    // Outside the project no snapshot shows it, whatever else changed meanwhile.
    let outside = ("edit", edit("/tmp/notes.txt"), &*next, &*end);
    let changes = project.changes(&[outside]).await.unwrap();
    assert_eq!(told(&changes), [("/tmp/notes.txt", None)]);
}

#[tokio::test]
async fn what_the_snapshots_leave_out_is_named_or_said_to_be_missing() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    let large = |bytes| vec![b'a'; bytes];
    project.write(".gitignore", "*.log\n");
    project.write("same.csv", large(11_000_000));
    let start = project.snapshot().await;
    project.write("big.csv", large(11_000_000));
    project.write("big.log", large(11_000_000));
    let next = project.snapshot().await;
    let made = ("shell", command(), &*start, &*next);
    let changes = project.changes(&[made]).await.unwrap();
    assert_eq!(told(&changes), [("big.csv", None)]);
    assert!(!changes.may_be_more);

    let git = Command::new("git")
        .args(["init", "--quiet", "vendor"])
        .current_dir(&project.folder)
        .status();
    assert!(git.unwrap().success());
    let end = project.snapshot().await;
    let made = ("shell", command(), &*next, &*end);
    assert!(project.changes(&[made]).await.unwrap().may_be_more);
    let same = ("shell", command(), &*end, &*end);
    let changes = project.changes(&[same]).await.unwrap();
    assert_eq!(told(&changes), []);
    assert!(changes.may_be_more);
    // The edit tool names what it writes.
    let edited = ("edit", edit("big.csv"), &*next, &*end);
    assert!(!project.changes(&[edited]).await.unwrap().may_be_more);
}

#[tokio::test]
async fn a_part_that_changed_very_many_files_says_how_many_are_not_named() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    let start = project.snapshot().await;
    for number in 0..502 {
        project.write(&format!("made/{number:03}"), "");
    }
    let end = project.snapshot().await;
    let made = ("shell", command(), &*start, &*end);
    let changes = project.changes(&[made]).await.unwrap();
    assert_eq!((changes.files.len(), changes.more), (500, 2));
    assert_eq!(told(&changes)[0], ("made/000", Some((0, 0))));
}

#[tokio::test]
async fn what_a_command_changed_is_read_with_the_text_on_both_sides() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    project.write("dates.py", "a\nb\n");
    let before = project.snapshot().await;
    project.write("dates.py", "a\nc\n");
    project.write("made.txt", "x\n");
    let after = project.snapshot().await;
    let steps = [("shell", command(), before.as_str(), after.as_str())];
    let steps = Steps::of_prompt(&record(&steps).iter().collect::<Vec<_>>(), 1);
    let snapshots = changed_by_command(&steps, 0).unwrap();

    let read = part_differences(&snapshots, &project.checkpoints, None, &SystemClock).await;

    let read = read.unwrap().unwrap();
    assert_eq!(
        told(&read.changes),
        [("dates.py", Some((1, 1))), ("made.txt", Some((1, 0)))]
    );
    let text = |held: &Option<HeldFile>| match held {
        Some(HeldFile::File {
            contents: FileContents::Text(text),
            ..
        }) => Some(text.clone()),
        _ => None,
    };
    let held: Vec<_> = read
        .held
        .iter()
        .map(|file| (file.path.as_str(), text(&file.then), text(&file.now)))
        .collect();
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        held,
        [
            ("dates.py", some("a\nb\n"), some("a\nc\n")),
            ("made.txt", None, some("x\n"))
        ]
    );
}
