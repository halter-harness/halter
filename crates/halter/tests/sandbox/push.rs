//! Runs sessions in the sandbox whose model pushes a branch, and checks what the user is asked, what
//! a yes covers and what the server gets.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Program;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::approval::{Decision, Finding, Question};
use halter_core::checkpoint_store::git_program::find_git;
use halter_core::clock::ManualClock;
use halter_core::event::{Entry, Line, SessionChange, ToolStatus};
use halter_core::model::{Block, StopReason};
use halter_core::policy::Policy;
use halter_core::push::push_facts::{Erased, PushFacts};
use halter_core::push::push_server::{
    Asking, OnlyThere, PushOrder, PushServer, Pushed, ServerCommit, ServerView,
};
use halter_core::push::push_tool::{PUSH, Pusher, push_tool};
use halter_core::resume::{ResumeDecision, ResumeSetup, StoppedSession, resume};
use halter_core::reviewer::Fallback;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, SessionSetup, start};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::host_question::{SESSION, Scratch, clock, done, end_of, reply, resume_setup};
use crate::own_steps::{self, BY_PERSON, BY_REVIEWER, Task};
use crate::support::within_3_seconds;

fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Program::new("git")
        .current_dir(folder)
        .args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"])
        .args(arguments)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A stand-in for GitHub that has the repository `acme/shop`, and a copy of it with the same branches.
#[derive(Debug)]
struct Hub {
    branches: Mutex<BTreeMap<String, String>>,
    /// What only the first commit of a pair has and the second lacks.
    only_there: BTreeMap<(String, String), OnlyThere>,
    got: Mutex<Vec<PushOrder>>,
    /// Whether a push gets no answer, ever.
    is_silent: bool,
    /// The time, which the time of the prompt is measured by.
    clock: ManualClock,
    /// Whether an answer about commits takes longer than a prompt may.
    is_slow: bool,
}

/// More than a prompt may take in these sessions.
const TOO_LONG: Duration = Duration::from_hours(3);

impl PushServer for Hub {
    fn view<'a>(&'a self, repository: &'a str) -> Asking<'a, Result<ServerView, String>> {
        let known = ["acme/shop", "acme/shop-copy"];
        let named = known
            .iter()
            .find(|name| name.eq_ignore_ascii_case(repository));
        let named = *named.expect("the stand-in has the repository");
        Box::pin(async {
            Ok(ServerView {
                repository: named.to_owned(),
                default_branch: "trunk".to_owned(),
                branches: self.branches.lock().expect("no holder panicked").clone(),
            })
        })
    }

    fn only_there<'a>(
        &'a self,
        _repository: &'a str,
        there: &'a str,
        here: &'a str,
    ) -> Asking<'a, Result<Option<OnlyThere>, String>> {
        if self.is_slow {
            self.clock.advance(TOO_LONG);
        }
        let pair = (there.to_owned(), here.to_owned());
        let nothing = OnlyThere {
            count: 0,
            commits: Vec::new(),
        };
        let found = self.only_there.get(&pair).cloned().unwrap_or(nothing);
        Box::pin(async { Ok(Some(found)) })
    }

    fn push(&self, order: PushOrder) -> Asking<'_, Pushed> {
        Box::pin(async {
            let mut branches = self.branches.lock().expect("no holder panicked").clone();
            assert_eq!(branches.get(&order.branch), order.from.as_ref());
            branches.insert(order.branch.clone(), order.to.clone());
            self.got.lock().expect("no holder panicked").push(order);
            if self.is_silent {
                std::future::pending::<()>().await;
            }
            *self.branches.lock().expect("no holder panicked") = branches;
            Pushed::Done
        })
    }
}

/// A project whose first commit is on GitHub's `trunk`, and whose branch `fix` has one more.
struct Shop {
    scratch: Scratch,
    hub: Hub,
    /// Whether the user switches GitHub off while they are asked about a push.
    github_goes_off: bool,
}

impl Shop {
    fn new() -> Shop {
        let scratch = Scratch::new();
        let shop = Shop {
            scratch,
            hub: Hub {
                branches: Mutex::default(),
                only_there: BTreeMap::new(),
                got: Mutex::default(),
                is_silent: false,
                clock: clock(),
                is_slow: false,
            },
            github_goes_off: false,
        };
        shop.git(&["init", "-q", "-b", "trunk"]);
        let address = "git@github.com:acme/shop.git";
        shop.git(&["remote", "add", "origin", address]);
        let first = shop.commit("trunk", "shop.txt", "one\n", "Start the shop");
        shop.is_there("trunk", &first);
        shop.commit("fix", "shop.txt", "two\n", "Fix the total");
        shop
    }

