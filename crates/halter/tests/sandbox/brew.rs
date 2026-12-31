//! Runs sessions whose model asks for a program from Homebrew, with a script in Homebrew's place, and
//! checks what the user is asked, what each answer does and what the install can reach.

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use halter_core::added_tool::AddedTool;
use halter_core::approval::{Decision, Finding, Question};
use halter_core::brew::{BREW_INSTALL, Brew, Homebrew};
use halter_core::event::{Entry, Line, ToolStatus};
use halter_core::model::{Block, StopReason};
use halter_core::policy::Policy;
use halter_core::resume::{ResumeDecision, ResumeSetup, StoppedSession, resume};
use halter_core::reviewer::Fallback;
use halter_core::sandbox::file_rules::WorkspaceAccess;
use halter_core::sandbox::session_sandbox::SandboxProgram;
use halter_core::sandbox::thin_wall::ThinWall;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, SessionHandle, SessionSetup, start};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use crate::host_question::{SESSION, Scratch, clock, done, end_of, program, reply, resume_setup};
use crate::own_steps::{self, BY_REVIEWER, Task};
use crate::support::within_3_seconds;

/// Answers as Homebrew does. An install writes what it was started with, and what it finds in the
/// closed folder, beside the script.
const STAND_IN: &str = r#"#!/bin/sh
here=${0%/*}
if [ "$3" = --dry-run ]; then
    echo "==> Fetching downloads for: $4"
    case $4 in
    */upgrades) echo '==> Would upgrade 1 dependency for upgrades:'; echo 'old 1 -> 2' ;;
    */talks) head -c 1100000 /dev/zero | tr '\0' x; printf '\n==> Would install 1 formula:\ntalks\n' ;;
    */missing) echo 'Error: No available formula with the name "missing".' >&2; exit 1 ;;
    *) echo '==> Would install 1 formula:'; echo "${4##*/} $(cat "$here/version")" ;;
    esac
    exit
fi
echo "$*" > "$here/started-with"
case $3 in
*/lasts) sleep 1000 > "$here/pipe" & exec sleep 1000 > "$here/pipe" ;;
esac
env > "$here/environment"
cat "$HOME/.halter/keys.json" > "$here/keys" 2>/dev/null
echo "Installed ${3##*/}"
case $3 in */breaks) exit 1 ;; esac
"#;

/// A home folder with Halter's keys, and the stand-in outside the project.
fn with_homebrew() -> Scratch {
    let scratch = Scratch::new();
    for folder in ["home/.halter", "brew/bin"] {
        fs::create_dir_all(scratch.0.join(folder)).expect("the folder is writable");
    }
    fs::write(scratch.0.join("home/.halter/keys.json"), "made-up-key").expect("it is writable");
    fs::write(scratch.0.join("brew/bin/version"), "1.0").expect("it is writable");
    let program = scratch.0.join("brew/bin/brew");
    fs::write(&program, STAND_IN).expect("the folder is writable");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the file is ours");
    scratch
}

/// The tool that installs with the stand-in.
fn tool(scratch: &Scratch) -> AddedTool {
    let closed = scratch.0.join("home/.halter");
    let wall = match program() {
        SandboxProgram::Bubblewrap { program, .. } => {
            Some(ThinWall::of_bubblewrap(&program, &[closed], &[]).expect("the folder is there"))
        }
        SandboxProgram::Seatbelt { .. } => None,
    };
    tool_behind(scratch, wall)
}

/// The tool that starts the stand-in behind `wall`.
fn tool_behind(scratch: &Scratch, wall: Option<ThinWall>) -> AddedTool {
    let home = scratch.0.join("home");
    let homebrew = Homebrew::at(&scratch.0.join("brew/bin/brew"), &home).expect("it is there");
    let variables = [
        ("HOME", home.into_os_string()),
        ("HOMEBREW_CASK_OPTS", "--no-quarantine".into()),
        ("DEPLOY_TOKEN", "made-up-token".into()),
    ];
    let variables: Vec<_> = variables
        .map(|(name, value)| (OsString::from(name), value))
        .into();
    Brew::new(homebrew, wall, &variables, clock()).tool()
}

/// Starts a session whose model asks for `formula`.
fn start_asking(scratch: &Scratch, formula: &str, when_asked: WhenAsked) -> SessionHandle {
    start_with(scratch, tool(scratch), formula, when_asked)
}

