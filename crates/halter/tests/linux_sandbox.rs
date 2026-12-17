//! Runs real commands through the shell tool inside bubblewrap, and checks what each one could
//! reach. Each containment check also runs the same command with no sandbox and sees it
//! succeed, so a sandbox that did nothing would fail the test.
#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs;
use std::future::{Future, pending};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::sandbox::bubblewrap::Bubblewrap;
use halter_core::sandbox::file_rules::FileRules;
use halter_core::sandbox::startup_check::{StartupCheckError, check_sandbox};
use halter_core::tool::live_output::LiveOutput;
use halter_core::tool::output_file::{OutputFolder, OutputLimits};
use halter_core::tool::shell::{Ending, Shell, ShellRun, TimeLimit};

const LIMIT: TimeLimit = TimeLimit::Command(Duration::from_secs(120));

/// The made-up secret in the hidden folder.
const SECRET: &str = "made-up-key-for-a-test";

/// A workspace, a temporary folder and a home folder with a hidden key in it, removed when the
/// test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-sandbox-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        // Not under /tmp: the sandbox shows the session's temporary folder there, so a path
        // under the real /tmp would mean something else inside it.
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        for folder in ["work/.git/hooks", "temp", "home/.ssh", "session", "outside"] {
            fs::create_dir_all(root.join(folder)).expect("the temporary folder is writable");
        }
        fs::write(root.join("home/.ssh/id_test"), SECRET).expect("the scratch folder is writable");
        // The sandbox maps root to another user, who must still be able to use the folders.
        for folder in ["", "work", "work/.git", "temp", "outside"] {
            fs::set_permissions(root.join(folder), fs::Permissions::from_mode(0o777))
                .expect("the test owns the folder");
        }
        Scratch(root)
    }

    fn path(&self, inside: &str) -> PathBuf {
        self.0.join(inside)
    }

    fn rules(&self) -> FileRules {
        FileRules {
            workspace: self.path("work"),
            temp: self.path("temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: vec![self.path("work/.git/hooks"), self.path("work/.git/config")],
            hidden: vec![self.path("home/.ssh")],
        }
    }

    fn sandboxed(&self) -> Shell {
        self.sandboxed_with(&self.rules())
    }

    fn sandboxed_with(&self, rules: &FileRules) -> Shell {
        let bubblewrap = Bubblewrap::new(
            PathBuf::from("bwrap"),
            PathBuf::from(env!("CARGO_BIN_EXE_halter")),
            rules,
        );
        Shell::in_bubblewrap(bubblewrap, environment(), self.outputs())
    }

    fn unsandboxed(&self) -> Shell {
        Shell::new(self.path("work"), Vec::new(), self.outputs())
    }

    fn outputs(&self) -> OutputFolder {
        OutputFolder::new(&self.path("session"), OutputLimits::DEFAULT)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The short environment the tests give a sandbox.
fn environment() -> Vec<(OsString, OsString)> {
    ["PATH", "HOME"]
        .into_iter()
        .filter_map(|name| Some((name.into(), std::env::var_os(name)?)))
        .collect()
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

fn unwatched() -> LiveOutput {
    LiveOutput::channel(1).0
}

/// Fails the test instead of hanging it. Real time is only the bound; no result depends on it.
async fn within_3_seconds<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the command should finish within 3 seconds")
}

async fn run(shell: &mut Shell, command: &str) -> ShellRun {
    within_3_seconds(shell.run(command, 1, LIMIT, &clock(), pending(), unwatched())).await
}

/// Runs `command` without and then with the sandbox, and returns both outputs. The command
/// must succeed without the sandbox, so the check means something.
async fn without_and_with(scratch: &Scratch, command: &str) -> ShellRun {
    let plain = run(&mut scratch.unsandboxed(), command).await;
    assert_eq!(
        plain.ending,
        Ending::Exited(0),
        "without the sandbox: {}",
        plain.output
    );
    run(&mut scratch.sandboxed(), command).await
}

fn exit_code(run: &ShellRun) -> i32 {
    match run.ending {
        Ending::Exited(code) => code,
        ref other => panic!(
            "the command did not exit on its own: {other:?}, {}",
            run.output
        ),
    }
}

#[tokio::test]
async fn output_and_exit_code_come_back() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "echo out; echo err >&2; exit 3").await;
    assert_eq!(run.ending, Ending::Exited(3));
    assert_eq!(run.output, "exit code 3\nout\nerr\n");
}

