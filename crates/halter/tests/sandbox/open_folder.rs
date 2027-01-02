//! Runs sessions in the sandbox whose commands write outside the project, and checks which folders
//! the user is asked about, what each answer does and how long it holds.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use halter_core::approval::{Decision, Question};
use halter_core::brew::{Brew, Homebrew};
use halter_core::checkpoint_store::git_program::find_git;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, Line, SessionChange};
use halter_core::extensions::HookTime;
use halter_core::helper_run::HelperRole;
use halter_core::job_ending::JobEnding;
use halter_core::model::{Block, ModelFailure, ModelReply, StopReason};
use halter_core::person_at::PersonAt;
use halter_core::policy::{
    CheckpointSettings, HookSettings, LocalServer, Policy, PolicyRule, ReviewSettings, ServerPlace,
    ServerSettings, ServerWorkspace, SourcedRule,
};
use halter_core::receipt::RewindKind;
use halter_core::resume::{ResumeSetup, StoppedSession, reopen};
use halter_core::rewind::RewindTo;
use halter_core::rewind_plan::Include;
use halter_core::sandbox::file_rules::WorkspaceAccess;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle, SessionSetup, open};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::helpers::{asks, helper_results, with_role};
use crate::host_question::{SESSION, Scratch, clock, done, prompt_end, reply, resume_setup, send};
use crate::nested_git::with_a_server;
use crate::support::{while_it_goes_on, within_3_seconds};

type Reply = Result<ModelReply, ModelFailure>;

fn call(id: &str, name: &str, input: Value) -> Reply {
    let call = Block::ToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        input,
    };
    reply(StopReason::ToolUse, vec![call])
}

/// Replies that run `commands` one after the other in one prompt, which then ends.
fn running(first: usize, commands: &[String]) -> Vec<Reply> {
    let calls = commands.iter().enumerate().map(|(at, command)| {
        let id = format!("call_{}", first + at);
        call(&id, "shell", json!({ "command": command }))
    });
    calls.chain([done()]).collect()
}

/// A project, and a home folder with a few folders of the user's.
fn scratch() -> Scratch {
    let scratch = Scratch::new().with_path("/usr/bin:/bin");
    for folder in ["Desktop/notes", "Documents", "Library", ".config"] {
        fs::create_dir_all(scratch.0.join("home").join(folder)).expect("the folder is writable");
    }
    scratch
}

fn at_home(scratch: &Scratch, path: &str) -> PathBuf {
    scratch.0.join("home").join(path)
}

fn write_to(scratch: &Scratch, path: &str) -> String {
    format!("echo new > {}", at_home(scratch, path).display())
}

/// Sends a message and answers each question about a folder with what `answer` returns for it, until
/// the prompt has ended. Returns the folders asked about, as they lie in the home folder. It waits for
/// as long as the [`while_it_goes_on`] around each test does.
async fn prompt(
    scratch: &Scratch,
    session: &mut OpenSessionHandle,
    answer: impl Fn(&str) -> Decision,
) -> Vec<String> {
    send(session, Command::Message("go on".to_owned())).await;
    let mut asked = Vec::new();
    loop {
        let event = session.events.recv().await;
        if takes(event, scratch, session, &answer, &mut asked).await {
            return asked;
        }
    }
}

/// As [`prompt`], with `looking` beside it, which looks again and again for what the session does.
/// Each event has to come within 3 seconds, since [`while_it_goes_on`] can't end such work.
async fn prompt_beside(
    looking: impl Future<Output = ()>,
    scratch: &Scratch,
    session: &mut OpenSessionHandle,
    answer: impl Fn(&str) -> Decision,
) -> Vec<String> {
    let prompt = async {
        send(session, Command::Message("go on".to_owned())).await;
        let mut asked = Vec::new();
        loop {
            let event = within_3_seconds(session.events.recv()).await;
            if takes(event, scratch, session, &answer, &mut asked).await {
                return asked;
            }
        }
    };
    // The prompt can end without what is looked for, and the test then says what is missing.
    let looking = async {
        looking.await;
        std::future::pending().await
    };
    tokio::select! {
        asked = prompt => asked,
        asked = looking => asked,
    }
}

