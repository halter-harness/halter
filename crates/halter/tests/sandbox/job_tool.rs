//! Runs sessions whose model starts background jobs, waits for them and stops them, and checks what
//! the model reads and what the record holds.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::added_tool::StopCall;
use halter_core::approval::{Decision, Question};
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry, Guard, ToolStatus};
use halter_core::extensions::{HookEnding, HookTime, SetHook};
use halter_core::hook::{Hook, HookRun, RunHook, RunningHook};
use halter_core::job_ending::JobEnding;
use halter_core::model::{
    Block, DeltaSink, Message, ModelClient, ModelFailure, ModelReply, ModelRequest, StopReason,
};
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::resume::{StoppedSession, resume};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, OpenSessionHandle, SessionSetup, open, start};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::free_port::port;
use crate::host_question::{SESSION, Scratch, done, end_of, reply, resume_setup, send};
use crate::on_a_thread::on_a_thread;
use crate::support::within_3_seconds;

mod killed;
mod nested_git;
mod pause;
pub(crate) mod ports;
mod reviewed;
mod rewind;

use self::killed::kill_before_an_end;

/// How long a start waits for a job that runs on.
const FIRST_LOOK: Duration = Duration::from_secs(5);

/// How long a start waits for a job whose ports don't answer.
#[cfg(target_os = "linux")]
const PORTS_LOOK: Duration = Duration::from_secs(30);

/// A job that prints `up`, waits until something is written to the file `gate`, prints that and
/// ends with exit code 3.
const GATED: &str = "mkfifo gate; echo up; read -r word < gate; echo got $word; exit 3";

/// A job that prints `up` and runs until it is stopped.
const LASTING: &str = "echo up; exec sleep 1000";

type Reply = Result<ModelReply, ModelFailure>;

fn call(name: &str, input: Value) -> Reply {
    reply(StopReason::ToolUse, vec![block("call_1", name, input)])
}

fn block(id: &str, name: &str, input: Value) -> Block {
    Block::ToolCall {
        id: id.to_owned(),
        name: name.to_owned(),
        input,
    }
}

fn start_job(command: &str) -> Reply {
    call("job", json!({"action": "start", "command": command}))
}

fn wait_until(job: u32, text: &str) -> Reply {
    call("job", json!({"action": "wait", "job": job, "until": text}))
}

fn wait(job: u32) -> Reply {
    call("job", json!({"action": "wait", "job": job}))
}

fn stop(job: u32) -> Reply {
    call("job", json!({"action": "stop", "job": job}))
}

fn shell(command: &str) -> Reply {
    call("shell", json!({"command": command}))
}

/// A model that waits for a permit before each reply.
struct HeldModel {
    script: ScriptedModel,
    permits: Arc<Semaphore>,
}

impl ModelClient for HeldModel {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        let permit = self.permits.acquire().await;
        permit.expect("the semaphore is never closed").forget();
        self.script.call(request, deltas).await
    }
}

/// An open session whose model can start jobs, and the model.
struct Open {
    session: OpenSessionHandle,
    model: ScriptedModel,
    /// How many more replies the model gives.
    permits: Arc<Semaphore>,
    clock: ManualClock,
    outputs: PathBuf,
    /// How many jobs that run on were started.
    started: u32,
}

impl Open {
    fn new(scratch: &Scratch, replies: Vec<Reply>) -> Open {
        Open::with(with_jobs(scratch.setup(Policy::default())), replies)
    }

    fn with(setup: SessionSetup<ManualClock>, replies: Vec<Reply>) -> Open {
        let all = replies.len();
        Open::held(setup, replies, all)
    }

    /// A session whose model gives only the first `now` of its replies until it gets more permits.
    fn held(setup: SessionSetup<ManualClock>, replies: Vec<Reply>, now: usize) -> Open {
        let clock = setup.clock.clone();
        let outputs = setup.sessions_dir.join(SESSION).join("outputs");
        let model = ScriptedModel::new(replies);
        let permits = Arc::new(Semaphore::new(now));
        let held = HeldModel {
            script: model.clone(),
            permits: Arc::clone(&permits),
        };
        let session = open(setup, held, None).expect("the session opens");
        Open {
            session,
            model,
            permits,
            clock,
            outputs,
            started: 0,
        }
    }

    /// Runs a prompt in which the model starts `lasting` jobs that run on, and says how it ended.
    async fn prompt(&mut self, lasting: u32) -> EndReason {
        self.ask("do it").await;
        self.let_start(lasting).await;
        self.end().await
    }

    async fn ask(&self, text: &str) {
        send(&self.session, Command::Message(text.to_owned())).await;
    }

    /// Lets the time pass that the starts of `lasting` more jobs wait, each once its job has
    /// printed its first line, which is `up`. So the result of the start always holds that line.
    async fn let_start(&mut self, lasting: u32) {
        for _ in 0..lasting {
            self.started += 1;
            let file = self.output_file(self.started);
            let limit = Duration::from_secs(3);
            let both = tokio::time::timeout(limit, async {
                until_up(&file).await;
                self.clock.advance_through_sleep(FIRST_LOOK).await;
            });
            if both.await.is_err() {
                self.tell("the start hangs");
            }
        }
    }