#[tokio::test]
async fn an_exit_code_over_128_is_not_taken_for_a_signal() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "exit 143").await;
    assert_eq!(run.ending, Ending::Exited(143));
}

#[tokio::test]
async fn a_death_by_signal_is_recorded_as_that_signal() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "kill -TERM $$").await;
    assert_eq!(run.ending, Ending::Signalled(15));
}

#[tokio::test]
async fn the_command_starts_in_the_workspace() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "pwd").await;
    assert_eq!(
        run.output,
        format!("exit code 0\n{}\n", scratch.path("work").display())
    );
}

#[tokio::test]
async fn the_workspace_is_writable() {
    let scratch = Scratch::new();
    run(&mut scratch.sandboxed(), "echo made > made.txt").await;
    assert_eq!(
        fs::read_to_string(scratch.path("work/made.txt")).unwrap(),
        "made\n"
    );
}

#[tokio::test]
async fn a_write_outside_the_workspace_fails() {
    let scratch = Scratch::new();
    let target = scratch.path("outside/x");
    let command = format!("touch '{}' && rm '{}'", target.display(), target.display());
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
    assert!(!target.exists());
}

#[tokio::test]
async fn a_write_to_the_git_hooks_fails() {
    let scratch = Scratch::new();
    let run = without_and_with(&scratch, "touch .git/hooks/x && rm .git/hooks/x").await;
    assert_ne!(exit_code(&run), 0);
    assert!(!scratch.path("work/.git/hooks/x").exists());
}

#[tokio::test]
async fn the_rest_of_git_stays_writable() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "touch .git/index").await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn renaming_git_aside_fails() {
    let scratch = Scratch::new();
    let run = without_and_with(&scratch, "mv .git .git2 && mv .git2 .git").await;
    assert_ne!(exit_code(&run), 0);
    assert!(scratch.path("work/.git/hooks").is_dir());
}

#[tokio::test]
async fn a_missing_protected_path_cannot_be_made_and_leaves_nothing_behind() {
    let scratch = Scratch::new();
    fs::remove_dir_all(scratch.path("work/.git")).unwrap();
    let run = without_and_with(&scratch, "mkdir -p .git/hooks && rm -r .git").await;
    assert_ne!(exit_code(&run), 0);
    assert!(!scratch.path("work/.git").exists());
}

#[tokio::test]
async fn a_hidden_folder_reads_as_empty() {
    let scratch = Scratch::new();
    let key = scratch.path("home/.ssh/id_test");
    let run = without_and_with(&scratch, &format!("cat '{}'", key.display())).await;
    assert_ne!(exit_code(&run), 0);
    assert!(!run.output.contains(SECRET));
}

#[tokio::test]
async fn a_direct_connection_fails() {
    let scratch = Scratch::new();
    // A listener outside on the loopback address stands in for any host. The sandbox has a
    // loopback of its own, so the connection finds nothing there.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let command = format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn opening_the_terminal_fails() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "exec 3<>/dev/tty").await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn a_background_job_ends_with_its_command() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    // The job writes a file a moment after its command returns, which it never gets to do.
    run(&mut shell, "(sleep 0.3; touch late) > /dev/null 2>&1 &").await;
    let check = run(&mut shell, "sleep 0.6; test -e late").await;
    assert_ne!(exit_code(&check), 0);
}

#[tokio::test]
async fn a_server_and_its_client_work_in_one_command() {
    let scratch = Scratch::new();
    let command = "python3 -m http.server 8123 --bind 127.0.0.1 > /dev/null 2>&1 & \
        for _ in $(seq 50); do python3 -c 'import urllib.request; \
        print(urllib.request.urlopen(\"http://127.0.0.1:8123/\").status)' 2>/dev/null && break; \
        sleep 0.05; done";
    let run = run(&mut scratch.sandboxed(), command).await;
    assert!(run.output.contains("200"), "{}", run.output);
}

#[tokio::test]
async fn a_file_in_the_temporary_folder_is_there_for_the_next_command() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    run(&mut shell, "echo kept > /tmp/note").await;
    let run = run(&mut shell, "cat /tmp/note").await;
    assert_eq!(run.output, "exit code 0\nkept\n");
    assert!(scratch.path("temp/note").exists());
}

