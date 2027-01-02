//! A folder for one command test: the made-up dates repository as the workspace, a sessions
//! folder, a home folder and a profile, with a way to run the built binary against them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use halter_core::event::{EndReason, Entry, Line, ToolStatus};
use halter_core::record::Record;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use crate::new_folder::new_folder;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::scratch_folder::scratch_folder;

/// The made-up code under test: it returns a time span where a count of days is wanted.
pub(crate) const DATES: &str = "def days_between(start, end):\n    return end - start\n";

/// The made-up repository's one test, run with plain `python3` so no test runner is needed.
const TEST_DATES: &str = "\
import sys
sys.path.insert(0, 'src')
from datetime import date
from dates import days_between

assert days_between(date(2027, 1, 1), date(2027, 1, 11)) == 10, 'days_between must count days'
print('1 passed')
";

/// The command that runs the made-up repository's test.
pub(crate) const RUN_TEST: &str = "python3 tests/test_dates.py";

/// The made-up key the profile's variable holds.
pub(crate) const KEY: &str = "example-key-not-real";

/// What the user's settings for the screen hold. A title that the model writes takes a request of its
/// own, so only tests about these titles ask for them.
pub(crate) const TITLES_BY_HALTER: &str = "step_titles = \"file names\"\n";

/// The file with the one certificate that a started Halter finds as those its machine trusts.
const CERTIFICATES: &str = "certificates.pem";

pub(crate) struct Scratch(PathBuf);

/// The start of each scratch folder's name.
const NAME: &str = "halter-command-test";

/// Makes a scratch folder in memory-backed `/dev/shm` where it can, else in the
/// temporary folder.
///
/// Halter syncs every record line and every edit to disk, and a slow shared disk can make those
/// syncs alone take seconds. A sync to memory returns at once, so the tests time Halter rather
/// than the disk.
fn make_scratch_folder() -> PathBuf {
    new_folder(NAME, |name| Path::new("/dev/shm").join(name))
        .or_else(|_| new_folder(NAME, |name| std::env::temp_dir().join(name)))
        .unwrap()
}

