//! Runs inspections whose inspector changes the workspace, against a real checkpoint store, and
//! checks that the work is as it was after them.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Program;
use std::time::Duration;

use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use halter_core::helper::SharedModel;
use halter_core::inspector::{ToInspect, inspector};
use halter_core::model::{
    Block, DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest, StopReason,
};
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{
    Command, Event, InspectionEnd, SessionHandle, SessionSetup, inspect, open,
};
use halter_core::session_checkpoints::CheckpointSetup;
use halter_core::when_asked::WhenAsked;
use serde_json::json;
use tokio::time::timeout;

use crate::host_question::{SESSION, Scratch, clock, done, prompt_end, reply};
use crate::session_changes::real_store;
use crate::support::{while_it_goes_on, within_3_seconds};

type Setup = SessionSetup<halter_core::clock::ManualClock>;

/// A model that runs `commands` one by one in its second prompt, each as the call with its number,
/// and writes `theirs.txt` before the second one, as another program could.
struct Inspecting {
    script: ScriptedModel,
    workspace: PathBuf,
}

impl ModelClient for Inspecting {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        // One request lists the points and one asks for the first command.
        if self.script.requests().len() == 2 {
            fs::write(self.workspace.join("theirs.txt"), "theirs\n").expect("it is writable");
        }
        self.script.call(request, deltas).await
    }
}

fn runs(id: usize, command: &str) -> Result<ModelReply, ModelFailure> {
    let call = Block::ToolCall {
        id: format!("h{id}"),
        name: "shell".to_owned(),
        input: json!({"command": command}),
    };
    reply(StopReason::ToolUse, vec![call])
}

/// Settings under which git asks for no key and runs no hook, whatever the user's own say.
const OWN_SETTINGS: &str = "[commit]\ngpgsign = false\n[tag]\ngpgsign = false\n\
    [core]\nhooksPath = /dev/null\n";

/// Three files in the workspace of `scratch`, committed to a repository there.
fn make_work(scratch: &Scratch) -> PathBuf {
    let work = scratch.0.join("work");
    for name in ["edited.txt", "deleted.txt", "kept.txt"] {
        fs::write(work.join(name), "as it was\n").expect("the workspace is writable");
    }
    git(&work, &["init", "-q", "-b", "main"]);
    // For the git that an inspector runs, which finds the settings of whoever runs the tests.
    let settings = work.join(".git/config");
    let written = fs::read_to_string(&settings).expect("the repository has settings");
    fs::write(settings, written + OWN_SETTINGS).expect("they are writable");
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "Add the work"]);
    work
}

/// What git prints for `arguments` in `folder`, under a made-up name and with nothing of the settings
/// of whoever runs the tests.
fn git(folder: &Path, arguments: &[&str]) -> String {
    let ran = Program::new("git")
        .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
        .args(arguments)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("git runs");
    assert!(ran.status.success(), "{ran:?}");
    String::from_utf8(ran.stdout).expect("git prints text")
}

/// `setup` as in a benchmark's container: with no sandbox and nobody to ask.
fn outside(mut setup: Setup) -> Setup {
    setup.when_asked = WhenAsked::Refuse;
    setup.sandbox = SandboxSetting::Outside;
    setup.os_sandbox = None;
    setup
}

async fn with_store(scratch: &Scratch) -> Setup {
    let store = within_3_seconds(real_store(scratch, &clock())).await;
    let mut setup = scratch.setup(Policy::default());
    setup.checkpoints = CheckpointSetup::On(Box::new(store));
    setup
}

fn start(setup: Setup, commands: &[&str]) -> SessionHandle {
    let calls = commands
        .iter()
        .zip(1..)
        .map(|(command, id)| runs(id, command));
    let script = [done()].into_iter().chain(calls).chain([done()]);
    let model = Inspecting {
        script: ScriptedModel::new(script.collect()),
        workspace: setup.workspace.clone(),
    };
    let inspector = inspector(setup.profile.clone(), SharedModel::new(model));
    let work = ToInspect {
        messages: vec!["Make it work.".to_owned()],
        ..ToInspect::default()
    };
    inspect(setup, inspector, work, &[]).expect("the inspection starts")
}

/// What an inspection left, by its line in the record.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    put_back: Vec<String>,
    not_put_back: Vec<String>,
    repository_moved: bool,
    /// Whether there is a snapshot before it and one after it.
    snapshots: (bool, bool),
}

fn helpers_of(scratch: &Scratch) -> PathBuf {
    scratch.sessions().join(SESSION).join("helpers")
}

/// An inspection that is over: why it ended, what it left and what its commands answered.
async fn over(scratch: &Scratch, mut handle: SessionHandle) -> (EndReason, Left, Vec<Line>) {
    let helpers = helpers_of(scratch);
    all_events(&mut handle, &helpers).await;
    let end = within_3_seconds(handle.finish())
        .await
        .expect("the session ends cleanly");
    let mut before = false;
    let left = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::HelperStarted {
                workspace_before, ..
            } => {
                before = workspace_before.is_some();
                None
            }
            Entry::Inspected {
                put_back,
                not_put_back,
                repository_moved,
                workspace_after,
                ..
            } => Some(Left {
                put_back,
                not_put_back,
                repository_moved,
                snapshots: (before, workspace_after.is_some()),
            }),
            _ => None,
        });
    let own = read_lines(&helpers, "1").expect("the inspector has a record");
    (end, left.expect("the inspection has a line"), own)
}