/// Starts a session whose model asks `tool` for `formula`.
fn start_with(
    scratch: &Scratch,
    tool: AddedTool,
    formula: &str,
    when_asked: WhenAsked,
) -> SessionHandle {
    let setup = SessionSetup {
        when_asked,
        added_tools: vec![tool],
        ..scratch.setup(Policy::default())
    };
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: BREW_INSTALL.to_owned(),
        input: json!({ "formula": formula }),
    };
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, vec![call]), done()]);
    start(setup, "Find it.".to_owned(), model, None).expect("the session starts")
}

/// The call that waits for an answer and the plan that the user is shown with it, or none when the
/// session ends without a question.
async fn next_question(session: &mut SessionHandle) -> Option<(String, Vec<String>)> {
    while let Some(event) = within_3_seconds(session.events.recv()).await {
        if let Event::Recorded(Line {
            entry:
                Entry::ApprovalRequested {
                    call_id,
                    question: Question::ToolCall { findings, .. },
                    ..
                },
            ..
        }) = event
        {
            let [Finding::Installs { plan }] = &*findings else {
                panic!("the question is about an install: {findings:?}");
            };
            return Some((call_id, plan.clone()));
        }
    }
    None
}

/// How the one call of the session ended.
fn result(scratch: &Scratch) -> (ToolStatus, String) {
    let ended = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::ToolCallFinished { status, output, .. } => Some((status, output)),
            _ => None,
        });
    ended.expect("the call has a result")
}

/// Runs a session whose model asks for `formula` and whose user answers with `decision`. Returns how
/// the call ended and the plans that the user was shown.
async fn run(
    scratch: &Scratch,
    formula: &str,
    when_asked: WhenAsked,
    decision: Decision,
) -> ((ToolStatus, String), Vec<Vec<String>>) {
    let mut session = start_asking(scratch, formula, when_asked);
    let mut plans = Vec::new();
    while let Some((call_id, plan)) = next_question(&mut session).await {
        plans.push(plan);
        let decide = Command::Decide { call_id, decision };
        let sent = session.commands.send(decide).await;
        sent.expect("the session goes on");
    }
    end_of(session).await.expect("the session ends cleanly");
    (result(scratch), plans)
}

fn left_by_the_install(scratch: &Scratch, name: &str) -> Option<String> {
    let file: PathBuf = scratch.0.join("brew/bin").join(name);
    fs::read_to_string(file).ok()
}

#[tokio::test]
async fn a_yes_installs_what_the_user_was_shown_and_nothing_else_reaches_homebrew() {
    let scratch = with_homebrew();
    let (ended, plans) = run(&scratch, "ripgrep", WhenAsked::Ask, Decision::Allowed).await;
    assert_eq!(plans, [["Would install 1 formula:", "ripgrep 1.0"]]);
    assert_eq!(
        ended,
        (ToolStatus::Completed, "Installed ripgrep".to_owned())
    );
    let started_with = left_by_the_install(&scratch, "started-with").unwrap();
    assert_eq!(started_with, "install --formula homebrew/core/ripgrep\n");
    let environment = left_by_the_install(&scratch, "environment").unwrap();
    assert!(
        environment.contains("HOMEBREW_NO_AUTO_UPDATE=1"),
        "{environment}"
    );
    for left_out in ["made-up-token", "HOMEBREW_CASK_OPTS"] {
        assert!(!environment.contains(left_out), "{environment}");
    }
    // On a Mac, Homebrew itself is behind no wall.
    let found = if cfg!(target_os = "linux") {
        ""
    } else {
        "made-up-key"
    };
    let keys = left_by_the_install(&scratch, "keys");
    assert_eq!(keys.as_deref(), Some(found));
}

#[tokio::test]
async fn nothing_is_installed_without_the_users_yes() {
    for (when_asked, decision) in [
        (WhenAsked::Ask, Decision::Refused),
        (WhenAsked::Refuse, Decision::Allowed),
        (WhenAsked::Allow, Decision::Allowed),
    ] {
        let scratch = with_homebrew();
        let ((status, output), plans) = run(&scratch, "ripgrep", when_asked, decision).await;
        assert_ne!(status, ToolStatus::Completed, "{when_asked:?}: {output}");
        assert_eq!(
            plans.is_empty(),
            when_asked != WhenAsked::Ask,
            "{when_asked:?}"
        );
        let started = left_by_the_install(&scratch, "started-with");
        assert_eq!(started, None, "{when_asked:?}");
    }
}

