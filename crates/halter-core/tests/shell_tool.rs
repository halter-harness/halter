//! Runs real commands through the shell tool, with a test clock standing in for time.

use std::fs;
use std::future::{Future, pending};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::disk_room::DiskFilled;
use halter_core::event::ToolStatus;
use halter_core::tool::live_output::{LiveOutput, Piece};
use halter_core::tool::output_file::{OutputFolder, OutputLimits};
use halter_core::tool::shell::{Ending, Shell, ShellRun, TimeLimit};

const LIMIT: TimeLimit = TimeLimit::Command(Duration::from_secs(120));

/// The record number the tests give a call's `tool_call_started` line.
const SEQ: u64 = 7;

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

/// The session folder the tests use for a workspace: a folder inside it, so the scratch folder
/// removes both.
fn session_folder(workspace: &Path) -> PathBuf {
    workspace.join(".session")
}

fn shell(workspace: &Path) -> Shell {
    shell_with_limits(workspace, OutputLimits::DEFAULT)
}

fn shell_with_limits(workspace: &Path, limits: OutputLimits) -> Shell {
    // A test of a workspace that is missing must find it still missing.
    if workspace.is_dir() {
        fs::create_dir_all(session_folder(workspace)).expect("the scratch folder is writable");
    }
    let outputs = OutputFolder::new(&session_folder(workspace), limits);
    Shell::new(workspace.to_owned(), Vec::new(), outputs)
}

/// Fails the test instead of hanging it when a command is not stopped. Real time is only the
/// bound here; no result depends on it.
async fn within_3_seconds<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the command should finish within 3 seconds")
}

/// A live output nobody watches.
fn unwatched() -> LiveOutput {
    LiveOutput::channel(1).0
}

async fn run_to_end(command: &str, workspace: &Path) -> ShellRun {
    within_3_seconds(shell(workspace).run(command, SEQ, LIMIT, &clock(), pending(), unwatched()))
        .await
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
    let run = shell.run(&command, SEQ, limit, &clock, pending(), unwatched());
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
    let outputs = OutputFolder::new(&session_folder(scratch.path()), OutputLimits::DEFAULT);
    let mut shell = Shell::new(scratch.path().to_owned(), hidden.to_vec(), outputs);

    let run = within_3_seconds(shell.run(
        r#"pwd -P; echo "${HOME-unset}"; echo "$GIT_TERMINAL_PROMPT""#,
        SEQ,
        LIMIT,
        &clock(),
        pending(),
        unwatched(),
    ))
    .await;

    let workspace = scratch.path().canonicalize().unwrap();
    assert_eq!(
        run.output,
        format!("exit code 0\n{}\nunset\n0\n", workspace.display())
    );
}

/// The numbers 1 to 20,000, one per line, as `seq 1 20000` prints them: 108,894 bytes.
fn numbers() -> String {
    (1..=20_000)
        .flat_map(|number| [number.to_string(), "\n".to_owned()])
        .collect()
}

/// The saved output of the call with record number `seq`.
fn saved(workspace: &Path, seq: u64) -> PathBuf {
    session_folder(workspace).join(format!("outputs/{seq}.txt"))
}

#[tokio::test]
async fn an_error_in_the_part_left_out_is_shown() {
    let scratch = Scratch::new();
    let command = "echo 'error: at the start'; seq 1 9000; echo 'error[E0308]: mismatched types'; \
                   seq 1 9000; echo 'error: at the end'";

    let run = run_to_end(command, scratch.path()).await;

    let (_, after) = run.output.split_once("$HALTER_OUTPUTS/7.txt]\n").unwrap();
    let shown = "[Lines in that part that name an error:]\nerror[E0308]: mismatched types\n\
                 [The end of the output:]\n";
    let end = after.strip_prefix(shown).unwrap();
    assert_eq!(end.len(), 8192);
    assert!(end.ends_with("9000\nerror: at the end\n"));
}

async fn run_in(shell: &mut Shell, command: &str, seq: u64) -> ShellRun {
    within_3_seconds(shell.run(command, seq, LIMIT, &clock(), pending(), unwatched())).await
}

#[tokio::test]
async fn a_long_output_keeps_its_first_and_last_8_kb_and_is_saved_whole() {
    let scratch = Scratch::new();
    let full = numbers();

    let run = run_to_end("seq 1 20000", scratch.path()).await;

    let left_out = full.len() - 2 * 8192;
    assert_eq!(run.bytes_left_out, left_out as u64);
    assert_eq!(
        run.output,
        format!(
            "exit code 0\n{}\n[{left_out} bytes left out. The full output is in \
             $HALTER_OUTPUTS/7.txt]\n{}",
            &full[..8192],
            &full[full.len() - 8192..]
        )
    );
    assert_eq!(run.output_file.as_deref(), Some("outputs/7.txt"));
    assert_eq!(
        fs::read_to_string(saved(scratch.path(), SEQ)).unwrap(),
        full
    );
}