/// Waits until the session tells of nothing more. It fails when neither the session nor the inspector
/// does anything for 3 seconds: the session tells nothing while its inspector works, and a busy
/// machine starts the many programs of a whole inspection slowly.
async fn all_events(handle: &mut SessionHandle, helpers: &Path) {
    let mut lines_before = 0;
    loop {
        match timeout(Duration::from_secs(3), handle.events.recv()).await {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(_) => {
                let lines = read_lines(helpers, "1").map_or(0, |own| own.len());
                assert!(lines > lines_before, "the inspection does nothing");
                lines_before = lines;
            }
        }
    }
}

/// Waits until a command of the inspector has made `file`. Like [`all_events`], it fails only when the
/// inspector does nothing for 3 seconds.
async fn until_there(file: &Path, helpers: &Path) {
    let look = async || {
        while !file.exists() {
            tokio::task::yield_now().await;
        }
    };
    let mut lines_before = 0;
    while timeout(Duration::from_secs(3), look()).await.is_err() {
        let lines = read_lines(helpers, "1").map_or(0, |own| own.len());
        assert!(lines > lines_before, "the inspection does nothing");
        lines_before = lines;
    }
}

fn answers(own: &[Line]) -> Vec<(ToolStatus, &str)> {
    let answer = |line: &'_ Line| matches!(line.entry, Entry::ToolCallFinished { .. });
    let lines = own.iter().filter(|line| answer(line));
    lines
        .map(|line| match &line.entry {
            Entry::ToolCallFinished { status, output, .. } => (*status, output.as_str()),
            _ => unreachable!("only answers are left"),
        })
        .collect()
}

/// The files of `work` with their text, without git's own.
fn files_in(work: &Path) -> BTreeMap<String, String> {
    let entries = fs::read_dir(work).expect("the workspace is there");
    entries
        .map(|entry| entry.expect("it can be read"))
        .filter(|entry| entry.file_name() != ".git")
        .map(|entry| {
            let text = fs::read_to_string(entry.path()).expect("it holds text");
            (entry.file_name().to_string_lossy().into_owned(), text)
        })
        .collect()
}

const CHANGES_FILES: &str = "echo more >> edited.txt; rm deleted.txt; echo new > new.txt";

#[tokio::test]
async fn files_an_inspection_changed_are_as_they_were_and_what_others_changed_stays() {
    let scratch = Scratch::new();
    let work = make_work(&scratch);
    let mut expected = files_in(&work);
    let setup = with_store(&scratch).await;

    // `theirs.txt` appears between the two commands.
    let handle = start(setup, &[CHANGES_FILES, "echo late > late.txt"]);
    let (end, left, _) = over(&scratch, handle).await;

    assert_eq!(end, EndReason::Completed);
    expected.insert("theirs.txt".to_owned(), "theirs\n".to_owned());
    assert_eq!(files_in(&work), expected);
    let put_back = ["deleted.txt", "edited.txt", "late.txt", "new.txt"];
    assert_eq!(
        left,
        Left {
            put_back: put_back.map(str::to_owned).to_vec(),
            not_put_back: Vec::new(),
            repository_moved: false,
            snapshots: (true, true),
        }
    );
}

#[tokio::test]
async fn an_open_session_shows_its_changes_to_an_inspector_and_keeps_them() {
    let scratch = Scratch::new();
    let work = make_work(&scratch);
    let setup = with_store(&scratch).await;
    let profile = setup.profile.clone();
    let own = ScriptedModel::new(vec![runs(1, "echo counted > edited.txt"), done()]);
    let mut session = open(setup, own, None).expect("the session opens");
    let send = |command| {
        let commands = session.commands.clone();
        async move { commands.send(command).await.expect("it takes commands") }
    };
    send(Command::Message("Count.".to_owned())).await;
    while_it_goes_on(prompt_end(&mut session.events)).await;
    let expected = files_in(&work);

    let model = ScriptedModel::new(vec![done(), runs(1, CHANGES_FILES), done()]);
    let inspector = inspector(profile, SharedModel::new(model.clone()));
    send(Command::Inspect(Box::new(inspector))).await;
    let end = while_it_goes_on(async {
        loop {
            let event = session.events.recv().await;
            if let Event::InspectionDone(end) = event.expect("the session goes on") {
                return end;
            }
        }
    })
    .await;

    let completed = InspectionEnd::Ended {
        end: EndReason::Completed,
        no_diff: None,
    };
    assert_eq!(end, completed);
    let told = format!("{:?}", model.requests()[1]);
    assert!(told.contains("+counted"), "{told}");
    assert_eq!(files_in(&work), expected);
    assert_eq!(expected["edited.txt"], "counted\n");
    send(Command::Close).await;
    let ended = within_3_seconds(session.finish()).await;
    ended.expect("the session ends cleanly");
}