    /// Fails with the record, the files and what the processes of this test program do.
    fn tell(&self, what: &str) -> ! {
        let session = self
            .outputs
            .parent()
            .expect("it lies in the session's folder");
        for folder in [session, &self.outputs] {
            for file in fs::read_dir(folder).into_iter().flatten().flatten() {
                let text = fs::read_to_string(file.path()).unwrap_or_default();
                eprintln!("== {}\n{text}", file.path().display());
            }
        }
        let run = |program: &str, arguments: &[&str]| {
            let ran = std::process::Command::new(program).args(arguments).output();
            ran.map(|ran| String::from_utf8_lossy(&ran.stdout).into_owned())
                .unwrap_or_default()
        };
        let all = run("ps", &["-axo", "pid=,ppid=,pgid=,stat=,etime=,command="]);
        let mut ours = vec![std::process::id()];
        let number = |line: &str, at| line.split_whitespace().nth(at)?.parse::<u32>().ok();
        // A child can come before its parent in the list.
        for _ in 0..5 {
            for line in all.lines() {
                if let (Some(pid), Some(parent)) = (number(line, 0), number(line, 1))
                    && ours.contains(&parent)
                    && !ours.contains(&pid)
                {
                    ours.push(pid);
                }
            }
        }
        for line in all.lines() {
            if number(line, 0).is_some_and(|pid| ours.contains(&pid)) {
                eprintln!("{line}");
            }
        }
        // Without names of hosts or ports, which it would ask the network for.
        let ours: Vec<String> = ours.iter().map(u32::to_string).collect();
        let files = ["-nP", "-p", &ours.join(",")];
        eprintln!("{}", run("/usr/sbin/lsof", &files));
        panic!("{what}");
    }

    fn output_file(&self, job: u32) -> PathBuf {
        self.outputs.join(format!("job-{job}.txt"))
    }

    /// Reads events until the prompt ends, and says how it did. Each event may take 3 seconds, since
    /// a prompt can start many programs, and a slow Mac takes longer for all of them.
    async fn end(&mut self) -> EndReason {
        loop {
            let limit = Duration::from_secs(3);
            let Ok(event) = tokio::time::timeout(limit, self.session.events.recv()).await else {
                self.tell("the prompt hangs after the start");
            };
            let event = event.expect("the prompt ends before the session");
            if let Event::Recorded(line) = event
                && let Entry::PromptEnded { end, .. } = line.entry
            {
                return end;
            }
        }
    }

    /// Reads events until the next call has its result.
    async fn result(&mut self) {
        self.line(|entry| matches!(entry, Entry::ToolCallFinished { .. }))
            .await;
    }

    /// Reads events until one line fits `wanted`. Each event may take 3 seconds here too.
    async fn line(&mut self, wanted: impl Fn(&Entry) -> bool) -> Entry {
        loop {
            let event = within_3_seconds(self.session.events.recv()).await;
            if let Event::Recorded(line) = event.expect("the line comes")
                && wanted(&line.entry)
            {
                return line.entry;
            }
        }
    }

    /// Reads events until the next call has started.
    async fn waiting(&mut self) {
        self.line(|entry| matches!(entry, Entry::ToolCallStarted { .. }))
            .await;
    }

    async fn close(self) {
        send(&self.session, Command::Close).await;
        within_3_seconds(self.session.finish())
            .await
            .expect("the session closes");
    }
}

fn with_jobs(setup: SessionSetup<ManualClock>) -> SessionSetup<ManualClock> {
    SessionSetup {
        job_tool: true,
        check: None,
        ..setup
    }
}

/// Waits until the job whose output goes to `file` has printed `up`.
async fn until_up(file: &Path) {
    while !fs::read_to_string(file).is_ok_and(|text| text.contains("up\n")) {
        tokio::task::yield_now().await;
    }
}

/// The status and the text of each result in the record.
fn results(scratch: &Scratch) -> Vec<(ToolStatus, String)> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { status, output, .. } => Some((status, output)),
            _ => None,
        })
        .collect()
}

/// The texts of the results alone, each of a call that completed.
fn completed(scratch: &Scratch) -> Vec<String> {
    let results = results(scratch).into_iter();
    results
        .map(|(status, output)| {
            assert_eq!(status, ToolStatus::Completed, "{output}");
            output
        })
        .collect()
}

/// The number and the ending of each job that ended, in the record's order.
fn endings(scratch: &Scratch) -> Vec<(u32, JobEnding)> {
    let lines = scratch.lines().into_iter();
    lines
        .filter_map(|line| match line.entry {
            Entry::JobEnded { job, ending, .. } => Some((job, ending)),
            _ => None,
        })
        .collect()
}

fn exited(code: i32) -> JobEnding {
    JobEnding::Exited {
        exit_code: Some(code),
        signal: None,
    }
}

