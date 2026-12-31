//! Runs sessions in the sandbox whose model asks for a copy of a file outside the project, and
//! checks what each answer does and which copies the user is never asked about.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use halter_core::approval::{Decision, Finding, Question};
use halter_core::copy_out::{COPY_OUT, copy_tool};
use halter_core::event::{Entry, Line, SessionChange, ToolStatus};
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::policy::Policy;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, SessionSetup, start};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::host_question::{SESSION, Scratch, clock, done, end_of, reply};
use crate::support::within_3_seconds;

fn call(at: usize, name: &str, input: Value) -> Result<ModelReply, ModelFailure> {
    let call = Block::ToolCall {
        id: format!("call_{at}"),
        name: name.to_owned(),
        input,
    };
    reply(StopReason::ToolUse, vec![call])
}

/// A project with a finished report, and a home folder with a Desktop.
fn with_a_report() -> Scratch {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.0.join("home/Desktop")).expect("the folder is writable");
    let report = scratch.0.join("work/report.sh");
    fs::write(&report, "the report\n").expect("the folder is writable");
    fs::set_permissions(&report, fs::Permissions::from_mode(0o755)).expect("the file is ours");
    scratch
}

/// Runs a session whose model makes `calls`, one in each reply, and answers each question with what
/// `answer` returns for it. Returns how each call ended.
async fn run(
    scratch: &Scratch,
    when_asked: WhenAsked,
    calls: Vec<(&str, Value)>,
    mut answer: impl FnMut(&Question) -> Decision,
) -> Vec<(ToolStatus, String)> {
    run_opening(scratch, when_asked, calls, |question| {
        (None, answer(question))
    })
    .await
}

/// As [`run`], where an answer can also open a folder to commands, as the key for it does.
async fn run_opening(
    scratch: &Scratch,
    when_asked: WhenAsked,
    calls: Vec<(&str, Value)>,
    mut answer: impl FnMut(&Question) -> (Option<String>, Decision),
) -> Vec<(ToolStatus, String)> {
    let mut setup = SessionSetup {
        when_asked,
        ..scratch.setup(Policy::default())
    };
    let sandbox = setup.os_sandbox.as_ref().expect("the setup has a sandbox");
    let folder = scratch.sessions().join(SESSION);
    setup.added_tools = vec![copy_tool(sandbox, &setup.workspace, &folder, clock())];
    let calls = calls.into_iter().enumerate();
    let calls = calls.map(|(at, (name, input))| call(at, name, input));
    let model = ScriptedModel::new(calls.chain([done()]).collect());
    let mut session = start(
        setup,
        "Put the report on my Desktop.".to_owned(),
        model,
        None,
    )
    .expect("the session starts");
    while let Some(event) = within_3_seconds(session.events.recv()).await {
        let Event::Recorded(Line { entry, .. }) = event else {
            continue;
        };
        if let Entry::ApprovalRequested {
            call_id, question, ..
        } = entry
        {
            let (opened_folder, decision) = answer(&question);
            let opens = opened_folder.is_some().then(|| {
                Command::Change(SessionChange {
                    opened_folder,
                    ..SessionChange::default()
                })
            });
            let decide = Command::Decide { call_id, decision };
            for command in opens.into_iter().chain([decide]) {
                let sent = session.commands.send(command).await;
                sent.expect("the session goes on");
            }
        }
    }
    end_of(session).await.expect("the session ends cleanly");
    let results = scratch.lines().into_iter();
    results
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { status, output, .. } => Some((status, output)),
            _ => None,
        })
        .collect()
}

fn copy(to: &str) -> (&'static str, Value) {
    (COPY_OUT, json!({"from": "report.sh", "to": to}))
}

fn is_about_a_copy(question: &Question) -> bool {
    matches!(question, Question::ToolCall { findings, .. } if matches!(**findings, [Finding::CopiesOut { .. }]))
}