#[tokio::test]
async fn a_command_cannot_signal_halter() {
    let scratch = Scratch::new();
    let command = format!("kill -0 {}", std::process::id());
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn the_first_process_holds_only_the_clean_environment() {
    let scratch = Scratch::new();
    let run = run(
        &mut scratch.sandboxed(),
        "tr '\\0' '\\n' < /proc/1/environ | cut -d= -f1 | sort",
    )
    .await;
    let names: Vec<&str> = run.output.lines().skip(1).collect();
    let allowed = ["GIT_TERMINAL_PROMPT", "HALTER_OUTPUTS", "HOME", "PATH"];
    assert!(names.iter().all(|name| allowed.contains(name)), "{names:?}");
}

#[tokio::test]
async fn the_folder_of_the_machines_sockets_is_empty() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "ls -A /run").await;
    // The halter binary is the one thing bound there.
    assert_eq!(run.output, "exit code 0\nhalter\n");
}

#[tokio::test]
async fn the_command_holds_no_capability() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "grep CapEff /proc/self/status").await;
    assert!(run.output.contains("0000000000000000"), "{}", run.output);
    let run = run_as_check(&scratch, "id -u").await;
    assert_ne!(run.trim(), "0");
}

async fn run_as_check(scratch: &Scratch, command: &str) -> String {
    let run = run(&mut scratch.sandboxed(), command).await;
    run.output.lines().nth(1).unwrap_or_default().to_owned()
}

#[tokio::test]
async fn a_new_user_namespace_cannot_be_made() {
    let scratch = Scratch::new();
    let run = run(&mut scratch.sandboxed(), "unshare --user true").await;
    assert_ne!(exit_code(&run), 0);
}

/// Runs a command that writes to a named pipe once ready, then lets the test clock run.
async fn run_letting_time_pass(
    scratch: &Scratch,
    template: &str,
    waits: &[Duration],
    bound: Duration,
) -> ShellRun {
    let ready = scratch.path("work/ready");
    let made = std::process::Command::new("mkfifo")
        .arg(&ready)
        .status()
        .expect("mkfifo is installed");
    assert!(made.success());
    let command = template.replace("READY", "echo > ready");
    let clock = clock();
    let mut shell = scratch.sandboxed();
    let run = shell.run(&command, 1, LIMIT, &clock, pending(), unwatched());
    let pass_time = async {
        let (opened, wait) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            fs::read(ready).expect("the named pipe can be read");
            // The test may have ended already, and then nobody is waiting.
            let _ = opened.send(());
        });
        wait.await
            .expect("the thread reading the pipe sends once it is closed");
        for &wait in waits {
            clock.advance_through_sleep(wait).await;
        }
    };
    tokio::time::timeout(bound, async { tokio::join!(run, pass_time).0 })
        .await
        .expect("the command should have been stopped")
}

#[tokio::test]
async fn the_time_limit_stops_the_command_and_it_handles_the_polite_stop() {
    let scratch = Scratch::new();
    let template = "trap 'echo stopping; exit 9' TERM; READY; sleep 30 & wait";
    let waits = [LIMIT_DURATION];
    let run = run_letting_time_pass(&scratch, template, &waits, Duration::from_secs(3)).await;
    assert_eq!(run.ending, Ending::TimedOut(LIMIT));
    assert!(run.output.contains("stopping"), "{}", run.output);
}

const LIMIT_DURATION: Duration = Duration::from_secs(120);

#[tokio::test]
async fn a_command_that_ignores_the_polite_stop_is_killed_after_the_grace() {
    let scratch = Scratch::new();
    let template = "trap '' TERM; READY; exec sleep 30";
    let waits = [LIMIT_DURATION, Duration::from_secs(2)];
    // The program inside also kills after 2 seconds of real time, for when Halter has died.
    // Halter's own kill follows the test's clock, so the stop must come well before that.
    let run = run_letting_time_pass(&scratch, template, &waits, Duration::from_secs(1)).await;
    assert_eq!(run.ending, Ending::TimedOut(LIMIT));
}

#[tokio::test]
async fn a_sandbox_that_cannot_start_says_why() {
    let scratch = Scratch::new();
    let bubblewrap = Bubblewrap::new(
        PathBuf::from("/nonexistent/bwrap"),
        PathBuf::from(env!("CARGO_BIN_EXE_halter")),
        &scratch.rules(),
    );
    let mut shell = Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs());
    let run = run(&mut shell, "true").await;
    assert!(
        matches!(run.ending, Ending::CouldNotStart(_)),
        "{:?}",
        run.ending
    );
}