/// The user's messages in a request, Halter's own lines among them.
fn told(request: &ModelRequest) -> Vec<&str> {
    let messages = request.messages.iter();
    messages
        .filter_map(|message| match message {
            Message::User { text, .. } => Some(text.as_str()),
            Message::Assistant { .. } | Message::ToolResults { .. } => None,
        })
        .collect()
}

#[tokio::test]
async fn a_job_runs_beside_a_command_and_a_wait_gives_its_new_output_and_its_end() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(GATED),
        shell("echo go > gate"),
        wait(1),
        wait(1),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let saved = fs::read_to_string(open.output_file(1)).unwrap();
    open.close().await;

    let results = completed(&scratch);
    let started = format!(
        "Job 1 ({GATED}) is running, 5s so far.\nOutput so far, all of it in \
         $HALTER_OUTPUTS/job-1.txt:\nup\n"
    );
    assert_eq!(results[0], started);
    let ended = format!("Job 1 ({GATED}) ended after 5s with exit code 3.\n");
    let new = "Output since the last result, all of it in $HALTER_OUTPUTS/job-1.txt:\ngot go\n";
    assert_eq!(results[2], format!("{ended}{new}"));
    let again = "No new output. This is what came last, all of it in $HALTER_OUTPUTS/job-1.txt:\n\
        got go\n";
    assert_eq!(results[3], format!("{ended}{again}"));
    assert_eq!(saved, "up\ngot go\n");
}

#[tokio::test]
async fn the_record_holds_a_line_for_the_start_and_the_end_of_a_job() {
    let scratch = Scratch::new();
    let mut open = Open::new(&scratch, vec![start_job("echo hello; exit 4"), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;

    let lines = scratch.lines().into_iter().map(|line| line.entry);
    let about_calls: Vec<Entry> = lines
        .filter(|entry| {
            matches!(
                entry,
                Entry::ToolCallStarted { .. }
                    | Entry::JobStarted { .. }
                    | Entry::JobEnded { .. }
                    | Entry::ToolCallFinished { .. }
            )
        })
        .collect();
    let [
        Entry::ToolCallStarted {
            call_id,
            cannot_write_workspace,
            ..
        },
        job_started,
        job_ended,
        Entry::ToolCallFinished {
            exit_code,
            output_file,
            ..
        },
    ] = &about_calls[..]
    else {
        panic!("{about_calls:?}");
    };
    assert!(*cannot_write_workspace);
    assert_eq!(
        *job_started,
        Entry::JobStarted {
            job: 1,
            call_id: call_id.clone(),
            command: "echo hello; exit 4".to_owned(),
            ports: Vec::new(),
            output_file: "outputs/job-1.txt".to_owned(),
            workspace_before: None,
        }
    );
    assert_eq!(
        *job_ended,
        Entry::JobEnded {
            job: 1,
            ending: exited(4),
            ran_ms: Some(0),
            output_bytes: Some(6),
            network: None,
            workspace_after: None,
        }
    );
    assert_eq!(*exit_code, Some(4));
    assert_eq!(output_file.as_deref(), Some("outputs/job-1.txt"));
}

#[tokio::test]
async fn an_end_that_a_result_told_of_gets_no_line_and_another_gets_one() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job("exit 4"),
        start_job(GATED),
        shell("echo go > gate; while [ ! -e done ]; do :; done"),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.started = 1;
    open.let_start(1).await;
    open.line(|entry| matches!(entry, Entry::JobEnded { job: 2, .. }))
        .await;
    fs::write(scratch.0.join("work/done"), "").unwrap();
    assert_eq!(open.end().await, EndReason::Completed);

    let requests = open.model.requests();
    let last = requests.last().unwrap();
    let line = format!(
        "Halter: job 2 ({GATED}) ended after 5s with exit code 3. Wait for it to get its output."
    );
    assert_eq!(told(last), ["do it", line.as_str()]);
    // It stands below the result of the call that ran meanwhile.
    assert!(matches!(last.messages.last(), Some(Message::User { .. })));
    open.close().await;
}

#[tokio::test]
async fn a_stopped_job_is_gone_when_the_call_returns() {
    let scratch = Scratch::new();
    let replies = vec![start_job(LASTING), stop(1), stop(1), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let requests = open.model.requests();
    open.close().await;

    let results = completed(&scratch);
    let stopped = "Job 1 (echo up; exec sleep 1000) was stopped by the model after 5s.";
    assert!(results[1].starts_with(stopped), "{}", results[1]);
    assert!(results[2].starts_with(stopped), "{}", results[2]);
    assert_eq!(endings(&scratch), [(1, JobEnding::StoppedByModel)]);
    assert_eq!(told(requests.last().unwrap()), ["do it"]);
}

#[tokio::test]
async fn the_user_can_stop_a_job_while_the_model_waits_for_it_and_while_no_prompt_runs() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(LASTING),
        start_job(LASTING),
        wait(1),
        done(),
        done(),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(2).await;
    open.waiting().await;
    // No job has this number, so nothing comes of it.
    send(&open.session, Command::StopJob(7)).await;
    send(&open.session, Command::StopJob(1)).await;
    assert_eq!(open.end().await, EndReason::Completed);
    let result = &completed(&scratch)[2];
    assert!(result.contains("was stopped by the user after"), "{result}");

    send(&open.session, Command::StopJob(2)).await;
    open.line(|entry| matches!(entry, Entry::JobEnded { .. }))
        .await;
    let stopped = JobEnding::StoppedByUser;
    assert_eq!(endings(&scratch), [(1, stopped.clone()), (2, stopped)]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let request = open.model.requests().pop().unwrap();
    let line = told(&request)
        .into_iter()
        .rfind(|text| text.starts_with("Halter:"));
    assert!(line.unwrap().contains("job 2 (") && line.unwrap().contains("stopped by the user"));
    open.close().await;
}

#[tokio::test]
async fn a_wait_ends_when_its_text_appears() {
    let scratch = Scratch::new();
    let command = "mkfifo gate; echo up; read -r word < gate; echo ready; exec sleep 1000";
    let replies = vec![start_job(command), wait_until(1, "ready"), stop(1), done()];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    open.result().await;
    let time = open.clock.advance_through_sleep(Duration::from_secs(1));
    within_3_seconds(time).await;
    // The machine sleeps during the wait, and the job with it.
    open.clock.advance_asleep(Duration::from_hours(8));
    fs::write(scratch.0.join("work/gate"), "go\n").unwrap();
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let took = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { duration_ms, .. } => duration_ms,
            _ => None,
        });
    assert_eq!(took.collect::<Vec<_>>()[1], 1_000);
    let waited = &completed(&scratch)[1];
    let expected = "is running, 6s so far.\n\"ready\" appeared.\nOutput since the last result, all \
        of it in $HALTER_OUTPUTS/job-1.txt:\nready\n";
    assert!(waited.ends_with(expected), "{waited}");
}