#[tokio::test]
async fn an_install_that_changes_other_programs_or_cannot_work_is_not_asked_about() {
    for (formula, why) in [
        ("upgrades", "would also change programs"),
        ("missing", "No available formula"),
        // The start of what it printed is lost, and may have named other programs.
        ("talks", "gave no plan"),
        ("--HEAD", "plain name"),
    ] {
        let scratch = with_homebrew();
        let ((status, output), plans) =
            run(&scratch, formula, WhenAsked::Ask, Decision::Allowed).await;
        assert_ne!(status, ToolStatus::Completed, "{formula}");
        assert!(output.contains(why), "{formula}: {output}");
        // What Homebrew says of a package is no word of the user's.
        let is_from_outside = scratch.lines().into_iter().any(|line| {
            matches!(
                line.entry,
                Entry::ToolCallFinished {
                    outside_text: true,
                    ..
                }
            )
        });
        assert_eq!(is_from_outside, formula != "--HEAD", "{formula}");
        assert!(plans.is_empty(), "{formula}: {plans:?}");
        assert_eq!(
            left_by_the_install(&scratch, "started-with"),
            None,
            "{formula}"
        );
    }
}

#[tokio::test]
async fn an_install_that_fails_is_told_as_a_failure() {
    let scratch = with_homebrew();
    let ((status, output), _) = run(&scratch, "breaks", WhenAsked::Ask, Decision::Allowed).await;
    assert_eq!(status, ToolStatus::Failed);
    assert!(output.contains("Installed breaks"), "{output}");
}

#[tokio::test]
async fn a_cancel_ends_everything_that_the_install_started() {
    let scratch = with_homebrew();
    let tool = tool(&scratch);
    ends_with_a_cancel(&scratch, tool).await;
}

#[tokio::test]
async fn a_cancel_ends_an_install_behind_no_wall_too() {
    let scratch = with_homebrew();
    let tool = tool_behind(&scratch, None);
    ends_with_a_cancel(&scratch, tool).await;
}

