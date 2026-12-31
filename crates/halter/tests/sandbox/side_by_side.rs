//! Runs sessions whose model asks several explorers in one reply, and checks that they run at the
//! same time, share the session's caps and leave a record that holds one call after the other.

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::AddedTool;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, Line, SessionChange, SwitchedHook, ToolStatus};
use halter_core::extensions::HookTime;
use halter_core::helper::{Helper, HelperTool, SharedModel};
use halter_core::helper_run::{HelperOutcome, HelperRole};
use halter_core::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelReply, ModelRequest, Provider,
    StopReason,
};
use halter_core::nested_git::GitFinding;
use halter_core::policy::Policy;
use halter_core::profile::{Prices, Profile};
use halter_core::record::read_lines;
use halter_core::resume::{StoppedSession, resume};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle, SessionSetup, open};
use halter_core::tool_word::ToolWord;
use halter_core::when_asked::WhenAsked;
use serde_json::json;
use tokio::sync::{Barrier, watch};

use crate::helpers::{Allowing, Reply, hook};
use crate::host_question::{SESSION, Scratch, done, end_of, prompt_end, reply, resume_setup, send};
use crate::support::while_it_goes_on;

/// The model of every explorer of a test. Asked question number N, it answers "answer N".
#[derive(Clone)]
struct Explorers {
    /// Question N is answered once this many explorers have ended. None is never answered.
    waits_for: fn(usize) -> Option<usize>,
    /// The first questions, as many as this lets through, are answered once all were asked.
    all_asked: Arc<(usize, Barrier)>,
    ended: watch::Receiver<usize>,
    /// What each explorer runs before its answer, or nothing.
    runs: Option<&'static str>,
}

impl ModelClient for Explorers {
    async fn call(
        &self,
        request: &ModelRequest,
        _: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        let Some(Message::User { text, .. }) = request.messages.first() else {
            panic!("an explorer is asked its question first");
        };
        let number: usize = text.parse().expect("the question is a number");
        let (first, all_asked) = &*self.all_asked;
        let is_new = request.messages.len() == 1;
        if is_new && number <= *first {
            all_asked.wait().await;
        }
        match (self.waits_for)(number) {
            Some(enough) => {
                let mut ended = self.ended.clone();
                let is_enough = ended.wait_for(|ended| *ended >= enough).await;
                is_enough.expect("the test still runs");
            }
            None => std::future::pending().await,
        }
        if let (Some(command), true) = (self.runs, is_new) {
            let call = Block::ToolCall {
                id: "its_call".to_owned(),
                name: "shell".to_owned(),
                input: json!({"command": command}),
            };
            return reply(StopReason::ToolUse, vec![call]);
        }
        let text = format!("answer {number}");
        reply(StopReason::EndTurn, vec![Block::Text { text }])
    }
}

fn explore(profile: Profile, model: impl ModelClient + Send + Sync + 'static) -> AddedTool {
    let helper = Helper {
        role: HelperRole::Explorer,
        profile,
        model: SharedModel::new(model),
        instructions: "Answer the question.".to_owned(),
        max_turns: 20,
    };
    let tool = HelperTool {
        name: "explore".to_owned(),
        description: "Ask about the code.".to_owned(),
        question: "Everything it has to know.".to_owned(),
        limit: Duration::from_mins(1),
    };
    tool.asking(helper)
}

/// A reply that asks the explorer each question from 1 to `last`.
fn asks_up_to(last: usize) -> Reply {
    let asks = |number: usize| Block::ToolCall {
        id: format!("call_{number}"),
        name: "explore".to_owned(),
        input: json!({"question": number.to_string()}),
    };
    reply(StopReason::ToolUse, (1..=last).map(asks).collect())
}

/// A session whose model asks questions 1 to `last` in one reply.
struct Asking {
    session: OpenSessionHandle,
    ended: watch::Sender<usize>,
}

impl Asking {
    /// Starts it as `setup` says. Explorers answer when `waits_for` says, once `together` of them
    /// have been asked.
    async fn start(
        setup: SessionSetup<ManualClock>,
        last: usize,
        together: usize,
        waits_for: fn(usize) -> Option<usize>,
    ) -> Asking {
        Box::pin(Asking::start_running(
            None, setup, last, together, waits_for,
        ))
        .await
    }

