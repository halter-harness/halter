//! Runs real commands through the shell tool, with a test clock standing in for time.

use std::fs;
use std::future::{Future, pending};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::event::ToolStatus;
use halter_core::tool::shell::{Ending, Shell, ShellRun, TimeLimit};

const LIMIT: TimeLimit = TimeLimit::Command(Duration::from_secs(120));

/// A folder under the system's temporary folder, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-shell-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).expect("the temporary folder is writable");
        Scratch(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

fn shell(workspace: &Path) -> Shell {
    Shell::new(workspace.to_owned(), Vec::new())
}

/// Fails the test instead of hanging it when a command is not stopped. Real time is only the
/// bound here; no result depends on it.
async fn within_3_seconds<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the command should finish within 3 seconds")
}

async fn run_to_end(command: &str, workspace: &Path) -> ShellRun {
    within_3_seconds(shell(workspace).run(command, LIMIT, &clock(), pending())).await
}

/// A named pipe that a command writes to, so a test can tell when the command got somewhere.
struct NamedPipe {
    path: PathBuf,
}

impl NamedPipe {
    fn new(scratch: &Scratch, name: &str) -> NamedPipe {
        let path = scratch.path().join(name);
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo is installed");
        assert!(made.success());
        NamedPipe { path }
    }

    /// The command with each `READY` in it turned into a write to this pipe.
    ///
    /// A template that waits after `READY` to be stopped must do so with `exec sleep`, so
    /// nothing forks while the stop comes. On macOS a signal sent to a group can miss a child
    /// forked at that moment, and the child then holds the output open until the forced stop,
    /// which a test's clock may never reach.
    fn ready_at(&self, template: &str) -> String {
        template.replace("READY", &format!("echo > '{}'", self.path.display()))
    }

    /// Resolves once something has opened the pipe to write and every writer has closed it.
    ///
    /// Opening a named pipe blocks until a writer comes, so a plain thread waits for it. If no
    /// writer ever comes, the thread is left waiting and the test fails on its time bound.
    fn closed(&self) -> impl Future<Output = ()> + use<> {
        let (closed, wait) = tokio::sync::oneshot::channel();
        let path = self.path.clone();
        std::thread::spawn(move || {
            fs::read(path).expect("the named pipe can be read");
            // The test may have ended already, and then nobody is waiting.
            let _ = closed.send(());
        });
        async {
            wait.await
                .expect("the thread reading the pipe sends once it is closed");
        }
    }
}

/// Runs a command, and once it reaches `READY`, runs out the waits of these lengths one by one.
async fn run_letting_time_pass(template: &str, limit: TimeLimit, waits: &[Duration]) -> ShellRun {
    let scratch = Scratch::new();
    let mut shell = shell(scratch.path());
    run_letting_time_pass_in(&scratch, &mut shell, template, limit, waits).await
}

/// Runs a command with a given shell, and once it reaches `READY`, runs out the waits of these
/// lengths one by one. A command with no `READY` reaches it before it starts.
async fn run_letting_time_pass_in(
    scratch: &Scratch,
    shell: &mut Shell,
    template: &str,
    limit: TimeLimit,
    waits: &[Duration],
) -> ShellRun {
    let ready = NamedPipe::new(scratch, "ready");
    let template = if template.contains("READY") {
        template.to_owned()
    } else {
        format!("READY; {template}")
    };
    let command = ready.ready_at(&template);
    let clock = clock();
    let run = shell.run(&command, limit, &clock, pending());
    let pass_time = async {
        ready.closed().await;
        for &wait in waits {
            clock.advance_through_sleep(wait).await;
        }
    };
    within_3_seconds(async { tokio::join!(run, pass_time).0 }).await
}

#[tokio::test]
async fn exit_code_and_both_streams_are_reported_in_order() {
    let scratch = Scratch::new();

    let run = run_to_end("echo out; echo err >&2; echo again; exit 3", scratch.path()).await;

    assert_eq!(run.ending, Ending::Exited(3));
    assert_eq!(run.status(), ToolStatus::Completed);
    assert_eq!(run.exit_code(), Some(3));
    assert_eq!(run.output, "exit code 3\nout\nerr\nagain\n");
    assert_eq!(run.bytes_left_out, 0);
}