/// Answers the question in `event` when it is one about a folder, and adds that to `asked`. Returns
/// whether the prompt has ended.
async fn takes(
    event: Option<Event>,
    scratch: &Scratch,
    session: &OpenSessionHandle,
    answer: &impl Fn(&str) -> Decision,
    asked: &mut Vec<String>,
) -> bool {
    let event = event.expect("the session goes on");
    let Event::Recorded(Line { entry, .. }) = event else {
        return false;
    };
    match entry {
        Entry::ApprovalRequested {
            call_id,
            question: Question::Folder { folder },
            ..
        } => {
            let home = at_home(scratch, "").display().to_string();
            let folder = folder.strip_prefix(&home).unwrap_or(&folder).to_owned();
            let decision = answer(&folder);
            asked.push(folder);
            send(session, Command::Decide { call_id, decision }).await;
            false
        }
        Entry::PromptEnded { end, .. } => {
            assert_eq!(end, EndReason::Completed);
            true
        }
        _ => false,
    }
}

async fn close(session: OpenSessionHandle) {
    send(&session, Command::Close).await;
    session.finish().await.expect("the session ends cleanly");
}

fn open_with(setup: SessionSetup<ManualClock>, replies: Vec<Reply>) -> OpenSessionHandle {
    open(setup, ScriptedModel::new(replies), None).expect("the session opens")
}

/// The text of each finished call.
fn outputs(scratch: &Scratch) -> Vec<String> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { output, .. } => Some(output),
            _ => None,
        })
        .collect()
}

fn yes(_: &str) -> Decision {
    Decision::Allowed
}

fn no(_: &str) -> Decision {
    Decision::Refused
}

#[tokio::test]
async fn a_yes_to_desktop_leaves_documents_closed_and_library_is_never_offered() {
    while_it_goes_on(async {
        let scratch = scratch();
        let commands = [
            write_to(&scratch, "Desktop/first"),
            write_to(&scratch, "Desktop/notes/second"),
            write_to(&scratch, "Documents/third"),
            write_to(&scratch, "Library/fourth"),
            write_to(&scratch, ".config/fifth"),
            write_to(&scratch, "sixth"),
        ];
        let setup = scratch.setup(Policy::default());
        let mut session = open_with(setup, running(1, &commands));
        let asked = prompt(&scratch, &mut session, |folder| match folder {
            "Desktop" => Decision::Allowed,
            _ => Decision::Refused,
        })
        .await;
        close(session).await;

        assert_eq!(asked, ["Desktop", "Documents"]);
        let is_there = |path: &str| at_home(&scratch, path).exists();
        assert!(!is_there("Desktop/first"), "the command is not run again");
        assert!(is_there("Desktop/notes/second"));
        for closed in [
            "Documents/third",
            "Library/fourth",
            ".config/fifth",
            "sixth",
        ] {
            assert!(!is_there(closed), "{closed}");
        }
        let desktop = at_home(&scratch, "Desktop");
        let said = format!(
            "The user then let commands write in {} for the rest of this session. Halter did not \
             run this command again.",
            desktop.display()
        );
        let outputs = outputs(&scratch);
        assert!(outputs[0].ends_with(&said), "{}", outputs[0]);
    })
    .await;
}

#[tokio::test]
async fn a_folder_the_user_kept_closed_is_not_asked_about_again() {
    while_it_goes_on(async {
        let scratch = scratch();
        let commands = [
            write_to(&scratch, "Desktop/first"),
            write_to(&scratch, "Desktop/second"),
        ];
        let setup = scratch.setup(Policy::default());
        let mut session = open_with(setup, running(1, &commands));
        assert_eq!(prompt(&scratch, &mut session, no).await, ["Desktop"]);
        close(session).await;

        let said = format!(
            "The user already said no to commands writing in {} in this session, so Halter did not \
             ask again.",
            at_home(&scratch, "Desktop").display()
        );
        let outputs = outputs(&scratch);
        assert!(!outputs[0].contains("The user"), "{}", outputs[0]);
        assert!(outputs[1].ends_with(&said), "{}", outputs[1]);
        assert!(!at_home(&scratch, "Desktop/second").exists());
    })
    .await;
}