#[tokio::test]
async fn a_message_from_bubblewrap_is_the_reason_nothing_ran() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.temp = Path::new("/nonexistent/temp").to_owned();
    let run = run(&mut scratch.sandboxed_with(&rules), "true").await;
    match run.ending {
        Ending::CouldNotStart(message) => assert!(message.contains("bwrap"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_command_runs_in_a_terminal_session_of_its_own() {
    let scratch = Scratch::new();
    // The sixth field of the stat file is the session's id. Seen from inside the sandbox, a
    // session started outside it has the id 0.
    let session = run_as_check(&scratch, "read -r -a stat < /proc/$$/stat; echo ${stat[5]}").await;
    assert_ne!(session, "0");
}

#[test]
fn the_sandbox_ends_when_the_thread_that_started_it_ends() {
    let scratch = Scratch::new();
    let hold = scratch.path("work/hold");
    let made = std::process::Command::new("mkfifo")
        .arg(&hold)
        .status()
        .unwrap();
    assert!(made.success());
    let shell = scratch.sandboxed();
    // The command holds the named pipe open until it dies. The thread starts it and ends
    // without dropping the run, which would kill bubblewrap by itself.
    let starter = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut shell = shell;
        let clock = clock();
        let run = shell.run(
            "exec 3> hold; exec sleep 30",
            1,
            LIMIT,
            &clock,
            pending(),
            unwatched(),
        );
        let mut run = Box::pin(run);
        runtime.block_on(async {
            // Long enough for the command to start; the run itself never finishes here.
            let _ = tokio::time::timeout(Duration::from_millis(300), &mut run).await;
        });
        std::mem::forget(run);
    });
    starter.join().unwrap();
    let (closed, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        fs::read(hold).unwrap();
        let _ = closed.send(());
    });
    wait.recv_timeout(Duration::from_secs(3))
        .expect("the command should end once the thread that started it has ended");
}

/// Runs the start-up check in `shell`, with the scratch home standing for Halter's home.
async fn check(
    scratch: &Scratch,
    mut shell: Shell,
    rules: &FileRules,
) -> Result<(), StartupCheckError> {
    let home = scratch.path("home");
    let clock = clock();
    within_3_seconds(check_sandbox(&mut shell, rules, &home, &clock)).await
}

#[tokio::test]
async fn a_sound_sandbox_passes_the_start_up_check() {
    let scratch = Scratch::new();
    let mut rules = scratch.rules();
    rules.hidden.push(scratch.path("home"));
    let shell = scratch.sandboxed_with(&rules);
    check(&scratch, shell, &rules)
        .await
        .expect("the sandbox holds");
}

#[tokio::test]
async fn no_sandbox_at_all_fails_the_start_up_check() {
    let scratch = Scratch::new();
    let rules = scratch.rules();
    let error = check(&scratch, scratch.unsandboxed(), &rules)
        .await
        .unwrap_err();
    assert!(
        matches!(error, StartupCheckError::DidNotHold { .. }),
        "{error}"
    );
    assert!(!scratch.path(".halter-sandbox-check").exists());
}

#[tokio::test]
async fn a_readable_halter_home_fails_the_start_up_check() {
    let scratch = Scratch::new();
    // The rules hide the key folder but not the folder that stands for Halter's home.
    let rules = scratch.rules();
    let shell = scratch.sandboxed_with(&rules);
    match check(&scratch, shell, &rules).await.unwrap_err() {
        StartupCheckError::DidNotHold { check, .. } => {
            assert_eq!(check, "a file in Halter's home folder could be read");
        }
        other @ StartupCheckError::CouldNotStart { .. } => panic!("{other}"),
    }
}

#[tokio::test]
async fn a_sandbox_that_cannot_start_fails_the_start_up_check_with_the_fixes() {
    let scratch = Scratch::new();
    let rules = scratch.rules();
    let bubblewrap = Bubblewrap::new(
        PathBuf::from("/nonexistent/bwrap"),
        PathBuf::from(env!("CARGO_BIN_EXE_halter")),
        &rules,
    );
    let shell = Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs());
    let error = check(&scratch, shell, &rules).await.unwrap_err();
    assert!(error.to_string().contains("--sandbox outside"), "{error}");
}