#[tokio::test]
async fn a_yes_copies_one_file_and_leaves_the_folder_closed() {
    let scratch = with_a_report();
    let desktop = scratch.0.join("home/Desktop");
    let write = format!("echo more > {}", desktop.join("more").display());
    let calls = vec![
        copy(desktop.join("report.sh").to_str().unwrap()),
        ("shell", json!({ "command": write })),
        copy("~/Desktop/second.sh"),
    ];
    let mut asked = 0;
    let results = run(&scratch, WhenAsked::Ask, calls, |question| {
        assert!(is_about_a_copy(question), "{question:?}");
        asked += 1;
        Decision::Allowed
    })
    .await;

    assert_eq!(asked, 2, "one yes is for one copy");
    let copied = desktop.join("report.sh");
    let said = format!("Copied report.sh to {} (11 bytes).", copied.display());
    assert_eq!(results[0], (ToolStatus::Completed, said));
    assert_eq!(fs::read_to_string(&copied).unwrap(), "the report\n");
    let rights = fs::metadata(&copied).unwrap().permissions().mode();
    assert_eq!(rights & 0o111, 0, "a copy is no program");
    assert!(results[1].1.contains("copy_out"), "{}", results[1].1);
    assert!(!desktop.join("more").exists());
    assert_eq!(results[2].0, ToolStatus::Completed);
}

#[tokio::test]
async fn a_yes_that_opens_the_folder_makes_the_copy_and_lets_commands_write_there() {
    let scratch = with_a_report();
    let desktop = scratch.0.join("home/Desktop");
    let write = |path: &str| {
        let path = scratch.0.join("home").join(path);
        (
            "shell",
            json!({"command": format!("echo more > {}", path.display())}),
        )
    };
    let calls = vec![
        copy("~/Desktop/report.sh"),
        // The folder is open by now, so commands can make this copy themselves.
        copy("~/Desktop/second.sh"),
        write("Desktop/more"),
        write("other"),
    ];
    let mut offered = Vec::new();
    let results = run_opening(&scratch, WhenAsked::Ask, calls, |question| {
        let Question::ToolCall { findings, .. } = question else {
            panic!("{question:?}");
        };
        let [Finding::CopiesOut { opens }] = &**findings else {
            panic!("{findings:?}");
        };
        offered.push(opens.clone());
        (opens.clone(), Decision::Allowed)
    })
    .await;

    assert_eq!(offered, [Some(desktop.display().to_string())]);
    assert!(results[1].1.contains("themselves"), "{}", results[1].1);
    assert_eq!(results[0].0, ToolStatus::Completed);
    assert_eq!(fs::read_to_string(desktop.join("more")).unwrap(), "more\n");
    assert!(!scratch.0.join("home/other").exists());
}

#[tokio::test]
async fn a_no_copies_nothing_and_is_not_asked_for_again() {
    let scratch = with_a_report();
    let calls = vec![copy("~/Desktop/report.sh"), copy("~/Desktop/report.sh")];
    let mut asked = 0;
    let results = run(&scratch, WhenAsked::Ask, calls, |_| {
        asked += 1;
        Decision::Refused
    })
    .await;
    assert_eq!(asked, 1);
    assert_eq!(
        results
            .iter()
            .map(|(status, _)| *status)
            .collect::<Vec<_>>(),
        [ToolStatus::RefusedByBoundary; 2]
    );
    assert_eq!(
        fs::read_dir(scratch.0.join("home/Desktop"))
            .unwrap()
            .count(),
        0
    );
}