#[tokio::test]
async fn a_command_that_starts_with_a_dash_runs_as_a_command() {
    let scratch = Scratch::new();
    let run = run_to_end("-x", scratch.path()).await;

    assert_eq!(run.exit_code(), Some(127));
    assert!(
        run.output.contains("-x: command not found"),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn a_silent_command_says_it_printed_nothing() {
    let scratch = Scratch::new();

    let run = run_to_end("true", scratch.path()).await;

    assert_eq!(run.output, "exit code 0\n(no output)");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn standard_input_is_empty() {
    let scratch = Scratch::new();

    let run = run_to_end("readlink /proc/self/fd/0; cat", scratch.path()).await;

    assert_eq!(run.output, "exit code 0\n/dev/null\n");
}

#[tokio::test]
async fn the_command_starts_in_the_workspace_without_hidden_variables() {
    let scratch = Scratch::new();
    let hidden = ["HOME".to_owned()];
    let mut shell = Shell::new(scratch.path().to_owned(), hidden.to_vec());

    let run = within_3_seconds(shell.run(
        r#"pwd -P; echo "${HOME-unset}"; echo "$GIT_TERMINAL_PROMPT""#,
        LIMIT,
        &clock(),
        pending(),
    ))
    .await;

    let workspace = scratch.path().canonicalize().unwrap();
    assert_eq!(
        run.output,
        format!("exit code 0\n{}\nunset\n0\n", workspace.display())
    );
}

#[tokio::test]
async fn a_long_output_keeps_its_first_and_last_8_kb() {
    let scratch = Scratch::new();
    let full: String = (1..=20_000)
        .flat_map(|number| [number.to_string(), "\n".to_owned()])
        .collect();

    let run = run_to_end("seq 1 20000", scratch.path()).await;

    let left_out = full.len() - 2 * 8192;
    assert_eq!(run.bytes_left_out, left_out as u64);
    assert_eq!(
        run.output,
        format!(
            "exit code 0\n{}\n[{left_out} bytes left out]\n{}",
            &full[..8192],
            &full[full.len() - 8192..]
        )
    );
}

#[tokio::test]
async fn bytes_that_are_not_utf8_show_as_the_replacement_mark() {
    let scratch = Scratch::new();

    let run = run_to_end(r"printf 'a\377b'", scratch.path()).await;

    assert_eq!(run.output, "exit code 0\na\u{FFFD}b");
}

#[tokio::test]
async fn a_command_that_cannot_start_fails_and_says_why() {
    let scratch = Scratch::new();
    let missing = scratch.path().join("missing");

    let run = run_to_end("true", &missing).await;

    assert!(matches!(run.ending, Ending::CouldNotStart(_)));
    assert_eq!(run.status(), ToolStatus::Failed);
    assert_eq!(run.exit_code(), None);
    assert!(
        run.output.starts_with("the command could not start: "),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn the_time_limit_stops_the_command() {
    let run = run_letting_time_pass(
        "echo begun; READY; exec sleep 30",
        LIMIT,
        &[Duration::from_secs(120)],
    )
    .await;

    assert_eq!(run.ending, Ending::TimedOut(LIMIT));
    assert_eq!(run.status(), ToolStatus::TimedOut);
    assert_eq!(run.exit_code(), None);
    assert_eq!(run.duration, Duration::from_secs(120));
    assert_eq!(run.output, "timed out after 120 s and was stopped\nbegun\n");
}

#[tokio::test]
async fn the_prompts_time_running_out_is_told_apart() {
    let limit = TimeLimit::PromptTime(Duration::from_millis(2500));

    let run = run_letting_time_pass(
        "READY; exec sleep 30",
        limit,
        &[Duration::from_millis(2500)],
    )
    .await;

    assert_eq!(run.ending, Ending::TimedOut(limit));
    assert_eq!(run.status(), ToolStatus::TimedOut);
    assert_eq!(
        run.output,
        "stopped after 2.5 s because the prompt's time ran out\n(no output)"
    );
}

#[tokio::test]
async fn a_stop_reaches_every_process_in_the_group() {
    // The job in the background holds the output open, so the call can only end without the
    // forced stop once the polite stop has reached the job too.
    let run = run_letting_time_pass(
        "sleep 30 & READY; exec sleep 30",
        LIMIT,
        &[Duration::from_secs(120)],
    )
    .await;

    assert_eq!(run.ending, Ending::TimedOut(LIMIT));
}

#[tokio::test]
async fn a_paused_command_still_gets_the_polite_stop() {
    // A paused process holds SIGTERM until it is woken, so without the wake-up it would wait
    // for the forced stop.
    let run = run_letting_time_pass(
        "READY; kill -STOP $$; exec sleep 30",
        LIMIT,
        &[Duration::from_secs(120)],
    )
    .await;

    assert_eq!(run.ending, Ending::TimedOut(LIMIT));
}

#[tokio::test]
async fn a_command_that_ignores_the_polite_stop_is_killed_2_seconds_later() {
    let run = run_letting_time_pass(
        "trap '' TERM; READY; exec sleep 30",
        LIMIT,
        &[Duration::from_secs(120), Duration::from_secs(2)],
    )
    .await;

    assert_eq!(run.ending, Ending::TimedOut(LIMIT));
    assert_eq!(run.duration, Duration::from_secs(122));
}

#[tokio::test]
async fn a_cancel_stops_the_command() {
    let scratch = Scratch::new();
    let ready = NamedPipe::new(&scratch, "ready");

    let run = within_3_seconds(shell(scratch.path()).run(
        &ready.ready_at("sleep 30 & READY; exec sleep 30"),
        LIMIT,
        &clock(),
        ready.closed(),
    ))
    .await;

    assert_eq!(run.ending, Ending::Cancelled);
    assert_eq!(run.status(), ToolStatus::Cancelled);
    assert_eq!(run.exit_code(), None);
    assert_eq!(
        run.output,
        "stopped because the prompt was cancelled\n(no output)"
    );
}

#[tokio::test]
async fn a_background_job_keeps_running_and_its_early_output_is_kept() {
    let scratch = Scratch::new();
    let ask = NamedPipe::new(&scratch, "ask");
    let answer = NamedPipe::new(&scratch, "answer");
    // The job waits for a line on `ask`, prints, then writes to `answer`, so it can only answer
    // if it is still running after the call and its printing did not kill it. It holds the
    // output open after bash exits, so the tool reads on for a short while.
    let job = format!(
        "(read -r _ <'{}'; echo late; echo >'{}') & echo started",
        ask.path.display(),
        answer.path.display()
    );
    let mut shell = shell(scratch.path());

    let run = run_letting_time_pass_in(
        &scratch,
        &mut shell,
        &job,
        LIMIT,
        &[Duration::from_millis(250)],
    )
    .await;

    assert_eq!(run.ending, Ending::Exited(0));
    assert_eq!(run.output, "exit code 0\nstarted\n");
    let answered = answer.closed();
    let path = ask.path.clone();
    std::thread::spawn(move || fs::write(path, "go\n"));
    within_3_seconds(answered).await;
}

#[tokio::test]
async fn dropping_the_call_stops_the_command() {
    let scratch = Scratch::new();
    let ready = NamedPipe::new(&scratch, "ready");
    let held = NamedPipe::new(&scratch, "held");
    // Every process of the command holds `held` open until it ends. They ignore the polite
    // stop, so only a kill ends them within the bound.
    let command = ready.ready_at(&format!(
        "trap '' TERM; exec 3>'{}'; sleep 30 & READY; exec sleep 30",
        held.path.display()
    ));
    let all_ended = held.closed();
    let clock = clock();
    let mut shell = shell(scratch.path());

    let mut run = Box::pin(shell.run(&command, LIMIT, &clock, pending()));
    within_3_seconds(async {
        tokio::select! {
            _ = &mut run => panic!("the command should still be running"),
            () = ready.closed() => {}
        }
    })
    .await;
    // The start has the usual 3 seconds, which a busy machine can need. The kill has 1.
    drop(run);
    tokio::time::timeout(Duration::from_secs(1), all_ended)
        .await
        .expect("the command should be killed at once");
}
