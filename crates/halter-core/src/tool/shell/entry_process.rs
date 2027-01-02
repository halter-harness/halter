//! Starts one of the halter binary's hidden modes that is asked things over its standard input
//! and answers on its standard output.

use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;
use std::sync::PoisonError;
use std::time::Duration;
use std::{fs, io};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

use crate::clock::Clock;

use super::{Group, STARTING, Stops, Watchdog, group_of, send};

/// A hidden mode that has started and waits for its first request.
///
/// Dropping it kills the mode with everything it started, unless it has ended.
pub(crate) struct EntryProcess {
    /// The process, with its input, output and error output on pipes.
    pub(crate) child: Child,
    /// Its process group. Its watchdog ends the mode if Halter dies, so a later Halter never
    /// races a write that is still going on.
    pub(super) group: Group,
}

/// Why a program could not be started.
#[derive(Debug)]
pub(crate) enum StartFailure {
    /// Nothing of it ran.
    NotStarted(String),
    /// It ran for a moment, and was killed since nothing would end it if Halter died.
    Killed(String),
}

impl StartFailure {
    /// The reason. It stands for both where a program does nothing before its first request.
    fn why(self) -> String {
        match self {
            StartFailure::NotStarted(why) => format!("cannot start the sandbox: {why}"),
            StartFailure::Killed(why) => why,
        }
    }
}

impl EntryProcess {
    /// Starts `program`, a command that runs the mode, with an empty environment. Fails with
    /// the reason, and with nothing left running, when it or its watchdog cannot start. It may be
    /// called from several threads at once.
    pub(crate) fn start(program: &mut Command) -> Result<EntryProcess, String> {
        EntryProcess::start_with(program, &[])
    }

    /// As `start`, with the variables in `environment` and no others. What runs in the mode can
    /// read them, and so can the user's own processes, but no command in a sandbox.
    pub(crate) fn start_with(
        program: &mut Command,
        environment: &[(OsString, OsString)],
    ) -> Result<EntryProcess, String> {
        EntryProcess::start_or_kill(program, environment).map_err(StartFailure::why)
    }

