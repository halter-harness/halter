//! What the sandbox tests share: a scratch workspace with a hidden key beside it, and ways to
//! run a command with and without the sandbox.

use std::ffi::OsString;
use std::fs;
use std::future::{Future, pending, poll_fn};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use halter_core::clock::ManualClock;
#[cfg(target_os = "linux")]
use halter_core::sandbox::bubblewrap::Bubblewrap;
use halter_core::sandbox::file_rules::{FileRules, WorkspaceAccess};
#[cfg(target_os = "macos")]
use halter_core::sandbox::seatbelt::{Network, Seatbelt};
use halter_core::sandbox::startup_check::{LoopbackPorts, StartupCheckError, check_sandbox};
use halter_core::tool::live_output::LiveOutput;
use halter_core::tool::output_file::{OutputFolder, OutputLimits};
use halter_core::tool::shell::{Ending, Shell, ShellRun, TimeLimit};
use tokio::time::{Instant, sleep};

use crate::new_folder::new_folder;
use crate::scratch_folder::scratch_folder;

pub(crate) const LIMIT_DURATION: Duration = Duration::from_secs(120);
pub(crate) const LIMIT: TimeLimit = TimeLimit::Command(LIMIT_DURATION);

/// The made-up secret in the hidden folder.
pub(crate) const SECRET: &str = "made-up-key-for-a-test";

/// A workspace, a temporary folder and a home folder with a hidden key in it, removed when the
/// test ends.
pub(crate) struct Scratch(PathBuf);