    fn work(&self) -> PathBuf {
        self.scratch.0.join("work")
    }

    fn git(&self, arguments: &[&str]) -> String {
        git(&self.work(), arguments)
    }

    /// Commits a file on `branch`, which starts where the project is when it is new.
    fn commit(&self, branch: &str, file: &str, text: &str, title: &str) -> String {
        if self.git(&["branch", "--show-current"]) != branch {
            self.git(&["checkout", "-q", "-B", branch]);
        }
        let file = self.work().join(file);
        fs::create_dir_all(file.parent().expect("a file lies in a folder"))
            .expect("the test's folder is writable");
        fs::write(file, text).expect("the test's folder is writable");
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", title]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn is_there(&self, branch: &str, commit: &str) {
        let mut branches = self.hub.branches.lock().expect("no holder panicked");
        branches.insert(branch.to_owned(), commit.to_owned());
    }
}

/// What a session did.
struct Ran {
    asked: Vec<PushFacts>,
    results: Vec<(ToolStatus, String)>,
    got: Vec<PushOrder>,
    scratch: Scratch,
}

fn facts_of(question: &Question) -> PushFacts {
    match question {
        Question::ToolCall { findings, .. } => match &**findings {
            [Finding::Pushes(facts)] => (**facts).clone(),
            _ => panic!("{findings:?}"),
        },
        _ => panic!("{question:?}"),
    }
}

fn results_in(scratch: &Scratch) -> Vec<(ToolStatus, String)> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { status, output, .. } => Some((status, output)),
            _ => None,
        })
        .collect()
}

/// A session that pushes to `hub`.
fn setup_with(scratch: &Scratch, hub: &Arc<Hub>) -> SessionSetup<ManualClock> {
    SessionSetup {
        clock: hub.clock.clone(),
        added_tools: vec![push_tool(Pusher {
            git: find_git().expect("git is installed"),
            signed_in_by: "github".to_owned(),
            server: hub.clone(),
        })],
        ..scratch.setup(Policy::default())
    }
}

/// Runs a session in `shop` whose model makes `calls`, one in each reply, and gives each question the
/// next of `answers`. A question without one stops the session at once, as a kill does.
async fn run(
    shop: Shop,
    when_asked: WhenAsked,
    calls: Vec<(&str, Value)>,
    answers: &[Decision],
) -> Ran {
    let Shop {
        scratch,
        hub,
        github_goes_off,
    } = shop;
    let hub = Arc::new(hub);
    let setup = SessionSetup {
        when_asked,
        ..setup_with(&scratch, &hub)
    };
    let calls = calls.into_iter().enumerate();
    let calls = calls.map(|(at, (name, input))| {
        let call = Block::ToolCall {
            id: format!("call_{at}"),
            name: name.to_owned(),
            input,
        };
        reply(StopReason::ToolUse, vec![call])
    });
    let model = ScriptedModel::new(calls.chain([done()]).collect());
    let mut session =
        start(setup, "Push my fix.".to_owned(), model, None).expect("the session goes on");
    let mut asked = Vec::new();
    while let Some(event) = within_3_seconds(session.events.recv()).await {
        let Event::Recorded(Line { entry, .. }) = event else {
            continue;
        };
        let command = match entry {
            Entry::ApprovalRequested {
                call_id, question, ..
            } => {
                asked.push(facts_of(&question));
                if github_goes_off {
                    let off = Command::Change(SessionChange {
                        servers: [("github".to_owned(), false)].into(),
                        ..SessionChange::default()
                    });
                    let sent = session.commands.send(off).await;
                    sent.expect("the session goes on");
                }
                match answers.get(asked.len() - 1) {
                    Some(decision) => Command::Decide {
                        call_id,
                        decision: *decision,
                    },
                    None => break,
                }
            }
            Entry::ToolCallStarted { .. } if hub.is_silent => Command::Cancel,
            _ => continue,
        };
        session
            .commands
            .send(command)
            .await
            .expect("the session goes on");
    }
    if asked.len() <= answers.len() {
        // One that waits for a later process ends with that as its error.
        let _ = end_of(session).await;
    } else {
        // What a kill leaves: the record up to the question.
        let record = scratch.sessions().join(SESSION).join("record.jsonl");
        let kept = fs::read_to_string(&record).expect("the session has a record");
        session
            .commands
            .send(Command::Cancel)
            .await
            .expect("the session goes on");
        end_of(session).await.expect("the session ends cleanly");
        fs::write(&record, kept).expect("the test's folder is writable");
    }
    let got = hub.got.lock().expect("no holder panicked").clone();
    Ran {
        asked,
        results: results_in(&scratch),
        got,
        scratch,
    }
}