    /// As `start_with`, for a program that may do something before it is asked.
    pub(crate) fn start_or_kill(
        program: &mut Command,
        environment: &[(OsString, OsString)],
    ) -> Result<EntryProcess, StartFailure> {
        program
            .env_clear()
            .envs(environment.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Keeps a Ctrl-C in the terminal from reaching the sandbox, as with a command.
            .process_group(0);
        // The lock guards no data, so one a panicking thread left poisoned is still sound.
        let starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let child = program
            .spawn()
            .map_err(|error| StartFailure::NotStarted(error.to_string()))?;
        let watchdog = Watchdog::start(group_of(&child), &starting);
        EntryProcess::watched(child, watchdog)
    }

    /// The process `child` with its `watchdog`. Without one it is killed, with everything it started.
    fn watched(child: Child, watchdog: io::Result<Watchdog>) -> Result<EntryProcess, StartFailure> {
        let group = Group {
            command: group_of(&child),
            watchdog: None,
            stops: Stops::ByItself,
        };
        let mut process = EntryProcess { child, group };
        match watchdog {
            Ok(watchdog) => {
                process.group.watchdog = Some(watchdog);
                Ok(process)
            }
            // Dropping the process kills it.
            Err(error) => Err(StartFailure::Killed(format!(
                "its watchdog could not start: {error}"
            ))),
        }
    }

    /// This mode, which ends everything it started when it gets SIGTERM. That is for macOS, where
    /// a process that left the mode's group is out of the reach of anything but the mode itself.
    /// Dropping it asks it to end and does not wait.
    pub(crate) fn ending_when_asked(mut self) -> EntryProcess {
        self.group.stops = Stops::ThroughItsFirst;
        self
    }

    /// Sends the one `request` of a mode that is asked once, and closes its input.
    pub(crate) async fn send(&mut self, request: &impl Serialize) -> io::Result<()> {
        let bytes = serde_json::to_vec(request)?;
        let input = self.child.stdin.take();
        let mut input = input.expect("the mode was started with its input on a pipe");
        input.write_all(&bytes).await
    }

    /// Waits for the mode, which has given its last answer, to end.
    pub(crate) async fn end(&mut self) {
        // The wait fails only for a process that has been waited for already.
        let _ = self.child.wait().await;
        self.group.stop_watchdog().await;
    }

    /// Kills what a mode that has ended left in its group.
    pub(crate) async fn end_what_is_left(&mut self) {
        self.group.kill();
        self.group.stop_watchdog().await;
    }

    /// Waits for the mode to end on its own, for at most `limit`, and then ends it with
    /// everything it started. A mode that ends when it is asked to gets `limit` once more to do
    /// so before it is killed.
    pub(crate) async fn end_within(&mut self, limit: Duration, clock: &impl Clock) {
        if self.ends_within(limit, clock).await {
            if self.group.stops == Stops::ThroughItsFirst {
                // The program can have killed the mode, which then ended nothing.
                self.group.kill();
            }
            self.group.stop_watchdog().await;
        } else {
            self.end_now(limit, clock).await;
        }
    }

    /// Ends the mode with everything it started. A mode that ends when it is asked to gets
    /// `limit` to do so before it is killed.
    pub(crate) async fn end_now(&mut self, limit: Duration, clock: &impl Clock) {
        if self.group.stops == Stops::ThroughItsFirst {
            self.group.ask_to_end();
            if self.ends_within(limit, clock).await {
                self.group.kill();
                self.group.stop_watchdog().await;
                return;
            }
        }
        self.kill();
        let _ = self.child.wait().await;
        self.group.stop_watchdog().await;
    }

    async fn ends_within(&mut self, limit: Duration, clock: &impl Clock) -> bool {
        tokio::select! {
            // The wait fails only for a process that has been waited for already.
            _ = self.child.wait() => true,
            () = clock.sleep(limit) => false,
        }
    }

    /// Ends the mode, which gave no answer, with everything it started, and says why it gave
    /// none.
    pub(crate) async fn why_it_ended(&mut self) -> String {
        // Once it has been waited for, its number can belong to another process.
        if self.child.id().is_some() {
            self.kill();
        }
        let mut said = Vec::new();
        if let Some(mut errors) = self.child.stderr.take() {
            // What was read before a failure is still worth showing.
            let _ = errors.read_to_end(&mut said).await;
        }
        let ended = self.child.wait().await;
        self.group.stop_watchdog().await;
        match (String::from_utf8_lossy(&said).trim(), ended) {
            ("", Ok(status)) => format!("it ended with {status} and no reply"),
            ("", Err(error)) => error.to_string(),
            (said, _) => said.to_owned(),
        }
    }

    /// Kills the mode, which has not been waited for, with everything it started.
    fn kill(&self) {
        kill_with_children(self.group.command);
        self.group.kill();
    }
}

/// Kills the process group that `leader` leads, and the children of `leader` that left it. The leader
/// must not have been waited for, since its number can belong to another process then.
fn kill_with_children(leader: Pid) {
    // bubblewrap's first process inside leaves the group, and binds its life to bubblewrap's
    // only after its program has started. Until then no kill of the group reaches it. A stopped
    // bubblewrap starts no process that is not listed here, and frees no number that is.
    send(leader, Signal::SIGSTOP);
    for process in started_by(leader) {
        // It fails only for a process that has ended.
        let _ = kill(process, Signal::SIGKILL);
    }
    send(leader, Signal::SIGKILL);
}

impl Drop for EntryProcess {
    fn drop(&mut self) {
        // Once it has been waited for, its number can belong to another process.
        if self.child.id().is_none() {
            return;
        }
        match self.group.stops {
            Stops::ByItself => self.kill(),
            // The group's own end does this.
            Stops::ThroughItsFirst => {}
        }
    }
}

/// The processes that `parent` started and that are its children still. There are none where the
/// system does not list them, as on macOS, which has no bubblewrap.
pub(crate) fn started_by(parent: Pid) -> Vec<Pid> {
    // In a container that shows another's processes, the numbers listed belong to others here.
    let own =
        fs::read_link("/proc/self").is_ok_and(|own| own == Path::new(&Pid::this().to_string()));
    if !own {
        return Vec::new();
    }
    let listed = fs::read_to_string(format!("/proc/{parent}/task/{parent}/children"));
    listed
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|id| id.parse().ok().map(Pid::from_raw))
        .collect()
}

/// Why a hidden mode gave no reply.
#[derive(Debug)]
pub(crate) enum NoAnswer {
    /// It never started, so it did nothing.
    NotStarted(String),
    /// It started and gave no reply that could be read.
    NoReply(String),
}