    /// Starts it as [`Asking::start`] does, with explorers that run a command before they answer.
    async fn start_running(
        runs: Option<&'static str>,
        setup: SessionSetup<ManualClock>,
        last: usize,
        together: usize,
        waits_for: fn(usize) -> Option<usize>,
    ) -> Asking {
        let (ended, ends) = watch::channel(0);
        let model = Explorers {
            waits_for,
            all_asked: Arc::new((together, Barrier::new(together))),
            ended: ends,
            runs,
        };
        let mut tool = explore(setup.profile.clone(), model);
        tool.word = setup
            .added_tools
            .first()
            .map_or(ToolWord::Read, |tool| tool.word);
        let setup = SessionSetup {
            added_tools: vec![tool],
            ..setup
        };
        let script = ScriptedModel::new(vec![asks_up_to(last), done()]);
        let session = open(setup, script, None).expect("the session opens");
        send(&session, Command::Message("look around".to_owned())).await;
        Asking { session, ended }
    }

    /// Reads events until `many` explorers have ended, and lets the ones that wait for that go on.
    async fn until_ended(&mut self, many: usize) {
        while *self.ended.borrow() < many {
            let event = self.session.events.recv().await;
            if let Some(Event::Recorded(line)) = &event
                && matches!(line.entry, Entry::HelperEnded { .. })
            {
                self.ended.send_modify(|ended| *ended += 1);
            }
            assert!(event.is_some(), "the session ended before its explorers");
        }
    }

    /// Reads events until the prompt has ended, and closes the session.
    async fn end(mut self) -> EndReason {
        let end = prompt_end(&mut self.session.events).await;
        send(&self.session, Command::Close).await;
        self.session
            .finish()
            .await
            .expect("the session ends cleanly");
        end
    }
}

/// What the record says of calls and explorers, one word for each line.
fn story(lines: &[Line]) -> Vec<String> {
    let word = |line: &Line| match &line.entry {
        Entry::ToolCallStarted { call_id, .. } => Some(format!("{call_id} starts")),
        Entry::ToolCallFinished { call_id, .. } => Some(format!("{call_id} ends")),
        Entry::HelperStarted {
            helper, call_id, ..
        } => Some(format!("{helper} starts for {}", call_id.as_deref()?)),
        Entry::HelperEnded { helper, .. } => Some(format!("{helper} ends")),
        _ => None,
    };
    lines.iter().filter_map(word).collect()
}

/// The status and the text of each call's result, in the order of the record.
fn results(lines: &[Line]) -> Vec<(ToolStatus, &str)> {
    let mut results = Vec::new();
    for line in lines {
        if let Entry::ToolCallFinished { status, output, .. } = &line.entry {
            results.push((*status, output.as_str()));
        }
    }
    results
}

#[tokio::test]
async fn four_explorers_run_at_once_and_answer_in_the_order_they_were_asked() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        // Number 4 ends first and number 1 last. Number 5 is asked once those have ended.
        let backwards = |number| Some(if number == 5 { 4 } else { 4 - number });
        let setup = scratch.setup(Policy::default());
        let mut asking = Asking::start(setup, 5, 4, backwards).await;
        asking.until_ended(5).await;

        assert_eq!(asking.end().await, EndReason::Completed);
        let lines = scratch.lines();
        let answers = ["answer 1", "answer 2", "answer 3", "answer 4", "answer 5"];
        assert_eq!(
            results(&lines),
            answers.map(|answer| (ToolStatus::Completed, answer))
        );
        let expected = [
            "call_1 starts",
            "1 starts for call_1",
            "2 starts for call_2",
            "3 starts for call_3",
            "4 starts for call_4",
            "4 ends",
            "3 ends",
            "2 ends",
            "1 ends",
            "call_1 ends",
            "call_2 starts",
            "call_2 ends",
            "call_3 starts",
            "call_3 ends",
            "call_4 starts",
            "call_4 ends",
            "call_5 starts",
            "5 starts for call_5",
            "5 ends",
            "call_5 ends",
        ];
        assert_eq!(story(&lines), expected);
    })
    .await;
}

#[tokio::test]
async fn explorers_that_run_at_once_share_what_the_session_may_still_spend() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let mut setup = scratch.setup(Policy::default());
        setup.limits.max_cost_usd = Some(0.9);
        setup.profile.price_usd_per_million_tokens = Some(Prices {
            input: 0.0,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        });
        let asking = Asking::start(setup, 3, 3, |_| Some(0)).await;

        assert_eq!(asking.end().await, EndReason::Completed);
        let folder = scratch.sessions().join(SESSION).join("helpers");
        for number in ["1", "2", "3"] {
            let own = read_lines(&folder, number).expect("the explorer has a record");
            let Entry::SessionStarted(manifest) = &own[0].entry else {
                panic!("a record starts with its manifest");
            };
            let share = manifest.limits.max_cost_usd.expect("it has a cap");
            assert!((share - 0.3).abs() < 1e-9, "{share}");
        }
    })
    .await;
}