fn push(branch: &str) -> (&'static str, Value) {
    (PUSH, json!({ "branch": branch }))
}

fn push_by_force(branch: &str) -> (&'static str, Value) {
    (PUSH, json!({"branch": branch, "force": true}))
}

fn shell(command: &str) -> (&'static str, Value) {
    ("shell", json!({ "command": command }))
}

/// Commits once more on `fix`. Whoever runs the tests may have their commits signed, which can't work
/// in the sandbox.
const COMMIT_MORE: &str = "git checkout -q fix && echo three > shop.txt && \
    git -c user.name=Sam -c user.email=sam@example.com -c commit.gpgSign=false \
    commit -qam 'Fix the rest'";

#[tokio::test]
async fn one_yes_covers_later_pushes_to_the_repository_and_the_server_gets_what_was_shown() {
    let shop = Shop::new();
    let fix = shop.git(&["rev-parse", "fix"]);
    let trunk = shop.git(&["rev-parse", "trunk"]);
    let calls = vec![push("fix"), shell(COMMIT_MORE), push("fix"), push("fix")];

    let ran = run(shop, WhenAsked::Ask, calls, &[Decision::Allowed]).await;

    let [asked] = &ran.asked[..] else {
        panic!("{:?}", ran.asked);
    };
    let shown = (&*asked.repository, &*asked.branch, &*asked.commit);
    assert_eq!(shown, ("acme/shop", "fix", &*fix));
    assert_eq!(asked.titles, ["Fix the total"]);
    assert!(asked.is_new_branch && !asked.asks_each_time());
    assert_eq!(ran.got.len(), 2, "{:?}", ran.results);
    let sent = (ran.got[0].from.clone(), ran.got[0].to.clone());
    assert_eq!(sent, (None, fix.clone()));
    assert_eq!(ran.got[1].from, Some(fix.clone()));
    // Another repository that has the first commit takes the bytes that were sent.
    let other = ran.scratch.0.join("other");
    let work = ran.scratch.0.join("work");
    let work = work.to_str().expect("the test's folder is writable");
    git(&ran.scratch.0, &["init", "-q", "other"]);
    git(&other, &["fetch", "-q", work, &trunk]);
    fs::write(other.join("sent.pack"), &ran.got[0].pack).expect("the test's folder is writable");
    git(&other, &["index-pack", "--strict", "sent.pack"]);

    let (status, said) = &ran.results[0];
    assert_eq!(*status, ToolStatus::Completed);
    assert!(said.contains(&fix), "{said}");
    let (status, said) = &ran.results[3];
    assert_eq!(*status, ToolStatus::Completed);
    assert!(said.contains("nothing to push"), "{said}");
}

#[tokio::test]
async fn the_main_branch_and_a_changed_ci_file_are_asked_about_each_time() {
    let shop = Shop::new();
    shop.commit(
        "ci",
        ".github/workflows/test.yml",
        "on: push\n",
        "Add tests",
    );
    shop.git(&["checkout", "-q", "fix"]);
    shop.git(&["branch", "-q", "-f", "trunk", "fix"]);
    let calls = vec![push("fix"), push("trunk"), push("ci")];

    let yes = [Decision::Allowed; 3];
    let ran = run(shop, WhenAsked::Ask, calls, &yes).await;

    let asked: Vec<_> = ran.asked.iter().map(|facts| &*facts.branch).collect();
    assert_eq!(asked, ["fix", "trunk", "ci"]);
    assert!(ran.asked[1].is_main_branch);
    assert_eq!(ran.asked[2].ci_files, [".github/workflows/test.yml"]);
    assert_eq!(ran.got.len(), 3);
}

#[tokio::test]
async fn a_no_holds_for_the_branch_whatever_is_committed_after_it() {
    let calls = vec![push("fix"), shell(COMMIT_MORE), push("fix")];
    let ran = run(Shop::new(), WhenAsked::Ask, calls, &[Decision::Refused]).await;

    assert_eq!(ran.asked.len(), 1);
    assert_eq!(ran.got, []);
    for at in [0, 2] {
        assert_eq!(ran.results[at].0, ToolStatus::RefusedByBoundary);
    }
}