/// Sends one `request` to the hidden mode `program` starts, and reads its one reply.
///
/// Returns once the mode and everything it started have ended. Dropping the future kills them.
pub(crate) async fn ask_once<R: DeserializeOwned>(
    program: Command,
    request: &impl Serialize,
) -> Result<R, NoAnswer> {
    ask(program, request, &mut Some).await
}

/// As [`ask_once`], for a mode that writes several lines of JSON. Each goes to `read_line` as
/// it arrives, and the last one for which that returns something is the reply.
pub(crate) async fn ask<L: DeserializeOwned, R>(
    mut program: Command,
    request: &impl Serialize,
    read_line: &mut (impl FnMut(L) -> Option<R> + Send),
) -> Result<R, NoAnswer> {
    let mut mode = EntryProcess::start(&mut program).map_err(NoAnswer::NotStarted)?;
    let sent = mode.send(request).await;
    let mut reply = None;
    if let Some(output) = mode.child.stdout.take() {
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        // A failure shows as a reply that does not come.
        while output
            .read_until(b'\n', &mut line)
            .await
            .is_ok_and(|read| read > 0)
        {
            if let Ok(line) = serde_json::from_slice(&line) {
                reply = read_line(line).or(reply.take());
            }
            line.clear();
        }
    }
    match (sent, reply) {
        (Ok(()), Some(reply)) => {
            mode.end().await;
            Ok(reply)
        }
        // A mode that ended before it read its request says why better than the broken pipe does.
        _ => Err(NoAnswer::NoReply(mode.why_it_ended().await)),
    }
}

/// Sends one `request` to the hidden mode `program` starts, which answers with a line that says
/// how many bytes a file has, or why it read none, and the file's bytes after it.
///
/// Returns the bytes, or why there are none. Fewer bytes than the line says are no answer, so a mode
/// that is killed part way never passes for one that read the file. When `over` comes first, the mode is ended with
/// everything it started, and what `over` gave is the error.
pub(crate) async fn ask_for_file<T>(
    mut program: Command,
    request: &impl Serialize,
    over: impl Future<Output = T>,
    clock: &impl Clock,
) -> Result<Result<Vec<u8>, String>, T> {
    let mut mode = match EntryProcess::start(&mut program) {
        Ok(mode) => mode,
        Err(problem) => return Ok(Err(problem)),
    };
    let answered = tokio::select! {
        // Biased, so an answer that is there counts.
        biased;
        answered = file_from(&mut mode, request) => answered,
        why = over => {
            mode.end_now(Duration::ZERO, clock).await;
            return Err(why);
        }
    };
    Ok(match answered {
        Some(read) => {
            mode.end().await;
            read
        }
        None => Err(mode.why_it_ended().await),
    })
}