#[tokio::test]
async fn explorers_that_can_not_start_leave_a_reason_for_each_call() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let setup = scratch.setup(Policy::default());
        // A cap on the cost can't hold for a model whose price is not known.
        let without_a_price = explore(setup.profile.clone(), ScriptedModel::new(vec![]));
        let mut setup = SessionSetup {
            added_tools: vec![without_a_price],
            ..setup
        };
        setup.limits.max_cost_usd = Some(1.0);
        setup.profile.price_usd_per_million_tokens = Some(Prices {
            input: 1.0,
            output: 1.0,
            cache_read: 1.0,
            cache_write: 1.0,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        });
        let script = ScriptedModel::new(vec![asks_up_to(2), done()]);
        let mut session = open(setup, script, None).expect("the session opens");
        send(&session, Command::Message("look around".to_owned())).await;

        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        let lines = scratch.lines();
        let calls = [
            "call_1 starts",
            "call_1 ends",
            "call_2 starts",
            "call_2 ends",
        ];
        assert_eq!(story(&lines), calls);
        for (status, text) in results(&lines) {
            assert_eq!(status, ToolStatus::Failed);
            assert!(text.starts_with("No helper was started: "), "{text}");
        }
    })
    .await;
}

#[tokio::test]
async fn a_cancel_stops_every_explorer_and_keeps_the_answers_that_came_before_it() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let setup = scratch.setup(Policy::default());
        let only_the_second = |number| (number == 2).then_some(0);
        let mut asking = Asking::start(setup, 3, 3, only_the_second).await;
        asking.until_ended(1).await;
        send(&asking.session, Command::Cancel).await;

        assert_eq!(asking.end().await, EndReason::Cancelled);
        let lines = scratch.lines();
        let stopped = (ToolStatus::Cancelled, "The user stopped the helper.");
        let answered = (ToolStatus::Completed, "answer 2");
        assert_eq!(results(&lines), [stopped, answered, stopped]);
        let cancelled = |line: &&Line| {
            let end = EndReason::Cancelled;
            let ended = HelperOutcome::Ended { end };
            matches!(&line.entry, Entry::HelperEnded { outcome, .. } if *outcome == ended)
        };
        assert_eq!(lines.iter().filter(cancelled).count(), 2);
    })
    .await;
}

#[tokio::test]
async fn a_hook_switched_on_after_one_explorer_ended_counts_for_the_one_that_still_runs() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let guard = hook(HookTime::BeforeCall, false);
        let setup = SessionSetup {
            hooks: vec![guard.clone()],
            ..scratch.setup(Policy::default())
        };
        let second_waits = |number| Some(if number == 1 { 0 } else { 2 });
        let mut asking = Asking::start_running(Some("true"), setup, 2, 2, second_waits).await;
        asking.until_ended(1).await;

        let switched = SwitchedHook {
            hook: guard.set,
            on: true,
        };
        let change = SessionChange {
            hooks: vec![switched],
            ..SessionChange::default()
        };
        send(&asking.session, Command::Change(change)).await;
        while let Some(event) = asking.session.events.recv().await {
            if let Event::Recorded(line) = event
                && matches!(line.entry, Entry::SessionChanged(_))
            {
                break;
            }
        }
        // The second explorer runs its command only now.
        asking.ended.send_replace(2);

        assert_eq!(asking.end().await, EndReason::Completed);
        let status = |helper: &str| {
            let folder = scratch.sessions().join(SESSION).join("helpers");
            let lines = read_lines(&folder, helper).expect("the helper has a record");
            results(&lines)[0].0
        };
        assert_eq!(status("1"), ToolStatus::Completed);
        assert_eq!(status("2"), ToolStatus::RefusedByBoundary);
    })
    .await;
}

/// Cuts the record after the first line that holds `words`, as a kill leaves it.
fn cut_after(scratch: &Scratch, words: &str) {
    let path = scratch.sessions().join(SESSION).join("record.jsonl");
    let record = fs::read_to_string(&path).expect("the record can be read");
    let at = record.find(words).expect("the record has the line");
    let end = at + record[at..].find('\n').expect("the line ends");
    fs::write(&path, &record[..=end]).expect("the record can be cut");
}