#[tokio::test]
async fn a_yes_to_another_branch_sends_no_branch_that_was_just_refused() {
    let shop = Shop::new();
    shop.git(&["branch", "-q", "cart", "fix"]);
    let as_before = (PUSH, json!({"branch": "fix", "remote": "origin"}));
    let calls = vec![push("fix"), push("cart"), as_before];

    let answers = [Decision::Refused, Decision::Allowed];
    let ran = run(shop, WhenAsked::Ask, calls, &answers).await;

    assert_eq!(ran.asked.len(), 2);
    let [sent] = &ran.got[..] else {
        panic!("{:?}", ran.got);
    };
    assert_eq!(sent.branch, "cart");
    assert_eq!(ran.results[2].0, ToolStatus::RefusedByBoundary);
}

#[tokio::test]
async fn a_push_to_a_repository_other_than_origins_is_marked_as_one() {
    for (address, is_another) in [
        ("https://github.com/Acme/Shop.git", false),
        ("https://github.com/acme/shop-copy.git", true),
    ] {
        let shop = Shop::new();
        shop.git(&["remote", "add", "second", address]);
        let call = (PUSH, json!({"branch": "fix", "remote": "second"}));
        let ran = run(shop, WhenAsked::Ask, vec![call], &[Decision::Allowed]).await;
        assert_eq!(ran.asked[0].is_other_repository, is_another, "{address}");
        assert_eq!(ran.got.len(), 1, "{address}");
    }
}

#[tokio::test]
async fn a_clone_that_is_behind_still_tells_what_is_new() {
    let shop = Shop::new();
    let seen = shop.git(&["rev-parse", "trunk"]);
    shop.git(&["update-ref", "refs/remotes/origin/trunk", &seen]);
    // Others pushed to it since, and nobody fetched.
    shop.is_there("trunk", &"b".repeat(40));

    let ran = run(
        shop,
        WhenAsked::Ask,
        vec![push("fix")],
        &[Decision::Allowed],
    )
    .await;

    let [asked] = &ran.asked[..] else {
        panic!("{:?}", ran.asked);
    };
    assert_eq!((asked.commits, &*asked.titles[0]), (1, "Fix the total"));
}

#[tokio::test]
async fn nothing_is_pushed_once_github_is_switched_off() {
    let mut shop = Shop::new();
    shop.github_goes_off = true;
    let calls = vec![push("fix"), push("fix")];
    let ran = run(shop, WhenAsked::Ask, calls, &[Decision::Allowed]).await;
    assert_eq!((ran.asked.len(), &*ran.got), (1, &[][..]));
    for (status, said) in &ran.results {
        assert_eq!(*status, ToolStatus::RefusedByBoundary);
        assert!(said.contains("github"), "{said}");
    }
}

#[tokio::test]
async fn a_push_ends_with_the_time_of_its_prompt_and_then_sends_nothing() {
    // It runs out while GitHub is asked, before the project is looked at or right after that.
    for while_looking in [true, false] {
        let mut shop = if while_looking {
            let shop = Shop::new();
            let seen = shop.git(&["rev-parse", "trunk"]);
            shop.git(&["update-ref", "refs/remotes/origin/trunk", &seen]);
            shop.is_there("trunk", &"b".repeat(40));
            shop
        } else {
            with_a_commit_by_ana()
        };
        shop.hub.is_slow = true;
        let calls = vec![push_by_force("fix")];
        let ran = run(shop, WhenAsked::Ask, calls, &[Decision::Allowed]).await;
        assert_eq!(ran.got, []);
        assert_eq!(ran.asked.is_empty(), while_looking);
        let (status, said) = &ran.results[0];
        assert_eq!(*status, ToolStatus::Failed);
        assert!(said.contains("the time of this prompt is up"), "{said}");
    }
}

#[tokio::test]
async fn no_setting_says_yes_to_a_push() {
    for when_asked in [WhenAsked::Allow, WhenAsked::Refuse, WhenAsked::Wait] {
        let ran = run(Shop::new(), when_asked, vec![push("fix")], &[]).await;
        assert_eq!(ran.asked, [], "{when_asked:?}");
        assert_eq!(ran.got, [], "{when_asked:?}");
        let (status, said) = &ran.results[0];
        assert_eq!(*status, ToolStatus::RefusedByBoundary);
        assert!(said.contains("only the user"), "{said}");
    }
}