/// Makes the shell script `script` a program at `at`.
///
/// Another process writes it. A child that a test beside this one starts can hold a copy of a
/// file this process is writing, and the system starts no program that is open for writing.
pub(crate) fn write_program(at: &Path, script: &str) {
    let written = std::process::Command::new("sh")
        .args(["-c", r#"printf '%s' "$2" > "$1" && chmod 755 "$1""#, "sh"])
        .arg(at)
        .arg(script)
        .status();
    assert!(written.expect("sh starts").success());
}

/// A program that knows none of halter's modes, and says so with the mode's name.
pub(crate) fn program_without_modes(scratch: &Scratch) -> PathBuf {
    let program = scratch.path("outside/no-modes");
    write_program(&program, "#!/bin/sh\necho \"no mode $1\" >&2\nexit 1\n");
    program
}

impl Scratch {
    pub(crate) fn new() -> Scratch {
        Scratch::at(scratch_folder)
    }

    /// One with a short path wherever Halter is built. A socket's path has little more than 100
    /// bytes, and a socket in Halter's home folder needs some of them.
    #[cfg(target_os = "linux")]
    pub(crate) fn for_a_socket() -> Scratch {
        Scratch::at(|name| Path::new("/var/tmp").join(name))
    }

    /// One where `place` puts its name.
    fn at(place: fn(&str) -> PathBuf) -> Scratch {
        let root = new_folder("halter-sandbox-test", place);
        let root = root.expect("the temporary folder is writable");
        for folder in ["work/.git/hooks", "temp", "home/.ssh", "session", "outside"] {
            fs::create_dir_all(root.join(folder)).expect("the temporary folder is writable");
        }
        fs::write(root.join("home/.ssh/id_test"), SECRET).expect("the scratch folder is writable");
        // Else the folder that Halter is built in counts as the project's repository, and a snapshot
        // changes with each commit made there.
        fs::write(root.join("work/.git/HEAD"), "ref: refs/heads/main\n")
            .expect("the scratch folder is writable");
        // The sandbox maps root to another user, who must still be able to use the folders.
        for folder in ["", "work", "work/.git", "temp", "outside"] {
            fs::set_permissions(root.join(folder), fs::Permissions::from_mode(0o777))
                .expect("the test owns the folder");
        }
        Scratch(root)
    }

    /// The folder that another process of the test made.
    pub(crate) fn of_another_process(root: PathBuf) -> Scratch {
        Scratch(root)
    }

    pub(crate) fn path(&self, inside: &str) -> PathBuf {
        self.0.join(inside)
    }

    pub(crate) fn rules(&self) -> FileRules {
        FileRules {
            pages: None,
            workspace: self.path("work"),
            workspace_access: WorkspaceAccess::Writable,
            temp: self.path("temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: vec![self.path("work/.git/hooks"), self.path("work/.git/config")],
            hidden: vec![self.path("home/.ssh")],
        }
    }

    /// The scratch rules with the Git paths that point Git at other settings protected too.
    pub(crate) fn rules_with_git_pointers(&self) -> FileRules {
        let mut rules = self.rules();
        for path in [".git/commondir", ".git/modules", ".git/worktrees"] {
            rules.protected.push(self.path("work").join(path));
        }
        rules
    }

    pub(crate) fn sandboxed(&self) -> Shell {
        self.sandboxed_with(&self.rules())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn sandboxed_with(&self, rules: &FileRules) -> Shell {
        let bubblewrap = Bubblewrap::new(
            PathBuf::from("bwrap"),
            PathBuf::from(env!("CARGO_BIN_EXE_halter")),
            rules,
        );
        Shell::in_bubblewrap(bubblewrap, environment(), self.outputs())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn sandboxed_with(&self, rules: &FileRules) -> Shell {
        self.sandboxed_with_network(rules, Network::NONE)
    }

    /// A shell whose commands may reach what `network` opens.
    #[cfg(target_os = "macos")]
    pub(crate) fn sandboxed_with_network(&self, rules: &FileRules, network: Network) -> Shell {
        let seatbelt = Seatbelt::new(rules, Path::new(env!("CARGO_BIN_EXE_halter")), network);
        Shell::in_seatbelt(
            rules.workspace.clone(),
            seatbelt,
            environment(),
            self.outputs(),
        )
    }

    pub(crate) fn unsandboxed(&self) -> Shell {
        Shell::new(self.path("work"), Vec::new(), self.outputs())
    }

    pub(crate) fn outputs(&self) -> OutputFolder {
        OutputFolder::new(&self.path("session"), OutputLimits::DEFAULT)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A command that tries to put a link to another folder in the place of `name`: made there, and
/// made in the workspace and moved.
pub(crate) fn swap_for_a_link(scratch: &Scratch, name: &str) -> String {
    format!(
        "mv '{folder}' aside; ln -s '{outside}' '{folder}'; \
         ln -s '{outside}' made; mv made '{folder}'; echo swap ended",
        folder = scratch.path(name).display(),
        outside = scratch.path("outside").display(),
    )
}

/// The short environment the tests give a sandbox.
pub(crate) fn environment() -> Vec<(OsString, OsString)> {
    ["PATH", "HOME"]
        .into_iter()
        .filter_map(|name| Some((name.into(), std::env::var_os(name)?)))
        .collect()
}

pub(crate) fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

pub(crate) fn unwatched() -> LiveOutput {
    LiveOutput::channel(1).0
}

/// Lets programs hear Ctrl-C, as Halter does, also when the tests run in the background of a script, where
/// the signal is ignored from the start.
pub(crate) fn lets_programs_hear_ctrl_c() {
    use tokio::signal::unix::{SignalKind, signal};
    // Once caught it stays so, and a program that starts has it as a plain one again.
    drop(signal(SignalKind::interrupt()).expect("the signal can be caught"));
}

/// Fails the test instead of hanging it. Real time is only the bound; no result depends on it.
pub(crate) async fn within_3_seconds<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .expect("the command should finish within 3 seconds")
}

/// Fails the test when nothing comes for `work` in 3 seconds. A slow machine takes longer than that
/// for a whole session, whose commands start many programs.
///
/// It can't end work that looks again and again. That needs [`within_3_seconds`].
pub(crate) async fn while_it_goes_on<T>(work: impl Future<Output = T>) -> T {
    let limit = Duration::from_secs(3);
    let mut work = pin!(work);
    let mut limit_passes = pin!(sleep(limit));
    let test = poll_fn(|context| Poll::Ready(context.waker().clone())).await;
    let news = Arc::new(News {
        // The work has to begin.
        has_come: AtomicBool::new(true),
        test,
    });
    let waker = Waker::from(Arc::clone(&news));
    poll_fn(|context| {
        // Both can be there at once after something held the test's only thread, and then the news
        // counts.
        if news.has_come.swap(false, Ordering::Relaxed) {
            if let Poll::Ready(done) = work.as_mut().poll(&mut Context::from_waker(&waker)) {
                return Poll::Ready(done);
            }
            limit_passes.as_mut().reset(Instant::now() + limit);
        }
        let passed = limit_passes.as_mut().poll(context);
        passed.map(|()| panic!("nothing happened for 3 seconds"))
    })
    .await
}

/// Whether something has come that some work waits for.
struct News {
    has_come: AtomicBool,
    test: Waker,
}

impl Wake for News {
    fn wake(self: Arc<Self>) {
        self.has_come.store(true, Ordering::Relaxed);
        self.test.wake_by_ref();
    }
}

pub(crate) async fn run(shell: &mut Shell, command: &str) -> ShellRun {
    within_3_seconds(shell.run(command, 1, LIMIT, &clock(), pending(), unwatched())).await
}

/// A command that says "shown" for each way macOS has to tell what the process numbered `process`
/// started with, its arguments and its environment, when `text` is in there.
#[cfg(target_os = "macos")]
pub(crate) fn look_for_in_the_start_of(text: &str, process: &str) -> String {
    // System call 202 is sysctl, and 38 and 49 are its two numbers for this. The system's own perl
    // can make system calls, and one from Homebrew can't.
    format!(
        r#"/usr/bin/perl -e 'for my $number (38, 49) {{ my $said = "\0" x 1048576; my $size = pack("Q", 1048576); my $asked = pack("i3", 1, $number, $ARGV[1]); my $failed = syscall(202, $asked, 3, $said, $size, 0, 0); print "shown\n" if !$failed && index($said, $ARGV[0]) >= 0 }}' {text} {process}"#
    )
}

/// Runs `command` without and then with the sandbox, and returns both outputs. The command
/// must succeed without the sandbox, so the check means something.
pub(crate) async fn without_and_with(scratch: &Scratch, command: &str) -> ShellRun {
    let plain = run(&mut scratch.unsandboxed(), command).await;
    assert_eq!(
        plain.ending,
        Ending::Exited(0),
        "without the sandbox: {}",
        plain.output
    );
    run(&mut scratch.sandboxed(), command).await
}

pub(crate) fn exit_code(run: &ShellRun) -> i32 {
    match run.ending {
        Ending::Exited(code) => code,
        ref other => panic!(
            "the command did not exit on its own: {other:?}, {}",
            run.output
        ),
    }
}

/// Runs the start-up check in `shell`, with the scratch home standing for Halter's home.
pub(crate) async fn check(
    scratch: &Scratch,
    shell: Shell,
    rules: &FileRules,
) -> Result<(), StartupCheckError> {
    check_with_loopback(scratch, shell, rules, LoopbackPorts::Closed).await
}

/// Runs the start-up check for a shell whose local ports are as `loopback` says.
pub(crate) async fn check_with_loopback(
    scratch: &Scratch,
    mut shell: Shell,
    rules: &FileRules,
    loopback: LoopbackPorts,
) -> Result<(), StartupCheckError> {
    let home = scratch.path("home");
    let clock = clock();
    within_3_seconds(check_sandbox(&mut shell, rules, &home, loopback, &clock)).await
}

/// Runs a command that writes to a named pipe once ready, then lets the test clock run.
pub(crate) async fn run_letting_time_pass(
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

#[tokio::test(start_paused = true)]
async fn work_with_something_new_every_2_seconds_may_take_long() {
    let work = async {
        for _ in 0..3 {
            sleep(Duration::from_secs(2)).await;
        }
        "done"
    };
    assert_eq!(while_it_goes_on(work).await, "done");
}

#[tokio::test(start_paused = true)]
#[should_panic(expected = "nothing happened for 3 seconds")]
async fn work_that_stands_still_fails_its_test() {
    let work = async {
        sleep(Duration::from_secs(2)).await;
        pending::<()>().await;
    };
    while_it_goes_on(work).await;
}

#[tokio::test(start_paused = true)]
async fn news_that_comes_as_the_time_is_up_counts() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        // The clock moves and the news is sent before the test gets its turn.
        let sends = async { sender.send("first").expect("the test waits for it") };
        tokio::join!(tokio::time::advance(Duration::from_secs(4)), sends);
        sleep(Duration::from_secs(2)).await;
        sender.send("second").expect("the test waits for it");
    });
    let work = async { [receiver.recv().await, receiver.recv().await] };
    assert_eq!(
        while_it_goes_on(work).await,
        [Some("first"), Some("second")]
    );
}