#[tokio::test]
async fn hooks_in_an_open_folder_stay_as_the_user_has_them() {
    while_it_goes_on(async {
        let scratch = scratch();
        // One repository is the folder itself, the other lies in it.
        for repository in ["Desktop/.git", "Desktop/notes/.git"] {
            let hooks = at_home(&scratch, repository).join("hooks");
            fs::create_dir_all(&hooks).unwrap();
            fs::create_dir_all(hooks.with_file_name("objects")).unwrap();
            fs::create_dir_all(hooks.with_file_name("refs")).unwrap();
            fs::write(hooks.with_file_name("HEAD"), "ref: refs/heads/main\n").unwrap();
            fs::write(hooks.with_file_name("config"), "[core]\n").unwrap();
            fs::write(hooks.join("pre-commit"), "the user's own").unwrap();
        }
        let commands = [
            write_to(&scratch, "Desktop/first"),
            write_to(&scratch, "Desktop/.git/hooks/post-commit"),
            write_to(&scratch, "Desktop/notes/.git/hooks/post-commit"),
            // With the repository's folder moved aside, a new one takes its place.
            format!(
                "cd {} && mv .git old && cp -r old .git && rm -r old && echo new > \
                 .git/hooks/post-merge",
                at_home(&scratch, "Desktop").display()
            ),
            write_to(&scratch, "Desktop/last"),
        ];
        let setup = scratch.setup(Policy::default());
        let mut session = open_with(setup, running(1, &commands));
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
        close(session).await;

        assert!(at_home(&scratch, "Desktop/last").exists());
        for repository in ["Desktop/.git", "Desktop/notes/.git"] {
            let hooks = at_home(&scratch, repository).join("hooks");
            for planted in ["post-commit", "post-merge"] {
                assert!(!hooks.join(planted).exists(), "{repository}: {planted}");
            }
            let own = fs::read_to_string(hooks.join("pre-commit")).unwrap();
            assert_eq!(own, "the user's own", "{repository}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_resume_opens_the_folder_again_and_a_rewind_closes_it() {
    while_it_goes_on(async {
        let scratch = scratch();
        let before = [write_to(&scratch, "Desktop/first")];
        let setup = scratch.setup(Policy::default());
        let mut session = open_with(setup, running(1, &before));
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
        close(session).await;

        let after = [write_to(&scratch, "Desktop/second")];
        let again = [write_to(&scratch, "Desktop/third")];
        let model = ScriptedModel::new([running(2, &after), running(3, &again)].concat());
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let setup: ResumeSetup<ManualClock> =
            resume_setup(&scratch, Policy::default(), WhenAsked::Ask);
        let mut session = reopen(stopped, setup, model, None).expect("the session opens");
        let none: [&str; 0] = [];
        assert_eq!(prompt(&scratch, &mut session, no).await, none);
        assert!(at_home(&scratch, "Desktop/second").exists());

        let to = RewindTo {
            target: 0,
            kind: RewindKind::Conversation,
            include: Include::default(),
        };
        send(&session, Command::Rewind(to)).await;
        assert_eq!(prompt(&scratch, &mut session, no).await, ["Desktop"]);
        close(session).await;
        assert!(!at_home(&scratch, "Desktop/third").exists());
    })
    .await;
}

#[tokio::test]
async fn nobody_is_asked_when_no_one_answers_or_when_all_is_read_only() {
    while_it_goes_on(async {
        for read_only in [false, true] {
            let scratch = scratch();
            let mut setup = scratch.setup(Policy::default());
            if read_only {
                // Its proxy listens where the next one's does.
                setup.os_sandbox = None;
                setup.os_sandbox = Some(scratch.sandbox_with(WorkspaceAccess::ReadOnly));
            } else {
                setup.when_asked = WhenAsked::Refuse;
            }
            let commands = [write_to(&scratch, "Desktop/first")];
            let mut session = open_with(setup, running(1, &commands));
            let asked = prompt(&scratch, &mut session, yes).await;
            close(session).await;

            assert!(asked.is_empty(), "{read_only}: {asked:?}");
            assert!(!at_home(&scratch, "Desktop/first").exists(), "{read_only}");
        }
    })
    .await;
}

#[tokio::test]
async fn bypass_opens_a_folder_with_nobody_there_and_only_for_as_long_as_it_is_on() {
    while_it_goes_on(async {
        let scratch = scratch();
        let mut setup = scratch.setup(Policy::default());
        setup.when_asked = WhenAsked::Bypass;
        setup.person = PersonAt::Nowhere;
        let commands = [
            write_to(&scratch, "Desktop/first"),
            write_to(&scratch, "Desktop/second"),
            write_to(&scratch, "Library/third"),
        ];
        let mut session = open_with(setup, running(1, &commands));
        prompt(&scratch, &mut session, no).await;
        close(session).await;
        assert!(!at_home(&scratch, "Desktop/first").exists());
        assert!(at_home(&scratch, "Desktop/second").exists());
        assert!(!at_home(&scratch, "Library/third").exists());

        for (n, when_asked, asked) in [
            (4, WhenAsked::Bypass, &[][..]),
            (5, WhenAsked::Ask, &["Desktop"]),
        ] {
            let path = format!("Desktop/{n}");
            let model = ScriptedModel::new(running(n, &[write_to(&scratch, &path)]));
            let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
            let setup: ResumeSetup<ManualClock> =
                resume_setup(&scratch, Policy::default(), when_asked);
            let mut session = reopen(stopped, setup, model, None).expect("the session opens");
            assert_eq!(prompt(&scratch, &mut session, no).await, asked);
            close(session).await;
            let is_open = when_asked == WhenAsked::Bypass;
            assert_eq!(at_home(&scratch, &path).exists(), is_open);
        }
    })
    .await;
}

#[tokio::test]
async fn a_folder_is_not_opened_while_a_job_runs() {
    while_it_goes_on(async {
        let scratch = scratch();
        let mut setup = scratch.setup(Policy::default());
        setup.job_tool = true;
        let start = json!({"action": "start", "command": "echo up; exec sleep 1000"});
        let mut replies = running(2, &[write_to(&scratch, "Desktop/first")]);
        replies.insert(0, call("call_1", "job", start));
        // Halter tells the model once that the job still runs.
        replies.push(done());
        replies.extend(running(3, &[write_to(&scratch, "Desktop/second")]));
        replies.push(done());
        let (clock, outputs_folder) = (setup.clock.clone(), scratch.sessions().join(SESSION));
        let mut session = open_with(setup, replies);
        // The start waits 5 seconds for the job, on a clock that only the test moves.
        let printed = outputs_folder.join("outputs/job-1.txt");
        let wait_passes = async {
            while !fs::read_to_string(&printed).is_ok_and(|text| text.contains("up\n")) {
                tokio::task::yield_now().await;
            }
            clock.advance_through_sleep(Duration::from_secs(5)).await;
        };
        let asked = prompt_beside(wait_passes, &scratch, &mut session, yes).await;
        let last = outputs(&scratch).pop().unwrap();
        // The word for it that comes with a copy opens nothing yet either.
        let desktop = at_home(&scratch, "Desktop").display().to_string();
        let change = SessionChange {
            opened_folder: Some(desktop),
            ..SessionChange::default()
        };
        send(&session, Command::Change(change)).await;
        prompt(&scratch, &mut session, yes).await;
        close(session).await;
        assert!(!at_home(&scratch, "Desktop/second").exists());

        assert!(asked.is_empty(), "{asked:?}");
        assert!(!at_home(&scratch, "Desktop/first").exists());
        assert!(last.ends_with("only while no job runs."), "{last}");
    })
    .await;
}

#[tokio::test]
async fn a_job_writes_in_an_open_folder_and_a_link_put_in_its_place_opens_nothing() {
    while_it_goes_on(async {
        let scratch = scratch();
        let desktop = at_home(&scratch, "Desktop");
        let first = running(1, &[write_to(&scratch, "Desktop/first")]);
        let command = write_to(&scratch, "Desktop/from-a-job");
        let job = json!({"action": "start", "command": command});
        let second = vec![call("call_2", "job", job), done()];
        let third = running(3, &[write_to(&scratch, "Desktop/third")]);
        let mut setup = scratch.setup(Policy::default());
        setup.job_tool = true;
        let mut session = open_with(setup, [first, second].concat());
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
        send(&session, Command::Message("go on".to_owned())).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        close(session).await;
        assert!(desktop.join("from-a-job").exists());

        // What the user opened is one folder, and not wherever its name leads later.
        fs::rename(&desktop, at_home(&scratch, "Moved")).unwrap();
        symlink(at_home(&scratch, "Documents"), &desktop).unwrap();
        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Ask);
        let mut session = reopen(stopped, setup, ScriptedModel::new(third), None).unwrap();
        assert_eq!(prompt(&scratch, &mut session, no).await, ["Documents"]);
        close(session).await;
        assert!(!at_home(&scratch, "Documents/third").exists());
    })
    .await;
}

/// A command that names each of `paths` in the home folder as one it could not write.
fn write_to_all(scratch: &Scratch, paths: &[&str]) -> String {
    let writes = paths.iter().map(|path| write_to(scratch, path));
    writes.collect::<Vec<_>>().join("; ")
}

#[tokio::test]
async fn a_yes_covers_the_folders_below_and_each_other_folder_gets_its_own_question() {
    while_it_goes_on(async {
        let scratch = scratch();
        let files = ["Desktop/a", "Desktop/notes/b", "Documents/c"];
        let commands = [write_to_all(&scratch, &files)];
        let setup = scratch.setup(Policy::default());
        let mut session = open_with(setup, running(1, &commands));
        let asked = prompt(&scratch, &mut session, yes).await;
        close(session).await;
        assert_eq!(asked, ["Desktop", "Documents"]);
    })
    .await;
}

#[tokio::test]
async fn a_folder_named_from_the_one_above_is_asked_about_too() {
    while_it_goes_on(async {
        let scratch = scratch();
        let commands = [
            "cd . && echo x > ../home/Documents/x",
            "echo x > ../home/Desktop/x",
        ];
        let setup = scratch.setup(Policy::default());
        let mut session = open_with(setup, running(1, &commands.map(str::to_owned)));
        let asked = prompt(&scratch, &mut session, yes).await;
        close(session).await;
        assert_eq!(asked, ["Desktop"]);
    })
    .await;
}

#[tokio::test]
async fn a_session_that_stopped_at_the_second_question_about_a_command_opens_again() {
    while_it_goes_on(async {
        let scratch = scratch();
        let record = scratch.sessions().join(SESSION).join("record.jsonl");
        let commands = [write_to_all(&scratch, &["Desktop/a", "Documents/b"])];
        let setup = scratch.setup(Policy::default());
        let mut session = open_with(setup, running(1, &commands));
        prompt(&scratch, &mut session, yes).await;
        close(session).await;
        // The record as a kill at the second question leaves it.
        let text = fs::read_to_string(&record).unwrap();
        let lines = scratch.lines();
        let mut questions = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| matches!(line.entry, Entry::ApprovalRequested { .. }));
        let (second, _) = questions.nth(1).unwrap();
        let cut_off: String = text.split_inclusive('\n').take(second + 1).collect();
        fs::write(&record, cut_off).unwrap();

        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let setup = resume_setup(&scratch, Policy::default(), WhenAsked::Ask);
        let replies = running(2, &[write_to(&scratch, "Desktop/c")]);
        let mut session = reopen(stopped, setup, ScriptedModel::new(replies), None).unwrap();
        send(&session, Command::CarryOn).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        close(session).await;
        assert!(at_home(&scratch, "Desktop/c").exists());
    })
    .await;
}

#[tokio::test]
async fn commands_go_on_when_an_open_folder_is_gone_and_write_there_when_it_is_back() {
    while_it_goes_on(async {
        let scratch = scratch();
        let desktop = at_home(&scratch, "Desktop");
        let none: [String; 0] = [];
        let aside = at_home(&scratch, "Unplugged");
        let replies = [
            running(1, &[write_to(&scratch, "Desktop/a")]),
            running(2, &["echo works".to_owned()]),
            running(3, &[write_to(&scratch, "Desktop/b")]),
        ];
        let setup = scratch.setup(Policy::default());
        let mut session = open_with(setup, replies.concat());
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
        fs::rename(&desktop, &aside).unwrap();
        assert_eq!(prompt(&scratch, &mut session, no).await, none);
        fs::rename(&aside, &desktop).unwrap();
        assert_eq!(prompt(&scratch, &mut session, no).await, none);
        close(session).await;

        let outputs = outputs(&scratch);
        assert_eq!(outputs[1], "exit code 0\nworks\n");
        assert!(desktop.join("b").exists());
    })
    .await;
}

/// `setup` with checkpoints of the project.
async fn with_checkpoints(
    scratch: &Scratch,
    setup: SessionSetup<ManualClock>,
) -> SessionSetup<ManualClock> {
    with_checkpoints_by(&find_git().expect("git is installed"), scratch, setup).await
}

/// `setup` with checkpoints of the project that the program `git` makes.
async fn with_checkpoints_by(
    git: &Path,
    scratch: &Scratch,
    mut setup: SessionSetup<ManualClock>,
) -> SessionSetup<ManualClock> {
    let store = scratch.0.join("home/.halter/checkpoints/work");
    fs::create_dir_all(store.join("temporary")).expect("the folder is writable");
    let sandbox = setup.os_sandbox.as_ref().expect("the session has one");
    let settings = CheckpointSettings::default();
    let opened = Box::pin(CheckpointStore::open(
        sandbox
            .store_jobs(git, &store)
            .expect("the store is out of reach"),
        "work-1".to_owned(),
        "program-1".to_owned(),
        &settings,
        &setup.clock,
    ));
    let store = opened.await.expect("the store opens");
    setup.checkpoints = CheckpointSetup::On(Box::new(store));
    setup
}

#[tokio::test]
async fn scripts_servers_and_rewinds_go_on_when_an_open_folder_is_gone() {
    while_it_goes_on(async {
        let scratch = scratch();
        fs::write(scratch.0.join("work/tool.sh"), "echo two > kept.txt").unwrap();
        let kept = scratch.0.join("work/kept.txt");
        fs::write(&kept, "one").unwrap();
        let desktop = at_home(&scratch, "Desktop");
        let server = vec![call("call_4", "files__write", json!({})), done()];
        let replies = [
            running(1, &[write_to(&scratch, "Desktop/a")]),
            running(2, &["sh tool.sh".to_owned()]),
            running(3, &["true".to_owned()]),
            server,
            running(5, &["true".to_owned()]),
        ];
        let policy = Policy {
            rules: vec![SourcedRule {
                rule: PolicyRule::Ask(vec!["sh".to_owned()]),
                from: scratch.0.join("halter/policy.toml"),
            }],
            ..Policy::default()
        };
        let mut setup = with_checkpoints(&scratch, scratch.setup(policy)).await;
        setup.when_asked = WhenAsked::Allow;
        let setup = with_a_server(&scratch, setup, "true".to_owned());
        let mut session = open_with(setup, replies.concat());
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
        let target = scratch.lines().last().expect("the prompt has lines").seq;

        let aside = at_home(&scratch, "Unplugged");
        let none: [&str; 0] = [];
        for _ in ["the script", "the server"] {
            fs::rename(&desktop, &aside).unwrap();
            assert_eq!(prompt(&scratch, &mut session, no).await, none);
            fs::rename(&aside, &desktop).unwrap();
            // It opens the folder again, so that what comes next is the first to find it gone.
            assert_eq!(prompt(&scratch, &mut session, no).await, none);
        }
        assert_eq!(fs::read_to_string(&kept).unwrap(), "two\n");
        fs::rename(&desktop, &aside).unwrap();
        let to = RewindTo {
            target,
            kind: RewindKind::Files,
            include: Include::default(),
        };
        send(&session, Command::Rewind(to)).await;
        close(session).await;

        assert_eq!(fs::read_to_string(&kept).unwrap(), "one");
        let ended = outputs(&scratch);
        assert_eq!(
            [&ended[1], &ended[3]],
            ["exit code 0\n(no output)", "written"]
        );
    })
    .await;
}

#[tokio::test]
async fn a_folder_whose_repositories_can_not_be_looked_at_in_time_stays_closed() {
    while_it_goes_on(async {
        let scratch = scratch();
        let setup = scratch.setup(Policy::default());
        let clock = setup.clock.clone();
        let files = ["Desktop/a", "Desktop/b"].map(|file| write_to(&scratch, file));
        let later = running(3, &[write_to(&scratch, "Desktop/c")]);
        let mut session = open_with(setup, [running(1, &files), later].concat());
        // The only wait of 10 seconds is the one for that look.
        let too_long = clock.advance_through_sleep(Duration::from_secs(10));
        let (asked, ()) = tokio::join!(prompt(&scratch, &mut session, yes), too_long);

        assert_eq!(asked, ["Desktop"], "a yes is not asked for twice");
        for output in outputs(&scratch) {
            assert!(output.contains("could not open it"), "{output}");
        }
        assert!(!at_home(&scratch, "Desktop/b").exists());

        // A new yes, given beside another question, has Halter try again.
        let change = SessionChange {
            opened_folder: Some(at_home(&scratch, "Desktop").display().to_string()),
            ..SessionChange::default()
        };
        send(&session, Command::Change(change)).await;
        prompt(&scratch, &mut session, no).await;
        close(session).await;
        assert!(at_home(&scratch, "Desktop/c").exists());
    })
    .await;
}

#[tokio::test]
async fn a_stop_while_a_new_folder_is_looked_at_has_it_looked_at_again() {
    while_it_goes_on(async {
        let scratch = scratch();
        let setup = scratch.setup(Policy::default());
        let clock = setup.clock.clone();
        let first = vec![call(
            "call_1",
            "shell",
            json!({ "command": write_to(&scratch, "Desktop/a") }),
        )];
        let later = running(2, &[write_to(&scratch, "Desktop/b")]);
        let mut session = open_with(setup, [first, later].concat());
        let look = Duration::from_secs(10);
        send(&session, Command::Message("go on".to_owned())).await;
        loop {
            let event = session.events.recv().await;
            let Some(Event::Recorded(Line { entry, .. })) = event else {
                assert!(event.is_some(), "the session goes on");
                continue;
            };
            match entry {
                Entry::ApprovalRequested { call_id, .. } => {
                    let decision = Decision::Allowed;
                    send(&session, Command::Decide { call_id, decision }).await;
                    clock.sleep_begins(look).await;
                    send(&session, Command::Cancel).await;
                }
                Entry::PromptEnded { end, .. } => {
                    assert_eq!(end, EndReason::Cancelled);
                    break;
                }
                _ => {}
            }
        }
        let too_long = clock.advance_through_sleep(look);
        prompt_beside(too_long, &scratch, &mut session, no).await;
        close(session).await;
        assert!(!at_home(&scratch, "Desktop/b").exists());
    })
    .await;
}

#[tokio::test]
async fn a_folder_that_gets_too_slow_is_closed_and_what_a_command_planted_there_is_taken_away() {
    while_it_goes_on(async {
        let scratch = scratch();
        let git = at_home(&scratch, "Desktop/.git");
        for folder in ["hooks", "objects", "refs"] {
            fs::create_dir_all(git.join(folder)).unwrap();
        }
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(git.join("config"), "[core]\n").unwrap();
        let setup = scratch.setup(Policy::default());
        let clock = setup.clock.clone();
        let replies = [
            running(1, &[write_to(&scratch, "Desktop/a")]),
            running(2, &[write_to(&scratch, "Desktop/.git/hooks/post-commit")]),
            running(
                3,
                &[
                    "echo new > in-the-project".to_owned(),
                    write_to(&scratch, "Desktop/b"),
                ],
            ),
        ];
        let mut session = open_with(setup, replies.concat());
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
        let planted = git.join("hooks/post-commit");
        // Once the command has written it, the next wait of 60 seconds is the one for the look after.
        let too_long = async {
            while !planted.exists() {
                tokio::task::yield_now().await;
            }
            clock.advance_through_sleep(Duration::from_secs(60)).await;
        };
        prompt_beside(too_long, &scratch, &mut session, no).await;
        prompt(&scratch, &mut session, no).await;
        close(session).await;

        let outputs = outputs(&scratch);
        let closes = "Halter closes the folders outside the project";
        assert!(outputs[1].contains(closes), "{}", outputs[1]);
        assert!(outputs[3].contains("could not open it"), "{}", outputs[3]);
        assert!(!planted.exists());
        assert!(!at_home(&scratch, "Desktop/b").exists());
        assert!(scratch.0.join("work/in-the-project").exists());
    })
    .await;
}

#[tokio::test]
async fn a_rewind_past_the_yes_stops_a_job_that_writes_there_before_the_folder_closes() {
    while_it_goes_on(async {
        let scratch = scratch();
        let start = json!({"action": "start", "command": "echo up; exec sleep 1000"});
        let replies = [
            running(1, &[write_to(&scratch, "Desktop/a")]),
            vec![call("call_2", "job", start), done(), done()],
            running(3, &[write_to(&scratch, "Desktop/b")]),
        ];
        let mut setup = scratch.setup(Policy::default());
        setup.job_tool = true;
        let clock = setup.clock.clone();
        let mut session = open_with(setup, replies.concat());
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
        let printed = scratch.sessions().join(SESSION).join("outputs/job-1.txt");
        let wait_passes = async {
            while !fs::read_to_string(&printed).is_ok_and(|text| text.contains("up\n")) {
                tokio::task::yield_now().await;
            }
            clock.advance_through_sleep(Duration::from_secs(5)).await;
        };
        prompt_beside(wait_passes, &scratch, &mut session, yes).await;
        let to = RewindTo {
            target: 0,
            kind: RewindKind::Conversation,
            include: Include::default(),
        };
        send(&session, Command::Rewind(to)).await;
        assert_eq!(prompt(&scratch, &mut session, no).await, ["Desktop"]);
        close(session).await;

        let lines = scratch.lines();
        let stopped = lines.iter().any(|line| {
            let Entry::JobEnded { ending, .. } = &line.entry else {
                return false;
            };
            *ending == JobEnding::Rewound
        });
        assert!(stopped);
        assert!(!at_home(&scratch, "Desktop/b").exists());
    })
    .await;
}

#[tokio::test]
async fn a_helper_can_not_write_in_a_folder_that_is_open_to_the_session() {
    while_it_goes_on(async {
        for role in [HelperRole::Inspector, HelperRole::Explorer] {
            let scratch = scratch();
            let helper = running(1, &[write_to(&scratch, "Desktop/by-the-helper")]);
            let setup = with_role(role, scratch.setup(Policy::default()), helper);
            let opening = running(1, &[write_to(&scratch, "Desktop/a")]);
            let replies = [opening, vec![asks("call_2"), done()]].concat();
            let mut session = open_with(setup, replies);
            assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
            let none: [String; 0] = [];
            assert_eq!(prompt(&scratch, &mut session, yes).await, none);
            close(session).await;

            assert_eq!(helper_results(&scratch).len(), 1);
            assert!(!at_home(&scratch, "Desktop/by-the-helper").exists());
        }
    })
    .await;
}

#[tokio::test]
async fn a_folder_with_the_profile_of_a_reviewer_is_never_offered() {
    while_it_goes_on(async {
        let scratch = scratch();
        let policy = Policy {
            review: Some(ReviewSettings {
                profile: at_home(&scratch, "Documents/reviewer.toml"),
                send_files: false,
            }),
            ..Policy::default()
        };
        let commands = [write_to_all(&scratch, &["Documents/a", "Desktop/b"])];
        let mut session = open_with(scratch.setup(policy), running(1, &commands));
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Desktop"]);
        close(session).await;
    })
    .await;
}

#[tokio::test]
async fn a_folder_with_the_git_that_makes_the_checkpoints_is_never_offered() {
    while_it_goes_on(async {
        let scratch = scratch();
        let git = at_home(&scratch, "Desktop/git");
        fs::copy(find_git().expect("git is installed"), &git).unwrap();
        let setup = with_checkpoints_by(&git, &scratch, scratch.setup(Policy::default())).await;
        let commands = [write_to_all(&scratch, &["Desktop/a", "Documents/b"])];
        let mut session = open_with(setup, running(1, &commands));
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Documents"]);
        close(session).await;
    })
    .await;
}

#[tokio::test]
async fn a_folder_with_homebrew_in_it_is_never_offered() {
    while_it_goes_on(async {
        let scratch = scratch();
        let program = at_home(&scratch, "Desktop/homebrew/bin/brew");
        fs::create_dir_all(program.with_file_name("")).unwrap();
        fs::write(&program, "#!/bin/sh\n").unwrap();
        let homebrew = Homebrew::at(&program, &at_home(&scratch, "")).expect("it is there");
        let commands = [write_to_all(&scratch, &["Desktop/a", "Documents/b"])];
        let setup = SessionSetup {
            added_tools: vec![Brew::new(homebrew, None, &[], clock()).tool()],
            ..scratch.setup(Policy::default())
        };
        let mut session = open_with(setup, running(1, &commands));
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Documents"]);
        close(session).await;
    })
    .await;
}

#[tokio::test]
async fn a_folder_with_the_files_of_a_server_or_a_hook_is_never_offered() {
    while_it_goes_on(async {
        let scratch = scratch();
        let mut policy = Policy::default();
        let server = LocalServer {
            command: vec!["/bin/sh".to_owned()],
            credentials: Vec::new(),
            hosts: Vec::new(),
            workspace: ServerWorkspace::None,
            read: vec![at_home(&scratch, "Desktop")],
        };
        let server = ServerSettings {
            place: ServerPlace::Local(server),
            tools: BTreeMap::new(),
            time_limit: Duration::from_secs(60),
        };
        policy.extensions.servers.insert("files".to_owned(), server);
        let hook = at_home(&scratch, "Documents/check.sh");
        fs::write(&hook, "#!/bin/sh\n").unwrap();
        policy.extensions.hooks.push(HookSettings {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec![hook.display().to_string()],
            read: Vec::new(),
            time_limit: Duration::from_secs(10),
            enabled: true,
        });
        fs::create_dir(at_home(&scratch, "Pictures")).unwrap();
        // The second lies below all that the server reads.
        let paths = ["Documents/a", "Desktop/notes/b", "Pictures/c"];
        let commands = [write_to_all(&scratch, &paths)];
        let mut session = open_with(scratch.setup(policy), running(1, &commands));
        assert_eq!(prompt(&scratch, &mut session, yes).await, ["Pictures"]);
        close(session).await;
    })
    .await;
}