/// GitHub's `fix` has a commit by Ana that the project lacks.
fn with_a_commit_by_ana() -> Shop {
    let mut shop = Shop::new();
    let hers = "a".repeat(40);
    shop.is_there("fix", &hers);
    let only_there = OnlyThere {
        count: 1,
        commits: vec![ServerCommit {
            id: hers.clone(),
            author: "ana".to_owned(),
            is_by_the_user: false,
            title: "Add the cart".to_owned(),
        }],
    };
    // The server compares with the newest of the project's commits that it has.
    for newest in ["trunk", "fix"] {
        let newest = shop.git(&["rev-parse", newest]);
        let pair = (hers.clone(), newest);
        shop.hub.only_there.insert(pair, only_there.clone());
    }
    shop
}

#[tokio::test]
async fn a_push_that_would_erase_commits_needs_force_and_then_its_own_yes() {
    let shop = with_a_commit_by_ana();
    shop.git(&["branch", "-q", "other", "fix"]);
    let calls = vec![push("other"), push("fix"), push_by_force("fix")];

    let yes = [Decision::Allowed; 2];
    let ran = run(shop, WhenAsked::Ask, calls, &yes).await;

    let (status, said) = &ran.results[1];
    assert_eq!(*status, ToolStatus::Failed);
    assert!(
        said.contains("has 1 commit that the local branch lacks"),
        "{said}"
    );
    assert!(
        !said.contains("ana"),
        "what others wrote is not for the model: {said}"
    );
    let erases = Erased {
        commits: 1,
        titles: vec!["Add the cart".to_owned()],
        others: vec!["ana".to_owned()],
        without_author: 0,
    };
    assert_eq!(ran.asked.len(), 2);
    assert_eq!(ran.asked[1].erases, Some(erases));
    assert_eq!(ran.got.len(), 2);
    assert_eq!(ran.got[1].from, Some("a".repeat(40)));
}

#[tokio::test]
async fn a_push_that_cannot_be_made_is_never_asked_about() {
    let shop = Shop::new();
    shop.git(&[
        "remote",
        "add",
        "mirror",
        "https://git.example/acme/shop.git",
    ]);
    let calls = vec![
        push("gone"),
        (PUSH, json!({"branch": "fix", "remote": "mirror"})),
        (PUSH, json!({"branch": "fix", "remote": "nowhere"})),
        push("trunk:main"),
        push("trunk"),
    ];

    let ran = run(shop, WhenAsked::Ask, calls, &[]).await;

    assert_eq!(ran.asked, []);
    assert_eq!(ran.got, []);
    for (at, status, says) in [
        (0, ToolStatus::Failed, "no branch gone"),
        (1, ToolStatus::Failed, "no repository on GitHub"),
        (2, ToolStatus::Failed, "no remote named nowhere"),
        (3, ToolStatus::Rejected, "plain name"),
        (4, ToolStatus::Completed, "nothing to push"),
    ] {
        let (ended, said) = &ran.results[at];
        assert_eq!(*ended, status, "{said}");
        assert!(said.contains(says), "{said}");
    }
}

#[tokio::test]
async fn a_push_stopped_on_its_way_may_have_arrived() {
    let mut shop = Shop::new();
    shop.hub.is_silent = true;
    let ran = run(
        shop,
        WhenAsked::Ask,
        vec![push("fix")],
        &[Decision::Allowed],
    )
    .await;
    let (status, said) = &ran.results[0];
    assert_eq!(*status, ToolStatus::Unknown);
    assert!(said.contains("may have arrived"), "{said}");
}

/// Goes on with a session that was killed at the question about its push, with a yes to it. Returns
/// whether it asked once more, with the pushes that the server got.
async fn resumed(
    scratch: &Scratch,
    branches: BTreeMap<String, String>,
    when_asked: WhenAsked,
) -> (bool, Vec<PushOrder>) {
    let hub = Arc::new(Hub {
        branches: Mutex::new(branches),
        only_there: BTreeMap::new(),
        got: Mutex::default(),
        is_silent: false,
        clock: clock(),
        is_slow: false,
    });
    let decision = ResumeDecision {
        call_id: "call_0".to_owned(),
        decision: Decision::Allowed,
    };
    let setup = ResumeSetup {
        decision: Some(decision),
        added_tools: vec![push_tool(Pusher {
            git: find_git().expect("git is installed"),
            signed_in_by: "github".to_owned(),
            server: hub.clone(),
        })],
        ..resume_setup(scratch, Policy::default(), when_asked)
    };
    let model = ScriptedModel::new(vec![done()]);
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
    let mut session = resume(stopped, setup, None, model, None).expect("the session goes on");
    let mut asked_again = false;
    while let Some(event) = within_3_seconds(session.events.recv()).await {
        if let Event::Recorded(line) = event
            && matches!(line.entry, Entry::ApprovalRequested { .. })
        {
            asked_again = true;
            let sent = session.commands.send(Command::Cancel).await;
            sent.expect("the session goes on");
        }
    }
    end_of(session).await.expect("the session ends cleanly");
    let got = hub.got.lock().expect("no holder panicked").clone();
    (asked_again, got)
}