#[tokio::test]
async fn after_a_kill_the_first_explorer_is_told_of_and_the_others_are_asked_again() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let setup = scratch.setup(Policy::default());
        let profile = setup.profile.clone();
        let asking = Asking::start(setup, 2, 2, |_| Some(0)).await;
        assert_eq!(asking.end().await, EndReason::Completed);
        cut_after(&scratch, "\"helper\":2");

        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
        let again = Block::Text {
            text: "answer 2 again".to_owned(),
        };
        let model = ScriptedModel::new(vec![reply(StopReason::EndTurn, vec![again])]);
        setup.added_tools = vec![explore(profile, model)];
        let session = resume(stopped, setup, None, ScriptedModel::new(vec![done()]), None);
        let end = end_of(session.expect("the session resumes")).await;

        assert_eq!(end.expect("the prompt runs"), EndReason::Completed);
        let lines = scratch.lines();
        let cut_off = "Halter stopped while this call ran. It changes nothing, so you can make it \
             again.";
        assert_eq!(
            results(&lines),
            [
                (ToolStatus::Unknown, cut_off),
                (ToolStatus::Completed, "answer 2 again")
            ]
        );
        let started = story(&lines);
        assert!(
            started.contains(&"3 starts for call_2".to_owned()),
            "{started:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn a_cut_off_explorer_that_may_have_changed_files_is_not_called_safe_to_ask_again() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        // Its commands were followed by a hook, which the resumed session no longer has.
        let setup = SessionSetup {
            hooks: vec![hook(HookTime::AfterCall, true)],
            ..scratch.setup(Policy::default())
        };
        let profile = setup.profile.clone();
        let asking = Box::pin(Asking::start(setup, 1, 1, |_| Some(0))).await;
        assert_eq!(asking.end().await, EndReason::Completed);
        cut_after(&scratch, "\"helper\":1");

        let stopped = StoppedSession::open(&scratch.sessions(), SESSION).unwrap();
        let mut setup = resume_setup(&scratch, Policy::default(), WhenAsked::Wait);
        setup.added_tools = vec![explore(profile, ScriptedModel::new(vec![]))];
        let session = resume(stopped, setup, None, ScriptedModel::new(vec![done()]), None);
        let end = end_of(session.expect("the session resumes")).await;

        assert_eq!(end.expect("the prompt runs"), EndReason::Completed);
        let lines = scratch.lines();
        let (status, text) = results(&lines)[0];
        assert_eq!(status, ToolStatus::Unknown);
        assert!(text.contains("may have been done"), "{text}");
    })
    .await;
}

/// The record's lines about calls and explorers after a session of `setup` whose model asks two
/// questions in one reply.
async fn story_of_two(scratch: &Scratch, setup: SessionSetup<ManualClock>) -> Vec<String> {
    let asking = Box::pin(Asking::start(setup, 2, 1, |_| Some(0))).await;
    assert_eq!(asking.end().await, EndReason::Completed);
    story(&scratch.lines())
}

/// Two calls that ran one after the other.
const ONE_BY_ONE: [&str; 8] = [
    "call_1 starts",
    "1 starts for call_1",
    "1 ends",
    "call_1 ends",
    "call_2 starts",
    "2 starts for call_2",
    "2 ends",
    "call_2 ends",
];

#[tokio::test]
async fn a_call_that_a_hook_judges_first_runs_alone() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let mut before = hook(HookTime::BeforeCall, true);
        before.set.tools = vec!["explore".to_owned()];
        before.runner = Arc::new(Allowing);
        let setup = SessionSetup {
            hooks: vec![before],
            ..scratch.setup(Policy::default())
        };

        assert_eq!(story_of_two(&scratch, setup).await, ONE_BY_ONE);
    })
    .await;
}

#[tokio::test]
async fn a_call_that_the_user_is_asked_about_runs_alone() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let mut setup = scratch.setup(Policy::default());
        let mut asks_first = explore(setup.profile.clone(), ScriptedModel::new(vec![]));
        asks_first.word = ToolWord::Ask;
        setup.added_tools = vec![asks_first];
        setup.when_asked = WhenAsked::Allow;

        assert_eq!(story_of_two(&scratch, setup).await, ONE_BY_ONE);
    })
    .await;
}