/// What a mode that reads a file answers, or none when that can't be read.
async fn file_from(
    mode: &mut EntryProcess,
    request: &impl Serialize,
) -> Option<Result<Vec<u8>, String>> {
    let mut output = mode.child.stdout.take()?;
    mode.send(request).await.ok()?;
    let mut written = Vec::new();
    output.read_to_end(&mut written).await.ok()?;
    let end = written.iter().position(|&byte| byte == b'\n')?;
    let read: Result<usize, String> = serde_json::from_slice(&written[..end]).ok()?;
    let bytes = written.split_off(end + 1);
    match read {
        Ok(length) => (bytes.len() == length).then_some(Ok(bytes)),
        Err(problem) => Some(Err(problem)),
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;
    use std::path::PathBuf;

    use super::*;
    use crate::clock::ManualClock;

    #[tokio::test]
    async fn a_program_without_a_watchdog_is_killed_and_known_to_have_run() {
        let mut command = Command::new("sleep");
        let child = command.arg("1000").process_group(0).spawn().unwrap();
        let started = group_of(&child);
        let failed = EntryProcess::watched(child, Err(io::Error::other("no room")));
        assert!(matches!(failed, Err(StartFailure::Killed(why)) if why.contains("no room")));
        // The runtime reaps it, and then its number is free.
        let ends = async {
            while kill(started, None).is_ok() {
                tokio::task::yield_now().await;
            }
        };
        let within = Duration::from_secs(3);
        tokio::time::timeout(within, ends).await.unwrap();
    }

    const LIMIT: Duration = Duration::from_secs(2);

    /// A mode that runs `script` in bash.
    fn mode(script: &str) -> EntryProcess {
        let mut program = Command::new("/bin/bash");
        program.args(["-c", script]);
        EntryProcess::start(&mut program).unwrap()
    }

    fn clock() -> ManualClock {
        ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap())
    }

    /// Fails the test instead of hanging it.
    async fn soon<T>(work: impl Future<Output = T>) -> T {
        let limit = Duration::from_secs(3);
        tokio::time::timeout(limit, work).await.expect("it hangs")
    }

    /// Ends a mode that stays until it gets SIGTERM, after its first wait has run out. Returns
    /// whether it got the signal and had the time to act on it.
    async fn was_asked(name: &str, prepare: impl FnOnce(EntryProcess) -> EntryProcess) -> bool {
        let name = format!("halter-entry-{name}-{}", std::process::id());
        let asked: PathBuf = std::env::temp_dir().join(name);
        // It never waits: macOS's bash can miss a signal that comes just before a `wait`, and then
        // acts on it only once that wait is over.
        let script = format!(
            "trap 'echo asked > {}; exit' TERM; echo ready; while :; do :; done",
            asked.display()
        );
        let mut mode = prepare(mode(&script));
        let mut ready = [0_u8; 6];
        let output = mode.child.stdout.as_mut().unwrap();
        soon(output.read_exact(&mut ready)).await.unwrap();
        let clock = clock();
        let first_wait = clock.advance_through_sleep(LIMIT);
        soon(async { tokio::join!(mode.end_within(LIMIT, &clock), first_wait) }).await;
        assert_eq!(mode.child.id(), None, "it still runs");
        fs::remove_file(&asked).is_ok()
    }

    /// Asks a mode that runs `script` in bash for a file, until `over`.
    async fn file(
        script: &str,
        over: impl Future<Output = &'static str>,
    ) -> Result<Result<Vec<u8>, String>, &'static str> {
        let mut program = Command::new("/bin/bash");
        // The request is read first, as a mode that answers has done.
        program.args(["-c", &format!("cat > /dev/null; {script}")]);
        soon(ask_for_file(program, &(), over, &clock())).await
    }

    #[tokio::test]
    async fn a_file_counts_only_when_all_of_it_came() {
        let whole = file("echo '{\"Ok\":5}'; printf 'a\nb\nc'", pending()).await;
        assert_eq!(whole, Ok(Ok(b"a\nb\nc".to_vec())));
        let refused = file("echo '{\"Err\":\"it is a folder\"}'", pending()).await;
        assert_eq!(refused, Ok(Err("it is a folder".to_owned())));
        for cut in [
            "echo '{\"Ok\":5}'; printf 'a\nb'; kill -9 $$",
            "echo '{\"Ok\":5}'; printf 'a\nb'",
            "printf '{\"Ok\":5'",
            "exit 3",
        ] {
            let read = file(cut, pending()).await;
            assert!(matches!(read, Ok(Err(_))), "{cut}: {read:?}");
        }
    }

    #[tokio::test]
    async fn a_file_that_takes_too_long_is_given_up_and_nothing_goes_on() {
        let name = format!("halter-entry-file-{}", std::process::id());
        let id = std::env::temp_dir().join(name);
        let script = format!(
            "echo $$ > {0}.new; mv {0}.new {0}; while :; do :; done",
            id.display()
        );
        let started = async {
            while !id.exists() {
                tokio::task::yield_now().await;
            }
            "over"
        };
        assert_eq!(file(&script, started).await, Err("over"));
        let process = fs::read_to_string(&id).unwrap().trim().parse().unwrap();
        fs::remove_file(&id).unwrap();
        let signalled = nix::sys::signal::kill(Pid::from_raw(process), None);
        assert_eq!(signalled, Err(nix::errno::Errno::ESRCH), "it still runs");
    }

    #[tokio::test]
    async fn only_a_mode_that_ends_when_asked_is_asked_before_it_is_killed() {
        assert!(was_asked("ask", EntryProcess::ending_when_asked).await);
        assert!(!was_asked("kill", |mode| mode).await);
    }

    #[tokio::test]
    async fn what_a_mode_that_ended_itself_left_in_its_group_is_killed() {
        let mut mode = mode("sleep 60 & echo started").ending_when_asked();
        soon(mode.end_within(LIMIT, &clock())).await;
        let mut said = String::new();
        let output = mode.child.stdout.as_mut().unwrap();
        // It ends once nothing holds the pipe any more.
        soon(output.read_to_string(&mut said)).await.unwrap();
        assert_eq!(said, "started\n");
    }
}