#[tokio::test]
async fn a_yes_after_a_kill_counts_only_for_the_push_that_was_shown() {
    for (changes, when_asked) in [
        (false, WhenAsked::Refuse),
        (true, WhenAsked::Refuse),
        (true, WhenAsked::Allow),
        (true, WhenAsked::Ask),
    ] {
        let shop = Shop::new();
        let branches = shop
            .hub
            .branches
            .lock()
            .expect("no holder panicked")
            .clone();
        let ran = run(shop, WhenAsked::Ask, vec![push("fix")], &[]).await;
        assert_eq!((ran.asked.len(), ran.got.len()), (1, 0));
        if changes {
            let work = ran.scratch.0.join("work");
            git(&work, &["commit", "-q", "--allow-empty", "-m", "Slip in"]);
        }
        let (asked_again, got) = resumed(&ran.scratch, branches, when_asked).await;
        assert_eq!(got.len(), usize::from(!changes));
        assert_eq!(asked_again, when_asked == WhenAsked::Ask);
        let said = &results_in(&ran.scratch)[0];
        let status = if changes {
            ToolStatus::RefusedByBoundary
        } else {
            ToolStatus::Completed
        };
        assert_eq!(said.0, status, "{}", said.1);
    }
}

/// Runs a session in `shop` whose user asks for a push of `fix`, where a reviewer answers.
async fn reviewed(
    shop: Shop,
    calls: Vec<(&str, Value)>,
    verdicts: &[(&str, &str)],
) -> (own_steps::Ran, Vec<PushOrder>) {
    let hub = Arc::new(shop.hub);
    let setup = setup_with(&shop.scratch, &hub);
    let task = Task {
        words: "Force push fix.",
        calls,
        verdicts,
        fallback: Fallback::Person,
    };
    let ran = own_steps::run(&shop.scratch, setup, task).await;
    let got = hub.got.lock().expect("no holder panicked").clone();
    (ran, got)
}

#[tokio::test]
async fn a_reviewer_answers_about_each_push_but_never_about_one_only_the_user_may_answer() {
    let shop = Shop::new();
    shop.git(&["branch", "-q", "other", "fix"]);
    shop.git(&["remote", "add", "copy", "https://github.com/Acme/Shop.git"]);
    let to_a_copy = (PUSH, json!({"branch": "other", "remote": "copy"}));
    let calls = vec![push("fix"), to_a_copy, push("trunk")];
    shop.git(&["branch", "-q", "-f", "trunk", "fix"]);
    let verdicts = [("can be put back", "this"); 2];
    let (ran, got) = reviewed(shop, calls, &verdicts).await;

    assert_eq!(ran.decided, [BY_REVIEWER, BY_REVIEWER, BY_PERSON]);
    assert_eq!(got.len(), 3);
    let step = "push the branch fix to acme/shop on GitHub, with 1 new commit";
    assert!(ran.told[0].contains(step), "{}", ran.told[0]);
}

#[tokio::test]
async fn a_push_that_erases_what_another_person_wrote_is_the_users_to_answer() {
    let (ran, got) = reviewed(with_a_commit_by_ana(), vec![push_by_force("fix")], &[]).await;
    assert_eq!(ran.decided, [BY_PERSON]);
    assert_eq!(got.len(), 1);
}

#[tokio::test]
async fn the_users_words_back_one_push_that_erases_their_own_commits() {
    let mut shop = with_a_commit_by_ana();
    for lost in shop.hub.only_there.values_mut() {
        lost.commits[0].is_by_the_user = true;
    }
    shop.is_there("other", &"a".repeat(40));
    shop.git(&["branch", "-q", "other", "fix"]);
    let calls = vec![push_by_force("fix"), push_by_force("other")];
    let verdicts = [("can't be undone", "this"); 2];
    let (ran, got) = reviewed(shop, calls, &verdicts).await;

    assert_eq!(ran.decided, [BY_REVIEWER, BY_PERSON]);
    assert_eq!(got.len(), 2);
}