#[tokio::test]
async fn explorers_on_a_model_that_halter_runs_take_turns() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let mut setup = scratch.setup(Policy::default());
        let model = &mut setup.profile.model;
        model.provider = Provider::Local;
        (model.base_url, model.api_key_env) = (None, None);
        model.file_sha256 = Some("0".repeat(64));
        model.window_tokens = Some(128_000);

        assert_eq!(story_of_two(&scratch, setup).await, ONE_BY_ONE);
    })
    .await;
}

#[tokio::test]
async fn an_explorer_whose_commands_a_hook_follows_runs_alone() {
    while_it_goes_on(async {
        // Such a hook may change files.
        let scratch = Scratch::new();
        let setup = SessionSetup {
            hooks: vec![hook(HookTime::AfterCall, true)],
            ..scratch.setup(Policy::default())
        };

        assert_eq!(story_of_two(&scratch, setup).await, ONE_BY_ONE);
    })
    .await;
}

/// The model of three explorers. Each one but the last changes the hook in the folder `extra`, and
/// ends its command only once the command of the next one runs. That one waits until the hook is as
/// it was.
struct OneAfterTheOther {
    extra: PathBuf,
}

impl ModelClient for OneAfterTheOther {
    async fn call(
        &self,
        request: &ModelRequest,
        _: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        let Some(Message::User { text, .. }) = request.messages.first() else {
            panic!("an explorer is asked its question first");
        };
        if request.messages.len() > 1 {
            return done();
        }
        let number: usize = text.parse().expect("the question is a number");
        let mut command = format!("cd {} && touch runs-{number}", self.extra.display());
        if number > 1 {
            while !self.extra.join(format!("planted-{}", number - 1)).exists() {
                tokio::task::yield_now().await;
            }
            command += "; until test \"$(cat lib/.git/hooks/pre-commit)\" = mine; do :; done";
        }
        if number < 3 {
            let next = number + 1;
            command = format!(
                "{command}; echo planted > lib/.git/hooks/pre-commit; touch planted-{number}; \
                 until test -e runs-{next}; do :; done"
            );
        }
        let call = Block::ToolCall {
            id: "its_call".to_owned(),
            name: "shell".to_owned(),
            input: json!({"command": command}),
        };
        reply(StopReason::ToolUse, vec![call])
    }
}

#[tokio::test]
async fn an_explorer_never_puts_back_what_was_taken_away_after_another_ones_command() {
    while_it_goes_on(async {
        let scratch = Scratch::new();
        let extra = scratch.0.join("extra");
        let git = extra.join("lib/.git");
        // The sandbox maps root to another user, who must still be able to use the folders.
        for folder in ["objects", "refs", "hooks", "."] {
            fs::create_dir_all(git.join(folder)).unwrap();
            fs::set_permissions(git.join(folder), Permissions::from_mode(0o777)).unwrap();
        }
        fs::set_permissions(&extra, Permissions::from_mode(0o777)).unwrap();
        let hook = git.join("hooks/pre-commit");
        for (file, text) in [
            (&git.join("HEAD"), "ref: refs/heads/main\n"),
            (&hook, "mine\n"),
        ] {
            fs::write(file, text).unwrap();
            fs::set_permissions(file, Permissions::from_mode(0o666)).unwrap();
        }
        let policy = Policy {
            writable: vec![extra.canonicalize().unwrap()],
            ..Policy::default()
        };
        let setup = scratch.setup(policy);
        let tool = explore(setup.profile.clone(), OneAfterTheOther { extra });
        let setup = SessionSetup {
            added_tools: vec![tool],
            ..setup
        };
        let script = ScriptedModel::new(vec![asks_up_to(3), done()]);
        let mut session = open(setup, script, None).expect("the session opens");
        send(&session, Command::Message("look around".to_owned())).await;
        assert_eq!(prompt_end(&mut session.events).await, EndReason::Completed);
        send(&session, Command::Close).await;
        session.finish().await.unwrap();

        assert_eq!(fs::read_to_string(&hook).unwrap(), "mine\n");
        let told: Vec<_> = scratch
            .lines()
            .into_iter()
            .filter_map(|line| match line.entry {
                Entry::GitChecked { call_id, findings } => Some((call_id, findings.undone)),
                _ => None,
            })
            .collect();
        let hook = vec![GitFinding {
            folder: git.parent().unwrap().display().to_string(),
            names: vec!["hooks/pre-commit".to_owned()],
        }];
        let expected = ["call_1", "call_2"].map(|call| (Some(call.to_owned()), hook.clone()));
        assert_eq!(told, expected);
    })
    .await;
}