/// The note in place of the middle of a line of 20,000 bytes.
const NOTE: &str = "[18500 bytes of this line left out. If a search matched this line, the match \
    may be in that part. grep -o shows only the match.]";

/// Prints a short line, one of 20,000 bytes and another short one.
const ONE_LONG_LINE: &str = "echo before; printf '%020000d\\n' 7; echo after";

#[tokio::test]
async fn a_very_long_line_is_shortened_so_that_every_other_line_shows() {
    let scratch = Scratch::new();

    let run = run_to_end(ONE_LONG_LINE, scratch.path()).await;

    assert_eq!(
        run.output,
        format!(
            "exit code 0\nbefore\n{}{NOTE}{}7\nafter\n\
             [18500 bytes left out. The full output is in $HALTER_OUTPUTS/7.txt]",
            "0".repeat(1000),
            "0".repeat(499)
        )
    );
    assert_eq!(run.bytes_left_out, 18_500);
    assert_eq!(
        fs::read_to_string(saved(scratch.path(), SEQ)).unwrap(),
        format!("before\n{}7\nafter\n", "0".repeat(19_999))
    );
}

#[tokio::test]
async fn an_output_that_is_still_too_long_loses_its_middle_too() {
    let scratch = Scratch::new();

    let run = run_to_end(&format!("{ONE_LONG_LINE}; seq 1 20000"), scratch.path()).await;

    let full = fs::read_to_string(saved(scratch.path(), SEQ)).unwrap();
    let (start, end) = run.output.split_once("\n[").unwrap();
    assert!(start.contains(NOTE), "{start}");
    assert!(end.ends_with(&full[full.len() - 8192..]), "{end}");
    // The line in the middle counts what is missing there, and the record counts all of it.
    let in_the_middle =
        full.len() - (start.len() - "exit code 0\n".len() - NOTE.len()) - 18_500 - 8192;
    assert!(
        end.starts_with(&format!("{in_the_middle} bytes left out.")),
        "{end}"
    );
    assert_eq!(run.bytes_left_out, (in_the_middle + 18_500) as u64);
}

#[tokio::test]
async fn an_output_shown_whole_makes_no_file() {
    let scratch = Scratch::new();

    // 16 KiB is the most the model is shown whole.
    let run = run_to_end("head -c 16384 /dev/zero", scratch.path()).await;

    assert_eq!(run.bytes_left_out, 0);
    assert_eq!(run.output_file, None);
    assert!(!session_folder(scratch.path()).join("outputs").exists());
}

#[tokio::test]
async fn commands_are_told_the_outputs_folder() {
    let scratch = Scratch::new();

    let run = run_to_end(r#"echo "$HALTER_OUTPUTS""#, scratch.path()).await;

    let folder = session_folder(scratch.path()).join("outputs");
    assert_eq!(run.output, format!("exit code 0\n{}\n", folder.display()));
}

#[tokio::test]
async fn only_the_owner_can_read_the_saved_output() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();

    run_to_end("seq 1 20000", scratch.path()).await;

    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&session_folder(scratch.path()).join("outputs")), 0o700);
    assert_eq!(mode(&saved(scratch.path(), SEQ)), 0o600);
}

#[tokio::test]
async fn the_limit_for_one_call_stops_the_writing() {
    let scratch = Scratch::new();
    let limits = OutputLimits {
        per_call: 20_000,
        per_session: 1_000_000,
    };
    let mut shell = shell_with_limits(scratch.path(), limits);

    let run = run_in(&mut shell, "seq 1 20000", SEQ).await;

    assert!(
        run.output
            .contains("bytes left out. Only the first 20000 bytes are in $HALTER_OUTPUTS/7.txt]"),
        "{}",
        run.output
    );
    let file = fs::read_to_string(saved(scratch.path(), SEQ)).unwrap();
    assert_eq!(file, numbers()[..20_000]);
    assert_eq!(run.output_file.as_deref(), Some("outputs/7.txt"));
}

#[tokio::test]
async fn the_limit_for_the_session_spans_its_calls() {
    let scratch = Scratch::new();
    let limits = OutputLimits {
        per_call: 20_000,
        per_session: 30_000,
    };
    let mut shell = shell_with_limits(scratch.path(), limits);

    run_in(&mut shell, "seq 1 20000", 7).await;
    let second = run_in(&mut shell, "seq 1 20000", 8).await;
    let third = run_in(&mut shell, "seq 1 20000", 9).await;

    assert!(
        second
            .output
            .contains("Only the first 10000 bytes are in $HALTER_OUTPUTS/8.txt]"),
        "{}",
        second.output
    );
    assert!(
        third.output.contains(
            "bytes left out. The full output was not saved: the session's limit for saved \
             output is reached]"
        ),
        "{}",
        third.output
    );
    assert_eq!(third.output_file, None);
    assert!(!saved(scratch.path(), 9).exists());
}