#[tokio::test]
async fn a_wait_whose_time_is_up_says_whether_its_text_came_before() {
    let scratch = Scratch::new();
    let wait_for = |text: &str| {
        call(
            "job",
            json!({"action": "wait", "job": 1, "until": text, "seconds": 30}),
        )
    };
    let replies = vec![
        start_job(LASTING),
        wait_for("up"),
        wait_for("down"),
        stop(1),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    for _ in 0..2 {
        let time = open.clock.advance_through_sleep(Duration::from_secs(30));
        within_3_seconds(time).await;
    }
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let results = completed(&scratch);
    let earlier = "is running, 35s so far.\n\"up\" did not appear again. It is in output from before \
        the last result.\nIt has printed nothing since the last result.";
    assert!(results[1].ends_with(earlier), "{}", results[1]);
    let never = "is running, 1m 5s so far.\n\"down\" did not appear.\nIt has printed nothing since \
        the last result.";
    assert!(results[2].ends_with(never), "{}", results[2]);
}

#[tokio::test]
async fn a_message_ends_a_wait_and_a_cancel_ends_the_prompt_and_not_the_job() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(LASTING),
        wait(1),
        wait(1),
        stop(1),
        done(),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    open.result().await;
    open.waiting().await;
    open.ask("look at the log").await;
    open.waiting().await;
    send(&open.session, Command::Cancel).await;
    assert_eq!(open.end().await, EndReason::Cancelled);
    assert_eq!(endings(&scratch), []);
    // The job is there for the next prompt.
    open.ask("stop it").await;
    assert_eq!(open.end().await, EndReason::Completed);
    let requests = open.model.requests();
    open.close().await;

    let results = results(&scratch);
    let expected = "is running, 5s so far.\nThe user sent a message, so this returned early.\nIt has \
        printed nothing since the last result.";
    assert_eq!(results[1].0, ToolStatus::Completed);
    assert!(results[1].1.ends_with(expected), "{}", results[1].1);
    assert_eq!(told(&requests[2]), ["do it", "look at the log"]);
    assert_eq!(results[2].0, ToolStatus::Cancelled);
    assert!(results[2].1.contains("The user stopped the prompt.\n"));
    assert_eq!(endings(&scratch), [(1, JobEnding::StoppedByModel)]);
}

