//! What the sandbox of a job lets it do, and what closes under it while it runs beside the user.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::network_use::HostRefusal;
use halter_core::sandbox::session_sandbox::JobShellPorts;
use halter_core::tool::live_output::LiveOutput;
use halter_core::tool::shell::{Ending, Shell, ShellRun};
use tokio::sync::{Mutex, oneshot};

use crate::server::{NOT_WRITTEN, Place};
use crate::support::{LIMIT, clock, exit_code, run, within_3_seconds};

mod background;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
pub(crate) mod pause;

/// How long Halter waits between two looks at what a job's sandbox closes.
const LOOK_PAUSE: Duration = Duration::from_secs(1);

/// Held by each test whose jobs start processes without end, so that one of them runs at a time.
/// Together they slow each other down until a pause or an end takes longer than it may.
static ENDLESS_STARTS: Mutex<()> = Mutex::const_new(());

/// The shell of the job with the number 1.
fn job_shell(place: &Place) -> Shell {
    numbered_job_shell(place, 1)
}

fn numbered_job_shell(place: &Place, job: u32) -> Shell {
    job_shell_beside(place, job, &[])
}

/// The shell of a job that can't write the `repositories`.
fn job_shell_beside(place: &Place, job: u32, repositories: &[PathBuf]) -> Shell {
    let search_path = std::env::var_os("PATH").expect("the tests have a PATH");
    place
        .session(&search_path)
        .job_shell(
            job,
            JobShellPorts::default(),
            repositories,
            place.paths.workspace.clone(),
            place.scratch.outputs(),
        )
        .expect("the job's proxy starts")
}

/// A named pipe in the workspace, at which the job waits until the test writes to it.
struct Gate(PathBuf);

impl Gate {
    /// What the job runs to say that it is up and then to wait.
    const WAIT: &str = "echo ready; read -r _ < gate";

    fn new(place: &Place) -> Gate {
        let gate = place.path("work/gate");
        let made = std::process::Command::new("mkfifo").arg(&gate).status();
        assert!(made.expect("mkfifo is installed").success());
        Gate(gate)
    }

    /// Lets the job go on. The pipe is open for reading and writing at once, which never waits,
    /// and stays open, since a reader can miss a writer that is gone at once.
    fn open(&self) -> fs::File {
        let mut options = fs::OpenOptions::new();
        let mut gate = options
            .read(true)
            .write(true)
            .open(&self.0)
            .expect("the named pipe is there");
        std::io::Write::write_all(&mut gate, b"\n").expect("the pipe has room");
        gate
    }
}

/// Runs `command` as a job and does `work` once it has printed `ready`. The job is stopped after
/// `work`, unless it is to end `by_itself`.
async fn job_and_work<T>(
    shell: &mut Shell,
    command: &str,
    by_itself: bool,
    work: impl AsyncFnOnce(&ManualClock) -> T,
) -> (ShellRun, T) {
    let clock = clock();
    let (live, mut pieces) = LiveOutput::channel(64);
    let (stop, stopped) = oneshot::channel::<()>();
    let cancel = async {
        stopped.await.expect("the test holds the other end");
    };
    let job = shell.run(command, 1, LIMIT, &clock, cancel, live);
    let working = async {
        let mut printed = String::new();
        while !printed.contains("ready\n") {
            let piece = pieces.recv().await;
            printed.push_str(&piece.expect("the job says that it is ready").text);
        }
        let done = work(&clock).await;
        if by_itself {
            return (done, Some(stop));
        }
        // It fails when the job has ended already.
        let _ = stop.send(());
        (done, None)
    };
    let (run, (done, _stop)) = within_3_seconds(async { tokio::join!(job, working) }).await;
    (run, done)
}

/// Runs `command` as a job, does `work` once it has printed `ready`, and then stops it.
async fn beside<T>(
    shell: &mut Shell,
    command: &str,
    work: impl AsyncFnOnce(&ManualClock) -> T,
) -> (ShellRun, T) {
    job_and_work(shell, command, false, work).await
}

/// As `beside`, for a job that ends by itself after `work`, or that Halter stops.
async fn to_its_end(
    shell: &mut Shell,
    command: &str,
    work: impl AsyncFnOnce(&ManualClock),
) -> ShellRun {
    job_and_work(shell, command, true, work).await.0
}