#[tokio::test]
async fn a_resumed_session_counts_the_files_already_saved() {
    let scratch = Scratch::new();
    let outputs = session_folder(scratch.path()).join("outputs");
    fs::create_dir_all(&outputs).unwrap();
    fs::write(outputs.join("3.txt"), vec![b'x'; 25_000]).unwrap();
    let limits = OutputLimits {
        per_call: 20_000,
        per_session: 30_000,
    };
    let mut shell = shell_with_limits(scratch.path(), limits);

    let run = run_in(&mut shell, "seq 1 20000", SEQ).await;

    assert!(
        run.output
            .contains("Only the first 5000 bytes are in $HALTER_OUTPUTS/7.txt]"),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn an_output_that_cannot_be_saved_still_comes_back_cut() {
    let scratch = Scratch::new();
    // A file where the folder should be, so the folder cannot be made.
    fs::create_dir_all(session_folder(scratch.path())).unwrap();
    fs::write(session_folder(scratch.path()).join("outputs"), "").unwrap();
    let full = numbers();

    let run = run_to_end("seq 1 20000", scratch.path()).await;

    assert_eq!(run.status(), ToolStatus::Completed);
    assert!(
        run.output
            .starts_with(&format!("exit code 0\n{}\n", &full[..8192]))
    );
    assert!(run.output.ends_with(&full[full.len() - 8192..]));
    // A folder that cannot be listed counts as full, so a resume cannot reset the limit.
    assert!(
        run.output.contains(
            "bytes left out. The full output was not saved: the session's limit for saved \
             output is reached]"
        ),
        "{}",
        run.output
    );
    assert_eq!(run.output_file, None);
}

#[tokio::test]
async fn a_shortened_line_whose_output_cannot_be_saved_says_so() {
    let scratch = Scratch::new();
    fs::create_dir_all(session_folder(scratch.path())).unwrap();
    fs::write(session_folder(scratch.path()).join("outputs"), "").unwrap();

    let run = run_to_end(ONE_LONG_LINE, scratch.path()).await;

    assert!(
        run.output.ends_with(
            "\nafter\n[18500 bytes left out. The full output was not saved: the session's limit \
             for saved output is reached]"
        ),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn a_link_where_the_file_goes_is_not_written_through() {
    let scratch = Scratch::new();
    let outputs = session_folder(scratch.path()).join("outputs");
    fs::create_dir_all(&outputs).unwrap();
    let target = scratch.path().join("target.txt");
    fs::write(&target, "kept").unwrap();
    std::os::unix::fs::symlink(&target, outputs.join("7.txt")).unwrap();

    let run = run_to_end("seq 1 20000", scratch.path()).await;

    assert_eq!(fs::read_to_string(&target).unwrap(), "kept");
    assert!(fs::symlink_metadata(outputs.join("7.txt")).is_ok());
    assert_eq!(run.output_file, None);
    assert!(
        run.output
            .contains("The full output was not saved: File exists"),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn bytes_that_are_not_utf8_show_as_the_replacement_mark() {
    let scratch = Scratch::new();

    let run = run_to_end(r"printf 'a\377b'", scratch.path()).await;

    assert_eq!(run.output, "exit code 0\na\u{FFFD}b");
}

#[tokio::test]
async fn a_nul_byte_shows_as_the_replacement_mark() {
    let scratch = Scratch::new();

    let run = run_to_end(r"printf 'a\000b\000'", scratch.path()).await;

    assert_eq!(run.output, "exit code 0\na\u{FFFD}b\u{FFFD}");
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

/// Runs a command that writes on a disk with so many gigabytes free at its start and then at each
/// look, a second apart.
async fn run_as_the_disk_fills(free: &[f64], looks: usize) -> ShellRun {
    let scratch = Scratch::new();
    let free = free.iter().map(|gigabytes| gigabytes * 1e9);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the sizes are whole bytes far below 2^63"
    )]
    let bytes: Vec<u64> = free.map(|bytes| bytes as u64).collect();
    let told = std::sync::Mutex::new(bytes.into_iter());
    let workspace = scratch.path().to_owned();
    let mut shell = shell(scratch.path()).told_of_free_space(move |folder| {
        assert_eq!(folder, workspace);
        told.lock().expect("no look panics").next()
    });
    let waits = vec![Duration::from_secs(1); looks];
    run_letting_time_pass_in(
        &scratch,
        &mut shell,
        "echo writing; READY; exec sleep 30",
        LIMIT,
        &waits,
    )
    .await
}

#[tokio::test]
async fn a_command_that_takes_nine_tenths_of_the_free_space_is_stopped() {
    let run = run_as_the_disk_fills(&[50.0, 20.0, 5.0], 2).await;

    let filled = DiskFilled {
        before: 50_000_000_000,
        left: 5_000_000_000,
    };
    assert_eq!(run.ending, Ending::DiskFilled(filled));
    assert_eq!((run.status(), run.exit_code()), (ToolStatus::Failed, None));
    assert_eq!(run.duration, Duration::from_secs(2));
    assert_eq!(
        run.output,
        "stopped because the project's disk was nearly full: 5.0 GB free, and 50.0 GB when the \
         command started. Another program may have filled it\nwriting\n"
    );
}

#[tokio::test]
async fn a_command_that_leaves_less_than_a_gigabyte_is_stopped() {
    let run = run_as_the_disk_fills(&[2.0, 0.96], 1).await;

    let filled = DiskFilled {
        before: 2_000_000_000,
        left: 960_000_000,
    };
    assert_eq!(run.ending, Ending::DiskFilled(filled));
    assert!(run.output.contains(": 0.9 GB free,"), "{}", run.output);
}

#[tokio::test]
async fn a_command_runs_on_while_nobody_knows_the_free_space() {
    let scratch = Scratch::new();
    let mut shell = shell(scratch.path()).told_of_free_space(|_| None);
    let waits = [Duration::from_secs(120)];
    let run = run_letting_time_pass_in(&scratch, &mut shell, "READY; exec sleep 30", LIMIT, &waits);
    assert_eq!(run.await.ending, Ending::TimedOut(LIMIT));
}

#[tokio::test]
async fn a_disk_that_stops_answering_keeps_no_command_past_its_limit() {
    let scratch = Scratch::new();
    // The second look waits until the test is over.
    let (over, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(wait);
    let is_first = std::sync::atomic::AtomicBool::new(true);
    let mut shell = shell(scratch.path()).told_of_free_space(move |_| {
        if !is_first.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let _ = wait.lock().expect("no look panics").recv();
        }
        Some(50_000_000_000)
    });
    let waits = [Duration::from_secs(1), Duration::from_secs(119)];
    let run = run_letting_time_pass_in(&scratch, &mut shell, "READY; exec sleep 30", LIMIT, &waits);
    assert_eq!(run.await.ending, Ending::TimedOut(LIMIT));
    drop(over);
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
        SEQ,
        LIMIT,
        &clock(),
        ready.closed(),
        unwatched(),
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

    let mut run = Box::pin(shell.run(&command, SEQ, LIMIT, &clock, pending(), unwatched()));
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

/// Runs `command` with a live output that has room for every piece, and returns the run and
/// the pieces, all taken once the run returned.
async fn run_watched(command: &str, workspace: &Path) -> (ShellRun, Vec<Piece>) {
    let (live, mut pieces) = LiveOutput::channel(1024);
    let run =
        within_3_seconds(shell(workspace).run(command, SEQ, LIMIT, &clock(), pending(), live))
            .await;
    let mut taken = Vec::new();
    while let Ok(piece) = pieces.try_recv() {
        taken.push(piece);
    }
    (run, taken)
}

#[tokio::test]
async fn every_byte_of_output_reaches_the_live_output_in_order_before_the_run_returns() {
    let scratch = Scratch::new();

    let (run, pieces) = run_watched(
        "echo out; echo err >&2; printf 'no newline'",
        scratch.path(),
    )
    .await;

    let text: String = pieces.iter().map(|piece| piece.text.as_str()).collect();
    assert_eq!(text, "out\nerr\nno newline");
    assert!(pieces.iter().all(|piece| piece.bytes_skipped == 0));
    assert_eq!(run.output, "exit code 0\nout\nerr\nno newline");
}

#[tokio::test]
async fn a_live_output_nobody_takes_from_does_not_hold_the_command_up() {
    let scratch = Scratch::new();
    let (live, _pieces) = LiveOutput::channel(1);

    let run = within_3_seconds(shell(scratch.path()).run(
        "head -c 1048576 /dev/zero | tr '\\0' x; echo; echo done",
        SEQ,
        LIMIT,
        &clock(),
        pending(),
        live,
    ))
    .await;

    assert_eq!(run.ending, Ending::Exited(0));
    assert!(
        run.output.contains("x\ndone\n["),
        "{}",
        &run.output[run.output.len() - 100..]
    );
}

#[tokio::test]
async fn a_character_cut_short_when_the_command_ends_still_reaches_the_live_output() {
    let scratch = Scratch::new();

    let (_run, pieces) = run_watched("printf 'a\\342\\230'", scratch.path()).await;

    let text: String = pieces.iter().map(|piece| piece.text.as_str()).collect();
    assert_eq!(text, "a\u{fffd}");
}