#[tokio::test]
async fn a_wait_returns_at_once_when_the_model_has_not_read_a_message() {
    let scratch = Scratch::new();
    let replies = vec![
        start_job(LASTING),
        reply(
            StopReason::ToolUse,
            vec![
                block("call_a", "shell", json!({"command": "read -r word < gate"})),
                block("call_b", "job", json!({"action": "wait", "job": 1})),
            ],
        ),
        stop(1),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    let gate = scratch.0.join("work/gate");
    let made = std::process::Command::new("mkfifo").arg(&gate).status();
    assert!(made.unwrap().success());
    open.ask("do it").await;
    open.let_start(1).await;
    open.result().await;
    open.waiting().await;
    open.ask("look at the log").await;
    open.line(|entry| matches!(entry, Entry::UserMessage { .. }))
        .await;
    // The write waits until the command reads, and Halter starts the command on this thread.
    let opened = on_a_thread(|| fs::write(gate, "go\n"));
    assert_eq!(open.end().await, EndReason::Completed);
    opened.await.unwrap().unwrap();
    open.close().await;

    let waited = &completed(&scratch)[2];
    assert!(waited.contains("The user sent a message"), "{waited}");
}

#[tokio::test]
async fn calls_that_fit_no_job_start_nothing_and_say_why() {
    let scratch = Scratch::new();
    let replies = vec![
        wait(1),
        call("job", json!({"action": "start", "job": 1})),
        start_job("exit 0"),
        stop(7),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;

    let results = results(&scratch);
    let rejected = |text: &str| (ToolStatus::Rejected, text.to_owned());
    assert_eq!(
        results[0],
        rejected("there is no job 1; no job was started in this session")
    );
    assert_eq!(
        results[1],
        rejected("the input does not fit the job tool: start takes command, and may take ports")
    );
    assert_eq!(
        results[3],
        rejected("there is no job 7; the only one so far is job 1")
    );
}

#[tokio::test]
async fn a_sixth_job_is_refused_with_the_list_and_its_number_is_not_used_up() {
    let scratch = Scratch::new();
    let mut replies: Vec<Reply> = (0..6).map(|_| start_job(LASTING)).collect();
    replies.extend([stop(2), start_job("exit 0"), done(), done()]);
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(5).await, EndReason::Completed);
    open.close().await;

    let results = results(&scratch);
    let each: Vec<String> = (1..=5)
        .map(|job| format!("job {job} ({LASTING})"))
        .collect();
    let refused = format!(
        "5 jobs are running, and no more can run at once: {}. Stop one or wait for one to end.",
        each.join(", ")
    );
    assert_eq!(results[5], (ToolStatus::Failed, refused));
    assert!(results[7].1.starts_with("Job 6 (exit 0) ended"));
}

#[tokio::test]
async fn a_session_without_the_tool_has_no_job() {
    let scratch = Scratch::new();
    let setup = scratch.setup(Policy::default());
    let mut open = Open::with(setup, vec![start_job("touch made"), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let requests = open.model.requests();
    open.close().await;

    let refused = "there is no tool named \"job\"; the tools are shell and edit".to_owned();
    assert_eq!(results(&scratch), [(ToolStatus::Rejected, refused)]);
    assert_eq!(requests[0].tools.len(), 2);
    assert!(!requests[0].system.contains("`job`"));
    assert!(!scratch.0.join("work/made").exists());
}

/// A hook that keeps what it was given and refuses a call with the word `forbidden` in it.
#[derive(Debug, Default)]
struct Watcher(Mutex<Vec<Value>>);

impl RunHook for Watcher {
    fn run<'a>(&'a self, input: &'a str, _: Duration, _: StopCall<'a>) -> RunningHook<'a> {
        let input: Value = serde_json::from_str(input).expect("a hook gets JSON");
        let code = if input.to_string().contains("forbidden") {
            2
        } else {
            0
        };
        self.0.lock().expect("no run panicked").push(input);
        Box::pin(std::future::ready(HookRun::silent(HookEnding::Exited {
            code,
        })))
    }

    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn a_start_meets_the_rules_and_the_hooks_of_a_shell_call() {
    let scratch = Scratch::new();
    let watcher = Arc::new(Watcher::default());
    let policy = Policy {
        rules: vec![
            SourcedRule {
                rule: PolicyRule::Refuse(vec!["echo".to_owned(), "wipe".to_owned()]),
                from: PathBuf::from("/home/example/policy.toml"),
            },
            SourcedRule {
                rule: PolicyRule::Ask(vec!["echo".to_owned(), "deploy".to_owned()]),
                from: PathBuf::from("/home/example/policy.toml"),
            },
        ],
        ..Policy::default()
    };
    let hook = Hook {
        set: SetHook {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec!["watcher".to_owned()],
            pin_sha256: "77aa".to_owned(),
        },
        settings_sha256: "88bb".to_owned(),
        is_on: true,
        limit: Duration::from_secs(10),
        runner: Arc::clone(&watcher) as Arc<dyn RunHook>,
    };
    let setup = SessionSetup {
        hooks: vec![hook],
        ..with_jobs(scratch.setup(policy))
    };
    let replies = vec![
        start_job("echo wipe"),
        start_job("echo forbidden"),
        start_job("echo deploy"),
        start_job("echo deploy now"),
        done(),
    ];
    let mut open = Open::with(setup, replies);
    open.ask("do it").await;
    for decision in [Decision::Refused, Decision::Allowed] {
        let asked = open
            .line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
            .await;
        let Entry::ApprovalRequested {
            call_id,
            question: Question::Command { .. },
            ..
        } = asked
        else {
            panic!("{asked:?}");
        };
        send(&open.session, Command::Decide { call_id, decision }).await;
    }
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let statuses: Vec<ToolStatus> = results(&scratch)
        .iter()
        .map(|(status, _)| *status)
        .collect();
    let refused = ToolStatus::RefusedByBoundary;
    assert_eq!(
        statuses,
        [
            refused,
            refused,
            ToolStatus::RefusedByBoundary,
            ToolStatus::Completed
        ]
    );
    assert_eq!(endings(&scratch), [(1, exited(0))]);
    let seen = watcher.0.lock().unwrap();
    // The last one is seen again after the yes.
    assert_eq!(seen.len(), 5);
    assert_eq!(seen[4]["tool"], "shell");
    assert_eq!(seen[4]["arguments"], json!({"command": "echo deploy now"}));
}

#[tokio::test]
async fn a_session_with_the_tool_tells_the_model_of_it() {
    let scratch = Scratch::new();
    let mut open = Open::new(&scratch, vec![done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let request = &open.model.requests()[0];
    open.close().await;

    let names: Vec<&str> = request.tools.iter().map(|tool| &*tool.name).collect();
    assert_eq!(names, ["shell", "edit", "job"]);
    assert!(request.tools[0].description.contains("with the job tool"));
    let about = "You also have `job`. It runs a command that keeps running while you work, such as \
        a server or a\nlong test run, and you are told when it ends.\n";
    // Only a Mac's commands share their local ports with the rest of the computer.
    let about_ports = if cfg!(target_os = "macos") {
        "The ports that a job names are the exception to closed local ports. They are open to each \
         command\nand job that starts once they answer, and stay closed to one that started \
         before. So start a server\nbefore the job that calls it.\n"
    } else {
        ""
    };
    let ends = format!("{about}{about_ports}");
    assert!(request.system.ends_with(&ends), "{}", request.system);
}

#[tokio::test]
async fn a_model_that_stops_while_a_job_runs_is_told_once_in_a_prompt() {
    let scratch = Scratch::new();
    let replies = vec![start_job(LASTING), done(), done(), done(), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let first = open.model.requests();
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let second = open.model.requests();
    open.close().await;

    let line = format!(
        "Halter: job 1 ({LASTING}) is still running. Wait for it, stop it, or say that you are \
         leaving it running."
    );
    assert_eq!(first.len(), 3);
    assert_eq!(told(&first[2]), ["do it", &line]);
    assert_eq!(second.len(), 5);
    assert_eq!(told(&second[4]), ["do it", &line, "do it", &line]);
    let guards = scratch.lines().into_iter().filter(|line| {
        matches!(
            line.entry,
            Entry::GuardMessage {
                guard: Guard::RunningJobs,
                ..
            }
        )
    });
    assert_eq!(guards.count(), 2);
    assert_eq!(endings(&scratch), [(1, JobEnding::SessionClosed)]);
}

#[tokio::test]
async fn a_session_of_one_prompt_stops_its_jobs_and_says_so_before() {
    let scratch = Scratch::new();
    let model = ScriptedModel::new(vec![start_job(LASTING), start_job(LASTING), done(), done()]);
    let setup = with_jobs(scratch.setup(Policy::default()));
    let clock = setup.clock.clone();
    let session = start(setup, "do it".to_owned(), model.clone(), None).unwrap();
    let outputs = scratch.sessions().join(SESSION).join("outputs");
    let time = async {
        for job in 1..=2 {
            within_3_seconds(until_up(&outputs.join(format!("job-{job}.txt")))).await;
            within_3_seconds(clock.advance_through_sleep(FIRST_LOOK)).await;
        }
    };
    let (end, ()) = tokio::join!(end_of(session), time);

    assert_eq!(end.unwrap(), EndReason::Completed);
    let requests = model.requests();
    let line = format!(
        "Halter: job 1 ({LASTING}) and job 2 ({LASTING}) are still running. Wait for them or stop \
         them. They are stopped once you finish."
    );
    assert_eq!(told(&requests[3]), ["do it", &line]);
    let mut endings = endings(&scratch);
    endings.sort_by_key(|(job, _)| *job);
    let closed = JobEnding::SessionClosed;
    assert_eq!(endings, [(1, closed.clone()), (2, closed)]);
}

#[tokio::test]
async fn a_session_of_one_prompt_stops_its_jobs_when_the_prompt_reaches_its_limits() {
    let scratch = Scratch::new();
    let mut setup = with_jobs(scratch.setup(Policy::default()));
    setup.limits.max_turns = 1;
    let clock = setup.clock.clone();
    let model = ScriptedModel::new(vec![start_job(LASTING)]);
    let session = start(setup, "do it".to_owned(), model, None).unwrap();
    let output = scratch.sessions().join(SESSION).join("outputs/job-1.txt");
    let time = async {
        within_3_seconds(until_up(&output)).await;
        within_3_seconds(clock.advance_through_sleep(FIRST_LOOK)).await;
    };
    let (end, ()) = tokio::join!(end_of(session), time);
    assert_eq!(end.unwrap(), EndReason::TurnCap);
    assert_eq!(endings(&scratch), [(1, JobEnding::SessionClosed)]);
}

#[tokio::test]
async fn an_end_while_no_prompt_runs_is_recorded_at_once_and_told_with_the_next_prompt() {
    let scratch = Scratch::new();
    let replies = vec![start_job(GATED), done(), done(), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    let before = open.model.requests().len();
    fs::write(scratch.0.join("work/gate"), "go\n").unwrap();
    open.line(|entry| matches!(entry, Entry::JobEnded { .. }))
        .await;
    assert_eq!(open.model.requests().len(), before);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    let requests = open.model.requests();
    open.close().await;

    let line = format!(
        "Halter: job 1 ({GATED}) ended after 5s with exit code 3. Wait for it to get its output."
    );
    assert_eq!(requests.len(), before + 1);
    assert_eq!(told(&requests[before])[2..], [line.as_str(), "do it"]);
}

#[tokio::test]
async fn a_command_that_runs_out_of_time_is_pointed_to_the_job_tool() {
    for offers_jobs in [true, false] {
        let scratch = Scratch::new();
        let mut setup = scratch.setup(Policy::default());
        setup.job_tool = offers_jobs;
        let mut open = Open::with(setup, vec![shell("echo up; exec sleep 1000"), done()]);
        open.ask("do it").await;
        let limit = open.clock.advance_through_sleep(Duration::from_secs(120));
        within_3_seconds(limit).await;
        assert_eq!(open.end().await, EndReason::Completed);
        open.close().await;

        let (status, text) = &results(&scratch)[0];
        assert_eq!(*status, ToolStatus::TimedOut);
        assert_eq!(
            text.contains("A background job has no time limit."),
            offers_jobs
        );
    }
}

#[tokio::test]
async fn a_host_that_a_job_was_refused_is_asked_about_and_a_yes_counts_for_it_at_once() {
    let scratch = Scratch::new();
    let port = port();
    let fetch = format!("curl -sS --noproxy '' http://localhost:{port}/");
    let command = format!(
        "mkfifo gate; echo up; read -r word < gate; {fetch}; echo first; read -r word < gate; \
         {fetch}; echo second; exec sleep 1000"
    );
    let replies = vec![
        start_job(&command),
        shell("echo go > gate"),
        wait_until(1, "first"),
        shell("echo go > gate"),
        wait_until(1, "second"),
        stop(1),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    let asked = open
        .line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    let Entry::ApprovalRequested {
        call_id,
        question: Question::Hosts { hosts },
        ..
    } = asked
    else {
        panic!("{asked:?}");
    };
    assert_eq!(hosts, [format!("localhost:{port}")]);
    let decision = Decision::Allowed;
    send(&open.session, Command::Decide { call_id, decision }).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let results = completed(&scratch);
    let allowed = format!(
        "The user then allowed localhost:{port} for the rest of this session, so a command can \
        reach them now."
    );
    assert!(results[2].ends_with(&allowed), "{}", results[2]);
    // The host is let through now, and the check of its address refuses this machine.
    assert!(
        results[4].contains("its name leads to this machine"),
        "{}",
        results[4]
    );
}

#[tokio::test]
async fn a_host_that_nobody_can_allow_is_named_without_a_question() {
    let scratch = Scratch::new();
    let command = format!("curl -sS --noproxy '' http://127.0.0.1:{}/; exit 3", port());
    let mut open = Open::new(&scratch, vec![start_job(&command), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    let result = &completed(&scratch)[0];
    assert!(
        result.contains("Halter's proxy refused 127.0.0.1:"),
        "{result}"
    );
}

#[tokio::test]
async fn a_job_that_ends_while_the_user_is_asked_about_its_host_has_ended_in_the_result() {
    let scratch = Scratch::new();
    let fetch = format!("curl -sS --noproxy '' http://localhost:{}/", port());
    let command = format!(
        "mkfifo gate; echo up; read -r word < gate; {fetch}; echo first; read -r word < gate; \
         curl -sS --noproxy '' http://later.example/; exit 3"
    );
    let replies = vec![
        start_job(&command),
        shell("echo go > gate"),
        wait_until(1, "first"),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    let asked = open
        .line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    let Entry::ApprovalRequested { call_id, .. } = asked else {
        panic!("{asked:?}");
    };
    fs::write(scratch.0.join("work/gate"), "go\n").unwrap();
    open.line(|entry| matches!(entry, Entry::JobEnded { .. }))
        .await;
    let decision = Decision::Refused;
    send(&open.session, Command::Decide { call_id, decision }).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let result = &completed(&scratch)[2];
    assert!(
        result.contains("ended after 5s with exit code 3."),
        "{result}"
    );
    let last = result.lines().last().unwrap();
    assert!(
        last.starts_with("Halter's proxy refused later.example (it is not on"),
        "a host that the job was refused meanwhile is named too: {result}"
    );
}

/// Resumes the session with a prompt in which the model makes the call `about_a_job`, and returns
/// the result.
async fn after_a_resume(scratch: &Scratch, about_a_job: Reply) -> (ToolStatus, String) {
    let stopped = StoppedSession::open(&scratch.sessions(), SESSION).expect("the session opens");
    let session = resume(
        stopped,
        resume_setup(scratch, Policy::default(), WhenAsked::Wait),
        Some("go on".to_owned()),
        ScriptedModel::new(vec![about_a_job, done()]),
        None,
    );
    let session = session.expect("the session resumes");
    let ended = end_of(session).await;
    assert_eq!(ended.expect("the prompt runs"), EndReason::Completed);
    results(scratch).pop().expect("the call has a result")
}

#[tokio::test]
async fn a_resumed_session_has_the_job_tool_when_it_had_it_before() {
    let scratch = Scratch::new();
    let mut with = Open::new(&scratch, vec![start_job("echo hi"), done()]);
    assert_eq!(with.prompt(0).await, EndReason::Completed);
    with.close().await;
    let (status, text) = after_a_resume(&scratch, start_job("echo hi")).await;
    assert_eq!(status, ToolStatus::Completed);
    assert!(text.starts_with("Job 2 (echo hi) ended"), "{text}");

    let scratch = Scratch::new();
    let mut without = Open::with(scratch.setup(Policy::default()), vec![done()]);
    assert_eq!(without.prompt(0).await, EndReason::Completed);
    without.close().await;
    let (status, text) = after_a_resume(&scratch, start_job("echo hi")).await;
    assert_eq!(status, ToolStatus::Rejected);
    assert!(text.starts_with("there is no tool named"), "{text}");
}

#[tokio::test]
async fn a_wait_for_a_job_that_was_cut_off_says_so() {
    let scratch = Scratch::new();
    let mut open = Open::new(&scratch, vec![start_job(LASTING), done(), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;
    kill_before_an_end(&scratch);

    let (status, text) = after_a_resume(&scratch, wait(1)).await;
    assert_eq!(status, ToolStatus::Completed);
    assert_eq!(
        text,
        format!(
            "Job 1 ({LASTING}) was cut off when Halter stopped.\nIt ran before this session was \
             opened again. What it printed was saved in $HALTER_OUTPUTS/job-1.txt."
        )
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_job_whose_proxy_can_not_start_says_only_that() {
    let scratch = Scratch::new();
    let mut open = Open::new(&scratch, vec![start_job(LASTING), wait(1), done()]);
    // The proxy's socket would be made here.
    let socket = format!("halter/temp/{SESSION}.job-1.proxy");
    fs::create_dir_all(scratch.0.join(socket).join("in-the-way")).unwrap();
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;

    let results = results(&scratch);
    let (status, text) = &results[0];
    assert_eq!(*status, ToolStatus::Failed);
    let start = format!("Job 1 ({LASTING}) could not start: its proxy did not start: ");
    assert!(text.starts_with(&start), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
    let waited = (ToolStatus::Completed, text.clone());
    assert_eq!(
        results[1], waited,
        "a wait for it worked, it only has no more to tell"
    );
}

#[tokio::test]
async fn a_job_that_printed_nothing_names_no_file_in_its_line() {
    let scratch = Scratch::new();
    let mut open = Open::new(&scratch, vec![start_job("exit 0"), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    let files: Vec<Option<String>> = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { output_file, .. } => Some(output_file),
            _ => None,
        })
        .collect();
    assert_eq!(files, [None]);
}

#[tokio::test]
async fn a_prompt_at_its_cap_ends_though_a_job_runs() {
    let scratch = Scratch::new();
    let mut setup = with_jobs(scratch.setup(Policy::default()));
    setup.limits.max_turns = 2;
    let mut open = Open::with(setup, vec![start_job(LASTING), done()]);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;
}

#[tokio::test]
async fn an_end_during_the_last_reply_is_told_before_the_prompt_ends() {
    let scratch = Scratch::new();
    let replies = vec![start_job(GATED), done(), done()];
    let setup = with_jobs(scratch.setup(Policy::default()));
    let mut open = Open::held(setup, replies, 1);
    open.ask("do it").await;
    open.let_start(1).await;
    open.line(|entry| matches!(entry, Entry::TurnStarted { turn: 2, .. }))
        .await;
    fs::write(scratch.0.join("work/gate"), "go\n").unwrap();
    open.line(|entry| matches!(entry, Entry::JobEnded { .. }))
        .await;
    open.permits.add_permits(2);
    assert_eq!(open.end().await, EndReason::Completed);
    let requests = open.model.requests();
    open.close().await;

    let line = format!(
        "Halter: job 1 ({GATED}) ended after 5s with exit code 3. Wait for it to get its output."
    );
    assert_eq!(requests.len(), 3);
    assert_eq!(told(&requests[1]), ["do it"]);
    assert_eq!(told(&requests[2]), ["do it", &line]);
}

#[tokio::test]
async fn a_prompt_whose_time_is_up_during_a_wait_ends_and_its_job_runs_on() {
    let scratch = Scratch::new();
    let mut setup = with_jobs(scratch.setup(Policy::default()));
    setup.limits.max_seconds = 60;
    let mut open = Open::with(setup, vec![start_job(LASTING), wait(1)]);
    open.ask("do it").await;
    open.let_start(1).await;
    let time = open.clock.advance_through_sleep(Duration::from_secs(55));
    within_3_seconds(time).await;
    assert_eq!(open.end().await, EndReason::TimeCap);
    assert_eq!(endings(&scratch), []);
    open.close().await;

    let waited = &completed(&scratch)[1];
    assert!(waited.contains("is running, 1m so far."), "{waited}");
    assert_eq!(endings(&scratch), [(1, JobEnding::SessionClosed)]);
}