impl Scratch {
    /// As [`Scratch::with_checkpoints`], but on the disk that the build is on. No sandbox shows a
    /// program that lies in `/dev/shm` or under the real `/tmp`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn on_disk(base_url: &str) -> Scratch {
        Scratch::filled(&new_folder(NAME, scratch_folder).unwrap(), base_url)
    }

    /// As [`Scratch::with_checkpoints`], but the user's policy switches checkpoints off. A run
    /// that takes them needs several times as long, so only tests about them have them.
    pub(crate) fn new(base_url: &str) -> Scratch {
        let scratch = Scratch::with_checkpoints(base_url);
        let policy = scratch.path().join("home/.halter/policy.toml");
        fs::write(policy, "[checkpoints]\nenabled = false\n").unwrap();
        scratch
    }

    /// Makes the folder, with a profile that points at `base_url`.
    pub(crate) fn with_checkpoints(base_url: &str) -> Scratch {
        Scratch::filled(&make_scratch_folder(), base_url)
    }

    /// Fills the new folder `path`.
    fn filled(path: &Path, base_url: &str) -> Scratch {
        fs::create_dir_all(path.join("workspace/src")).unwrap();
        fs::create_dir_all(path.join("workspace/tests")).unwrap();
        fs::create_dir_all(path.join("home/.halter")).unwrap();
        fs::write(path.join("home/.halter/ui.toml"), TITLES_BY_HALTER).unwrap();
        fs::write(path.join("workspace/src/dates.py"), DATES).unwrap();
        fs::write(path.join("workspace/tests/test_dates.py"), TEST_DATES).unwrap();
        let profile = format!(
            "schema_version = 1\n\
             [model]\n\
             provider = \"openai-compatible\"\n\
             id = \"example-model-1\"\n\
             base_url = \"{base_url}\"\n\
             api_key_env = \"EXAMPLE_API_KEY\"\n\
             [price_usd_per_million_tokens]\n\
             input = 0.5\noutput = 2.0\ncache_read = 0.05\ncache_write = 0.6\n"
        );
        fs::write(path.join("profile.toml"), profile).unwrap();
        let made = rcgen::generate_simple_self_signed(vec!["shop.example".to_owned()]).unwrap();
        fs::write(path.join(CERTIFICATES), made.cert.pem()).unwrap();
        Scratch(path.canonicalize().unwrap())
    }

    /// Gives the profile's model a turn cap.
    pub(crate) fn cap_turns_in_profile(&self, max_turns: u32) {
        let path = self.0.join("profile.toml");
        let profile = fs::read_to_string(&path).unwrap().replacen(
            "[model]\n",
            &format!("[model]\nmax_turns = {max_turns}\n"),
            1,
        );
        fs::write(&path, profile).unwrap();
    }

    /// Keeps the profile's sessions under 40,000 tokens.
    pub(crate) fn compact_early(&self) {
        let path = self.0.join("profile.toml");
        let profile = fs::read_to_string(&path).unwrap();
        let limit = "[compaction]\nlimit_tokens = 40000\n";
        fs::write(&path, format!("{profile}{limit}")).unwrap();
    }

    /// Switches clearing on in the profile, low enough that every turn after the second one
    /// clears the result before the newest: the model server reports requests of 1,000 tokens.
    #[cfg(feature = "crash-points")]
    pub(crate) fn clear_old_output(&self) {
        let path = self.0.join("profile.toml");
        let profile = fs::read_to_string(&path).unwrap().replacen(
            "[price_usd_per_million_tokens]",
            "window_tokens = 100000\n[price_usd_per_million_tokens]",
            1,
        );
        let context =
            "[context]\nclear_at_tokens = 1000\nkeep_results = 1\nclear_at_least_tokens = 1\n";
        fs::write(&path, format!("{profile}{context}")).unwrap();
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn workspace(&self) -> PathBuf {
        self.0.join("workspace")
    }

    pub(crate) fn sessions(&self) -> PathBuf {
        self.0.join("sessions")
    }

    /// The command for `halter <args>`, with a clean environment that holds only the key, a
    /// `PATH`, a home folder inside the scratch folder, no port of a model server, no Homebrew and
    /// the scratch folder's own file of trusted certificates.
    pub(crate) fn halter(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_halter"));
        command
            .args(args)
            .current_dir(self.workspace())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.0.join("home"))
            // So that no test asks a program of the user's own.
            .env("HALTER_MODEL_PORTS", "")
            .env("HALTER_BREW", "")
            // So that no test reads the certificates that the user's machine trusts.
            .env("SSL_CERT_FILE", self.0.join(CERTIFICATES))
            .env("EXAMPLE_API_KEY", KEY);
        command
    }

    /// `halter run` on this folder's profile and sessions folder, with `extra` flags after.
    pub(crate) fn run(&self, prompt: &str, extra: &[&str]) -> Command {
        let profile = self.0.join("profile.toml");
        let sessions = self.sessions();
        let mut args = vec![
            "run",
            prompt,
            "--profile",
            profile.to_str().unwrap(),
            "--session-dir",
            sessions.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        self.halter(&args)
    }

    /// Gives the record of the one session the format from before checkpoints.
    pub(crate) fn make_the_record_older(&self) {
        let record = self.sessions().join(self.session_id()).join("record.jsonl");
        let written = fs::read_to_string(&record).expect("the record reads");
        let older = written.replacen("\"schema_version\":3,", "\"schema_version\":2,", 1);
        assert_ne!(older, written);
        fs::write(&record, older).expect("the record is written");
    }

    /// The temporary folders that Halter made for sessions and has not removed.
    pub(crate) fn temporary_folders(&self) -> Vec<String> {
        let folders = fs::read_dir(self.path().join("home/.halter/temp"));
        let folders = folders.into_iter().flatten();
        let names = folders.map(|folder| folder.unwrap().file_name().into_string().unwrap());
        names.collect()
    }

    /// The only session's id.
    pub(crate) fn session_id(&self) -> String {
        let mut ids: Vec<String> = fs::read_dir(self.sessions())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(ids.len(), 1, "one session, got {ids:?}");
        ids.pop().unwrap()
    }

    /// The only session's record, as text.
    pub(crate) fn record(&self) -> String {
        fs::read_to_string(self.sessions().join(self.session_id()).join("record.jsonl")).unwrap()
    }

    /// `halter resume` on this folder's sessions folder, with `extra` arguments after the id.
    pub(crate) fn resume(&self, extra: &[&str]) -> Command {
        self.on_the_session("resume", extra)
    }

    /// `halter rewind`, in the same way.
    pub(crate) fn rewind(&self, extra: &[&str]) -> Command {
        self.on_the_session("rewind", extra)
    }

    /// `halter report`, in the same way.
    pub(crate) fn report(&self) -> Command {
        self.on_the_session("report", &[])
    }

    fn on_the_session(&self, mode: &str, extra: &[&str]) -> Command {
        let id = self.session_id();
        let sessions = self.sessions();
        let mut args = vec![
            mode,
            id.as_str(),
            "--session-dir",
            sessions.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        self.halter(&args)
    }

    /// The lines of the only session's record, read back the way a resume reads them, which
    /// refuses any line that does not fit the record's format.
    ///
    /// A resume takes the session's lock, so the record is read from a copy. The test process
    /// starts children from several threads at once, and a child keeps every lock the process
    /// held at that moment until it starts its program. A lock taken on the real session here
    /// could still be held by such a child when the next `halter` opens the session.
    pub(crate) fn lines(&self) -> Vec<Line> {
        let id = self.session_id();
        let copies = self.0.join("read-back");
        if copies.exists() {
            fs::remove_dir_all(&copies).unwrap();
        }
        fs::create_dir_all(copies.join(&id)).unwrap();
        fs::copy(
            self.sessions().join(&id).join("record.jsonl"),
            copies.join(&id).join("record.jsonl"),
        )
        .unwrap();
        Record::open(&copies, &id).unwrap().lines
    }

    /// Runs the made-up repository's own test.
    pub(crate) fn repository_test(&self) -> Output {
        Command::new("python3")
            .arg("tests/test_dates.py")
            .current_dir(self.workspace())
            .output()
            .unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error. A folder left behind holds a few kilobytes until the
        // machine restarts or the temporary folder is cleaned.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The last line a command wrote to standard error.
pub(crate) fn last_error_line(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .last()
        .unwrap_or_default()
        .to_owned()
}

/// Runs a command to its end with no input, keeping what it printed.
pub(crate) fn output(mut command: Command) -> Output {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    finish(child)
}

/// How long a run of halter may take before the test counts it as hung. Most take a fraction of a
/// second. On a busy Mac, where every record line is synced to a slow disk, one has taken 3.
const HUNG_AFTER: Duration = Duration::from_secs(20);

/// Waits for a started command and keeps what it printed. One that hangs is killed and fails
/// the test, so a broken build cannot hang the suite.
pub(crate) fn finish(mut child: Child) -> Output {
    drop(child.stdin.take());
    let pid = Pid::from_raw(child.id().cast_signed());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(child.wait_with_output()));
    if let Ok(output) = receiver.recv_timeout(HUNG_AFTER) {
        return output.unwrap();
    }
    // It may have ended just now, so a failed kill is no surprise.
    let _ = kill(pid, Signal::SIGKILL);
    panic!("halter did not end within {} seconds", HUNG_AFTER.as_secs());
}

/// How the record's last prompt ended.
pub(crate) fn end_of(lines: &[Line]) -> EndReason {
    match &lines.last().unwrap().entry {
        Entry::PromptEnded { end, .. } => end.clone(),
        other => panic!("the record ends with {other:?}"),
    }
}

/// Each tool call's status, in the order the record holds them.
pub(crate) fn statuses(lines: &[Line]) -> Vec<ToolStatus> {
    lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished { status, .. } => Some(*status),
            _ => None,
        })
        .collect()
}