#[tokio::test]
async fn a_stopped_inspection_puts_its_files_back_too() {
    let scratch = Scratch::new();
    let work = make_work(&scratch);
    let expected = files_in(&work);
    let setup = outside(with_store(&scratch).await);
    // The command tells that it runs by a file outside the workspace. It starts nothing after that,
    // since a process that is just being made can miss the signal to stop, and the test's clock
    // never comes to the moment when Halter kills it.
    let runs = scratch.0.join("runs");
    let command = format!("{CHANGES_FILES}; sleep 60 & : > {}; wait", runs.display());

    let handle = start(setup, &[&command]);
    until_there(&runs, &helpers_of(&scratch)).await;
    handle
        .commands
        .send(Command::Cancel)
        .await
        .expect("it runs");
    let (end, left, _) = over(&scratch, handle).await;

    assert_eq!(end, EndReason::Cancelled);
    assert_eq!(files_in(&work), expected);
    assert_eq!(left.put_back, ["deleted.txt", "edited.txt", "new.txt"]);
    assert_eq!(left.not_put_back, Vec::<String>::new());
}

#[tokio::test]
async fn git_commands_that_write_are_refused_and_the_repository_stays_where_it_was() {
    let scratch = Scratch::new();
    let work = make_work(&scratch);
    fs::write(work.join("edited.txt"), "not committed\n").expect("it is writable");
    let state = || git(&work, &["log", "--all", "--format=%H %D"]);
    let (before, files) = (state(), files_in(&work));
    let own = scratch.0.join("try");
    let in_a_scratch = format!(
        "git init -q --template= {0} && git -C {0} -c user.name=a -c user.email=a@example.com \
         -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -q --allow-empty \
         -m Try && git rev-list --count HEAD",
        own.display()
    );
    let setup = outside(with_store(&scratch).await);

    let commands = [
        "git commit -am Fix",
        "git stash",
        "git checkout -b other",
        "git status",
        &in_a_scratch,
    ];
    let (_, left, own_lines) = over(&scratch, start(setup, &commands)).await;

    let answers = answers(&own_lines);
    let statuses: Vec<ToolStatus> = answers.iter().map(|(status, _)| *status).collect();
    let refused = ToolStatus::RefusedByBoundary;
    let ran = ToolStatus::Completed;
    assert_eq!(statuses, [refused, refused, refused, ran, ran]);
    let why = answers[0].1;
    assert!(why.contains("`git commit -am Fix` could change"), "{why}");
    assert_eq!(answers[4].1.trim(), "exit code 0\n1");
    assert_eq!(state(), before);
    assert_eq!(files_in(&work).get("edited.txt"), files.get("edited.txt"));
    assert!(!left.repository_moved);
}

#[tokio::test]
async fn what_no_snapshot_covers_and_what_a_script_staged_are_told_of() {
    let scratch = Scratch::new();
    let work = make_work(&scratch);
    fs::create_dir(work.join("ignored")).expect("it is writable");
    for (name, text) in [
        (".gitignore", "ignored/\n"),
        ("stage.sh", "git add edited.txt\n"),
        ("ignored/a", "as it was\n"),
    ] {
        fs::write(work.join(name), text).expect("it is writable");
    }
    let setup = outside(with_store(&scratch).await);

    let command = "echo more >> ignored/a; echo x > edited.txt; sh stage.sh";
    let (_, left, _) = over(&scratch, start(setup, &[command])).await;

    assert_eq!(left.not_put_back, ["ignored"]);
    assert!(left.repository_moved);
}

#[tokio::test]
async fn a_repository_that_moved_all_the_same_is_told_of() {
    let scratch = Scratch::new();
    let work = make_work(&scratch);
    fs::write(work.join("release.sh"), "git tag v1\n").expect("it is writable");
    let setup = outside(with_store(&scratch).await);

    let (_, left, _) = over(&scratch, start(setup, &["sh release.sh"])).await;

    assert_eq!(git(&work, &["tag"]), "v1\n");
    assert!(left.repository_moved);
}

#[tokio::test]
async fn without_a_store_the_changed_files_are_named_and_no_folder_is_deleted() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    fs::write(work.join("edited.txt"), "as it was\n").expect("it is writable");
    fs::create_dir(work.join("src")).expect("it is writable");
    fs::write(work.join("src/kept.txt"), "kept\n").expect("it is writable");
    let setup = outside(scratch.setup(Policy::default()));

    let commands = [
        "echo more >> edited.txt; echo new > src/new.txt",
        "rm -rf src",
    ];
    let (_, left, own) = over(&scratch, start(setup, &commands)).await;

    assert_eq!(answers(&own)[1].0, ToolStatus::RefusedByBoundary);
    let named = ["edited.txt", "src/new.txt", "theirs.txt"];
    assert_eq!(
        left,
        Left {
            put_back: Vec::new(),
            not_put_back: named.map(str::to_owned).to_vec(),
            repository_moved: false,
            snapshots: (false, false),
        }
    );
}