/// Cancels an install by `tool` once it runs, and checks that nothing of it is left.
async fn ends_with_a_cancel(scratch: &Scratch, tool: AddedTool) {
    let pipe = scratch.0.join("brew/bin/pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.expect("mkfifo starts").success());
    let mut session = start_with(scratch, tool, "lasts", WhenAsked::Ask);
    let (call_id, _) = next_question(&mut session)
        .await
        .expect("the user is asked");
    let decide = Command::Decide {
        call_id,
        decision: Decision::Allowed,
    };
    session
        .commands
        .send(decide)
        .await
        .expect("the session goes on");
    // It opens once a program of the install has it open for writing.
    let opened = tokio::task::spawn_blocking(|| fs::File::open(pipe));
    let mut pipe = within_3_seconds(opened)
        .await
        .expect("the open ends")
        .expect("the pipe is there");
    session
        .commands
        .send(Command::Cancel)
        .await
        .expect("the session goes on");
    end_of(session).await.expect("the session ends cleanly");
    // It reads to the end once no program holds it any more.
    let read = tokio::task::spawn_blocking(move || pipe.read_to_end(&mut Vec::new()));
    within_3_seconds(read)
        .await
        .expect("the read ends")
        .expect("the pipe can be read");
    let (_, output) = result(scratch);
    assert!(output.contains("Part of it may be installed"), "{output}");
}

#[tokio::test]
async fn a_yes_after_a_kill_counts_only_for_the_plan_that_was_shown() {
    for changes in [false, true] {
        let scratch = with_homebrew();
        let mut session = start_asking(&scratch, "ripgrep", WhenAsked::Ask);
        let (call_id, _) = next_question(&mut session)
            .await
            .expect("the user is asked");
        drop(session);
        // The next one takes the place of its proxy.
        let proxy = scratch.0.join(format!("halter/temp/{SESSION}.proxy"));
        let gone = async {
            while proxy.exists() {
                tokio::task::yield_now().await;
            }
        };
        within_3_seconds(gone).await;
        if changes {
            fs::write(scratch.0.join("brew/bin/version"), "2.0").unwrap();
        }
        let decision = Some(ResumeDecision {
            call_id,
            decision: Decision::Allowed,
        });
        let setup = ResumeSetup {
            decision,
            added_tools: vec![tool(&scratch)],
            ..resume_setup(&scratch, Policy::default(), WhenAsked::Refuse)
        };
        // On a Mac there is no such file, and the first session may hold the record a little longer.
        let free = async {
            loop {
                match StoppedSession::open(&scratch.sessions(), SESSION) {
                    Ok(stopped) => break stopped,
                    Err(_) => tokio::task::yield_now().await,
                }
            }
        };
        let stopped = within_3_seconds(free).await;
        let model = ScriptedModel::new(vec![done()]);
        let session = resume(stopped, setup, None, model, None).unwrap();
        end_of(session).await.expect("the session ends cleanly");
        let started = left_by_the_install(&scratch, "started-with");
        assert_eq!(started.is_none(), changes, "{:?}", result(&scratch));
    }
}

#[tokio::test]
async fn a_yes_installs_nothing_when_the_plan_changed_while_the_question_was_open() {
    let scratch = with_homebrew();
    let mut session = start_asking(&scratch, "ripgrep", WhenAsked::Ask);
    let asked = next_question(&mut session).await;
    let (call_id, _) = asked.expect("the user is asked");
    fs::write(scratch.0.join("brew/bin/version"), "2.0").unwrap();
    let decision = Decision::Allowed;
    let sent = session.commands.send(Command::Decide { call_id, decision });
    sent.await.expect("the session goes on");
    end_of(session).await.expect("the session ends cleanly");
    let (status, output) = result(&scratch);
    assert_eq!(status, ToolStatus::Failed);
    assert!(output.contains("has changed"), "{output}");
    assert_eq!(left_by_the_install(&scratch, "started-with"), None);
}

#[test]
fn a_homebrew_is_told_by_every_folder_that_can_change_it() {
    let scratch = with_homebrew();
    let sandbox = scratch.sandbox_with(WorkspaceAccess::Writable);
    let home = scratch.0.join("home");
    let is_reached = |program: &str| {
        let homebrew = Homebrew::at(&scratch.0.join(program), &home).expect("it is there");
        let mut folders = homebrew.folders().iter();
        folders.any(|folder| sandbox.is_open_around(folder))
    };
    assert!(!is_reached("brew/bin/brew"));
    // A link in the project to one outside, and one outside to a program in the project.
    fs::create_dir_all(scratch.0.join("work/tools/bin")).unwrap();
    symlink(
        scratch.0.join("brew/bin/brew"),
        scratch.0.join("work/tools/bin/brew"),
    )
    .unwrap();
    assert!(is_reached("work/tools/bin/brew"));
    fs::create_dir_all(scratch.0.join("work/code/bin")).unwrap();
    fs::write(scratch.0.join("work/code/bin/brew"), "").unwrap();
    fs::create_dir_all(scratch.0.join("other/bin")).unwrap();
    symlink(
        scratch.0.join("work/code/bin/brew"),
        scratch.0.join("other/bin/brew"),
    )
    .unwrap();
    assert!(is_reached("other/bin/brew"));
    assert_eq!(
        Homebrew::at(&scratch.0.join("nowhere/bin/brew"), &home),
        None
    );
    // Homebrew loads code from its cache.
    fs::create_dir_all(scratch.0.join("work/cache")).unwrap();
    symlink(scratch.0.join("work/cache"), home.join(".cache")).unwrap();
    assert!(is_reached("brew/bin/brew"));
}

#[tokio::test]
async fn an_install_the_user_asked_for_runs_on_a_reviewers_word() {
    let scratch = with_homebrew();
    let setup = SessionSetup {
        added_tools: vec![tool(&scratch)],
        ..scratch.setup(Policy::default())
    };
    let task = Task {
        words: "Install ripgrep for me.",
        calls: vec![(BREW_INSTALL, json!({"formula": "ripgrep"}))],
        verdicts: &[("opens a place", "this")],
        fallback: Fallback::Person,
    };
    let ran = own_steps::run(&scratch, setup, task).await;

    assert_eq!(ran.decided, [BY_REVIEWER]);
    assert_eq!(ran.results[0].0, ToolStatus::Completed);
    assert!(left_by_the_install(&scratch, "started-with").is_some());
    let step = "install ripgrep from Homebrew's main list";
    assert!(ran.told[0].contains(step), "{}", ran.told[0]);
}