/// Puts a new file with `text` in the place of the one at `path`, as many editors save.
fn save_as_new(path: &std::path::Path, text: &str) {
    let new = path.with_extension("new");
    fs::write(&new, text).expect("the scratch folder is writable");
    fs::rename(&new, path).expect("both lie in one folder");
}

#[tokio::test]
async fn a_job_writes_the_workspace_and_no_part_of_git_s_folder() {
    let place = Place::new();
    fs::write(place.path("work/.git/config"), "[core]\n").unwrap();
    let gate = Gate::new(&place);
    let mut shell = job_shell(&place);
    let command = format!(
        "{}; echo made > new.txt; git status --short new.txt; \
         for file in config index refs/new; do echo x >> .git/$file; done 2>&1; mv .git was 2>&1",
        Gate::WAIT
    );

    let config = place.path("work/.git/config");
    let mut opened = None;
    let run = to_its_end(&mut shell, &command, async |_| {
        save_as_new(&config, "[core]\n\tbare = false\n");
        opened = Some(gate.open());
    })
    .await;

    assert!(run.output.contains("?? new.txt"), "{}", run.output);
    let refused = run.output.matches(NOT_WRITTEN).count();
    assert!(refused >= 3, "{}", run.output);
    assert!(place.path("work/.git/HEAD").exists(), "{}", run.output);
    assert_eq!(
        fs::read_to_string(config).unwrap(),
        "[core]\n\tbare = false\n"
    );
}

#[tokio::test]
async fn git_s_folder_that_the_user_works_in_doesn_t_stop_the_job() {
    let place = Place::new();
    fs::write(place.path("work/.git/config"), "[core]\n").unwrap();
    let mut shell = job_shell(&place);
    let (run, ()) = beside(&mut shell, "echo ready; sleep 60", async |clock| {
        save_as_new(&place.path("work/.git/config"), "[user]\n");
        save_as_new(&place.path("work/.git/index"), "");
        for _ in 0..2 {
            clock.advance_through_sleep(LOOK_PAUSE).await;
        }
    })
    .await;
    assert_eq!(run.ending, Ending::Cancelled, "{}", run.output);
}

#[tokio::test]
async fn a_job_cannot_write_a_repository_that_is_closed_to_it_nor_put_another_in_its_place() {
    let place = Place::new();
    let git = place.path("work/libs/one/.git");
    fs::create_dir_all(&git).unwrap();
    fs::write(git.join("config"), "[core]\n").unwrap();
    let mut shell = job_shell_beside(&place, 1, std::slice::from_ref(&git));
    let command = "echo x > libs/one/file; cd libs/one; \
        { echo x >> .git/config; mkdir .git/hooks; mv .git was; mv ../one ../two; } 2>&1; \
        mv ../../libs ../../other 2>&1; git -C ../.. status --short";
    let run = run(&mut shell, command).await;
    assert_eq!(fs::read_to_string(git.join("config")).unwrap(), "[core]\n");
    assert_eq!(fs::read_dir(&git).unwrap().count(), 1, "{}", run.output);
    assert!(place.path("work/libs/one/file").exists(), "{}", run.output);
}

#[tokio::test]
async fn a_closed_repository_that_the_user_removes_doesn_t_stop_the_job() {
    let place = Place::new();
    let git = place.path("work/lib/.git");
    fs::create_dir_all(&git).unwrap();
    // The project's own is closed as for each job, also when it is named.
    let closed = [place.path("work/.git"), git.clone()];
    let mut shell = job_shell_beside(&place, 1, &closed);
    let (run, ()) = beside(&mut shell, "echo ready; sleep 60", async |clock| {
        fs::remove_dir_all(place.path("work/lib")).unwrap();
        clock.advance_through_sleep(LOOK_PAUSE).await;
        fs::create_dir_all(&git).unwrap();
        clock.advance_through_sleep(LOOK_PAUSE).await;
    })
    .await;
    assert_eq!(run.ending, Ending::Cancelled, "{}", run.output);
    let left = fs::read_dir(place.path("work/lib")).unwrap().count();
    assert_eq!(left, 1);
}