#[tokio::test]
async fn a_copy_that_can_not_be_made_is_never_asked_about() {
    let scratch = with_a_report();
    let home = scratch.0.join("home");
    for folder in [
        ".ssh/keys",
        ".config",
        "Library/LaunchAgents",
        "Pictures/2027",
    ] {
        fs::create_dir_all(home.join(folder)).unwrap();
    }
    fs::write(home.join(".ssh/id_example"), "a made-up key").unwrap();
    fs::write(home.join("Desktop/taken.sh"), "the user's own").unwrap();
    symlink(home.join("nowhere"), home.join("Desktop/link.sh")).unwrap();
    symlink(home.join(".config"), home.join("Desktop/settings")).unwrap();
    symlink(home.join("Pictures/2027"), home.join("Desktop/photos")).unwrap();
    symlink(home.join("Pictures"), scratch.0.join("work/out")).unwrap();
    symlink(home.join(".ssh/id_example"), scratch.0.join("work/key")).unwrap();
    let from = |from: &str| (COPY_OUT, json!({"from": from, "to": "~/Desktop/new"}));
    let work = scratch.0.join("work/copy.sh");
    let linked_out = scratch.0.join("work/out/report.sh");
    // Without the second slash this lies at the top of the disk, and the user would read `~`.
    let above = format!("~/{}/Desktop/new", home.display());
    let cases = [
        (copy("~/report.sh"), "whole home folder"),
        (copy("~/.config/report.sh"), "starts with a dot"),
        (copy("~/Desktop/settings/report.sh"), "starts with a dot"),
        (copy("~/.ssh/report.sh"), "hidden"),
        (copy("~/.ssh/none/report.sh"), "hidden"),
        (copy("~/.ssh/keys"), "hidden"),
        (copy("~/.netrc"), "hidden"),
        (copy("~/.ssh/keys/"), "hidden"),
        (
            copy("~/Desktop/photos/report.sh"),
            "/home/Pictures/2027. Name that",
        ),
        (
            copy(linked_out.to_str().unwrap()),
            "/home/Pictures. Name that",
        ),
        (copy(&above), "no `//`"),
        (copy("~/Library/LaunchAgents/report.plist"), "trusts"),
        (copy("/etc/report.sh"), "system's folders"),
        (copy("~/Desktop/.zshrc"), "a dot in front of its name"),
        (copy("~/Desktop/../report.sh"), "no `..`"),
        (copy("Desktop/report.sh"), "a full path"),
        (copy("~/Desktop"), "is a folder"),
        (copy("~/Desktop/"), "is a folder"),
        (copy("~/Desktop/a\u{202e}b"), "U+202E"),
        (copy("~/Music/report.sh"), "can't be used"),
        (copy("~/Desktop/taken.sh"), "never replaces"),
        (copy("~/Desktop/link.sh"), "never replaces"),
        (copy(work.to_str().unwrap()), "with the shell"),
        (from("none.sh"), "there is no such file"),
        (from("."), "it is a folder"),
        (from("key"), "can't be copied"),
        ((COPY_OUT, json!({"from": "report.sh"})), "does not fit"),
    ];
    let (calls, words): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
    // More calls than one session may make in a row.
    for (calls, words) in calls.chunks(7).zip(words.chunks(7)) {
        let results = run(&scratch, WhenAsked::Ask, calls.to_vec(), |question| {
            panic!("the user was asked: {question:?}")
        })
        .await;
        assert_eq!(results.len(), calls.len());
        for ((status, said), words) in results.iter().zip(words) {
            assert_ne!(*status, ToolStatus::Completed, "{said}");
            assert!(said.contains(words), "{words}: {said}");
        }
        fs::remove_dir_all(scratch.sessions().join(SESSION)).unwrap();
    }
    assert!(!home.join("Desktop/new").exists());
    let taken = fs::read_to_string(home.join("Desktop/taken.sh")).unwrap();
    assert_eq!(taken, "the user's own");
}

#[tokio::test]
async fn a_setting_never_says_yes_to_a_copy() {
    for when_asked in [WhenAsked::Allow, WhenAsked::Refuse, WhenAsked::Wait] {
        let scratch = with_a_report();
        let results = run(
            &scratch,
            when_asked,
            vec![copy("~/Desktop/report.sh")],
            |question| panic!("{when_asked:?} asked: {question:?}"),
        )
        .await;
        assert_eq!(results[0].0, ToolStatus::RefusedByBoundary);
        assert!(results[0].1.contains("nobody answers"), "{}", results[0].1);
        assert!(!scratch.0.join("home/Desktop/report.sh").exists());
    }
}

#[tokio::test]
async fn a_file_that_came_while_the_question_was_open_is_kept() {
    let scratch = with_a_report();
    let place = scratch.0.join("home/Desktop/report.sh");
    let calls = vec![copy("~/Desktop/report.sh")];
    let results = run(&scratch, WhenAsked::Ask, calls, |_| {
        fs::write(&place, "the user's own").unwrap();
        Decision::Allowed
    })
    .await;
    assert_eq!(results[0].0, ToolStatus::Failed);
    assert_eq!(fs::read_to_string(&place).unwrap(), "the user's own");
}