/// Runs Git in the workspace as the user does, outside every sandbox. Returns whether it worked and
/// what it said.
fn git_of_the_user(place: &Place, arguments: &[&str]) -> (bool, String) {
    let output = std::process::Command::new("git")
        .args(arguments)
        .current_dir(place.path("work"))
        .env("HOME", place.path("home"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", place.path(""))
        .output()
        .expect("git is installed");
    let said = [output.stdout, output.stderr].concat();
    (
        output.status.success(),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

#[tokio::test]
async fn a_job_in_a_folder_with_no_repository_can_t_make_one_and_the_user_can() {
    let place = Place::new();
    fs::remove_dir_all(place.path("work/.git")).unwrap();
    // The settings would have Git run a program of the job's.
    let command = format!(
        "mkdir objects refs; echo 'ref: refs/heads/main' > HEAD; mkdir -p .git/objects; \
         printf '[core]\\n\\tworktree = .\\n\\tfsmonitor = \"touch ran\"\\n' > config; {}",
        "echo ready; sleep 60"
    );
    let mut shell = job_shell(&place);
    let (run, (before, command_beside, made, after)) =
        beside(&mut shell, &command, async |clock| {
            let before = git_of_the_user(&place, &["status"]);
            let mut other = place.scratch.sandboxed();
            let command_beside = Box::pin(run(&mut other, "echo beside")).await;
            let made = git_of_the_user(&place, &["init", "-q"]);
            let after = git_of_the_user(&place, &["status", "--short"]);
            clock.advance_through_sleep(LOOK_PAUSE).await;
            clock.advance_through_sleep(LOOK_PAUSE).await;
            (before, command_beside, made, after)
        })
        .await;

    assert!(before.1.contains("not a git repository"), "{}", before.1);
    assert_eq!(exit_code(&command_beside), 0, "{}", command_beside.output);
    assert!(made.0 && after.0, "{} {}", made.1, after.1);
    assert!(after.1.contains("?? config"), "{}", after.1);
    assert_eq!(run.ending, Ending::Cancelled, "{}", run.output);
    assert!(!place.path("work/ran").exists());
    assert!(!place.path("work/HEAD").exists());
    assert!(place.path("work/.git/config").exists());
}

#[tokio::test]
async fn a_job_in_a_folder_with_no_repository_leaves_none() {
    let place = Place::new();
    fs::remove_dir_all(place.path("work/.git")).unwrap();
    let run = run(&mut job_shell(&place), "ls -A").await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(!place.path("work/.git").exists());
    assert!(!place.path("work/HEAD").exists());
}

#[tokio::test]
async fn what_a_job_asks_its_proxy_for_is_counted_for_the_job_alone() {
    let place = Place::new();
    let search_path = std::env::var_os("PATH").unwrap();
    let session = place.session(&search_path);
    let shell = |number| {
        session
            .job_shell(
                number,
                JobShellPorts::default(),
                &[],
                place.path("work"),
                place.scratch.outputs(),
            )
            .unwrap()
    };
    let [mut first, mut second] = [1, 2].map(shell);
    let ask = "curl -sS -m 2 https://uploads.example/ 2>&1; echo asked";

    let (asked, quiet) = tokio::join!(run(&mut first, ask), run(&mut second, "true"));

    let told = asked.output.split("\nasked\n").nth(1);
    assert!(
        told.is_some_and(|line| line.contains("uploads.example") && !line.starts_with('\n')),
        "{}",
        asked.output
    );
    let network = asked.network.expect("the job asked for a host");
    assert_eq!(network.refused.len(), 1);
    assert_eq!(network.refused[0].host, "uploads.example");
    assert_eq!(network.refused[0].reason, HostRefusal::NotAllowed);
    assert_eq!(quiet.network, None);
}

#[tokio::test]
async fn a_job_leaves_nothing_behind() {
    let place = Place::new();
    let beside_temp = place.paths.temp.parent().unwrap().to_owned();
    let mut shell = job_shell(&place);
    let run = run(&mut shell, "echo $HALTER_OUTPUTS > \"$TMPDIR/made\"; pwd").await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    let workspace = place.path("work").display().to_string();
    assert!(run.output.contains(&workspace), "{}", run.output);
    drop(shell);

    assert!(!place.path("work/.halter").exists());
    let left: Vec<_> = fs::read_dir(beside_temp)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["s1"]);
}
