//! The shell tool: runs one command with bash, with a time limit, a capped output and a watchdog.

pub(crate) mod bubblewrap_run;
pub(crate) mod entry_process;
mod git_watch;
pub mod restoration;
mod sandboxed_edit;
mod start_lock;

use std::ffi::OsString;
use std::fmt;
use std::future::pending;
use std::io::{self, PipeWriter, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use command_fds::CommandFdExt;
use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::Pid;
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::{Child, Command};
use tokio::task::JoinSet;

use crate::added_tool::AnsweredFile;
use crate::clock::Clock;
use crate::disk_room::{DiskFilled, filled, free_space};
use crate::duration_words;
use crate::event::ToolStatus;
use crate::grant::Mask;
use crate::host_rule::BadHost;
use crate::key_filler::GivenKeys;
use crate::nested_git::{GitFindings, WatchedPlaces};
use crate::network_log::NetworkLog;
use crate::network_use::{KeyRequests, NetworkUse};
use crate::proxy::keys_in_use::{KeysEnded, TurnedDown, without_query};
use crate::proxy::running_proxy::RunningProxy;
use crate::refused_hosts::refused_hosts_line;
use crate::restore_files::RESTORE_MODE;
use crate::sandbox::bare_repository::refuse_bare_repository;
use crate::sandbox::blocked_files::{blocked_files, stays_in_its_folder};
use crate::sandbox::bubblewrap::Bubblewrap;
use crate::sandbox::closed_names::ClosedNames;
use crate::sandbox::entry_status::{EntryReport, EntryStatus};
use crate::sandbox::file_rules::FileRules;
use crate::sandbox::job_ports::{AnsweringPorts, JobPorts};
use crate::sandbox::own_ports::MemberPipes;
use crate::sandbox::pause_pipes::PausePipes;
use crate::sandbox::process_lists::{ListPipes, ProcessLister, list_pipes};
use crate::sandbox::seatbelt::{PassedPipes, SANDBOX_EXEC, Seatbelt};
use crate::shared_watch::SharedWatch;
use crate::tool::answered_files::save_files;
use crate::tool::edit_step::{EDIT_MODE, EditReply, EditRequest, EntryRequest, answer};
use crate::tool::error_lines::shown_between;
use crate::tool::file_read::{FileRequest, read_file};
use crate::tool::kept_ends::{KEPT_BYTES, KeptEnds, Shown, kept_bytes_for};
use crate::tool::live_output::LiveOutput;
use crate::tool::output_file::{
    NotSaved, OUTPUTS_FOLDER, OUTPUTS_VARIABLE, OutputFolder, OutputSaver, Saved,
};
use crate::tool::script_read::{ReadScripts, ScriptRequest, read_scripts};
use crate::tool::shell::entry_process::ask_for_file;
use crate::tool::shell::restoration::Restoration;
pub(crate) use crate::tool::shell::start_lock::STARTING;
use crate::tool::shell::start_lock::Starting;
use git_watch::GitWatch;
pub(crate) use git_watch::{SharedLook, is_a_slow_look, was_a_slow_undo};

// The lines the model sees in place of the middle of a long output. `{bytes}` stands for how many
// bytes were left out, `{file}` for the file's name, `{saved}` for the bytes it holds and
// `{reason}` for why nothing was saved. They are fixed text the model sees, so the prompt
// changelog lists them.

/// What a result says in the place of the output of a command that printed nothing.
pub(crate) const NO_OUTPUT: &str = "(no output)";

/// The line for an output saved whole.
pub(crate) const LEFT_OUT_SAVED_LINE: &str =
    "[{bytes} bytes left out. The full output is in $HALTER_OUTPUTS/{file}]";

/// The line for an output whose saving a limit stopped.
pub(crate) const LEFT_OUT_PART_SAVED_LINE: &str =
    "[{bytes} bytes left out. Only the first {saved} bytes are in $HALTER_OUTPUTS/{file}]";

/// The line for an output that could not be saved.
pub(crate) const LEFT_OUT_NOT_SAVED_LINE: &str =
    "[{bytes} bytes left out. The full output was not saved: {reason}]";

/// The variable a command starts with that stops git from asking for a password it cannot be
/// given.
pub(crate) const GIT_PROMPT_VARIABLE: &str = "GIT_TERMINAL_PROMPT";

/// The variable Halter takes out of a command's environment and hands to bash as its start-up
/// file instead, so a non-interactive bash still runs it.
pub(crate) const BASH_STARTUP_VARIABLE: &str = "BASH_ENV";

/// How long a stopped command gets to exit after the polite signal, before it is killed.
pub(crate) const GRACE: Duration = Duration::from_secs(2);

/// How long the output is still read after bash exits. A child of the command can hold the pipe
/// open, and its last lines may still be on the way.
const DRAIN: Duration = Duration::from_millis(250);

/// The most bytes that a pipe holds which nobody has read.
const MOST_IN_A_PIPE: usize = 64 * 1024;

/// How long Halter waits between two looks at the paths that a long command's sandbox closes, and
/// at the free space of the disk.
const LOOK_PAUSE: Duration = Duration::from_secs(1);

/// Waits for Halter to die, which closes this script's input, then stops the command's group the
/// way a timeout does. The group's id is the first argument and the grace in seconds the second.
///
/// A line on its input instead means the run was dropped and Halter has just killed the group.
/// The script then kills the group once more and exits: on macOS a signal sent to a group can
/// miss a child that one of its processes is forking at that moment.
const WATCHDOG_SCRIPT: &str = r#"if read -r _; then kill -KILL -- "-$1"; else kill -TERM -- "-$1"; kill -CONT -- "-$1"; sleep "$2"; kill -KILL -- "-$1"; fi"#;

/// Holds the command back until Halter lets it go, so none of it runs before its watchdog
/// exists. bash first reads one line from its input, which Halter writes once the watchdog is
/// up. If Halter dies before that, the input closes and bash exits with nothing run. Then the
/// input becomes empty and a fresh bash takes the process over to run the command, so its
/// messages, line numbers, arguments and exit code are those of a plain `bash -c`.
///
/// The waiting bash is started without `BASH_ENV`, so no startup script runs before the
/// watchdog. When Halter has one, its path comes as the second argument, and only the fresh
/// bash reads it.
const GATE_SCRIPT: &str = r#"read -r _ || exit 1; exec </dev/null; if [ "$#" -gt 1 ]; then export BASH_ENV="$2"; fi; exec bash -c -- "$1" bash"#;

/// The time a command may take, and which rule set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeLimit {
    /// The command's own limit, from the call or the default.
    Command(Duration),
    /// The time the prompt has left, which is shorter than the command's own limit.
    PromptTime(Duration),
}

impl TimeLimit {
    fn duration(self) -> Duration {
        match self {
            TimeLimit::Command(duration) | TimeLimit::PromptTime(duration) => duration,
        }
    }
}

/// How a command ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// bash exited with this code. A command that failed counts, since the tool did its job.
    Exited(i32),
    /// bash was stopped by a signal Halter did not send, given by its number.
    Signalled(i32),
    /// The time limit ran out, and the command's group was stopped.
    TimedOut(TimeLimit),
    /// The prompt was cancelled, and the command's group was stopped.
    Cancelled,
    /// The command could not be started, for the reason given. Nothing ran.
    CouldNotStart(String),
    /// bash started, but Halter could not keep watch over it, for the reason given, so it
    /// killed the command's group. Part of the command may have run.
    Abandoned(String),
    /// Something else is at this path than when the command started, so its sandbox may no longer
    /// close it, and the command was stopped. It could have read or written what is there for up
    /// to a second, and on a Mac for the 2 seconds more that a command has to stop in.
    ClosedFileOpened(PathBuf),
    /// The project's disk was nearly full, and the command's group was stopped.
    DiskFilled(DiskFilled),
}

/// What one command did, ready for its result line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRun {
    /// How the command ended.
    pub ending: Ending,
    /// What the model is shown: how the command ended, then its output.
    pub output: String,
    /// How many bytes were cut from the middle of the output.
    pub bytes_left_out: u64,
    /// How long the command ran, by the clock passed in. Time in which the machine slept is not
    /// counted.
    pub duration: Duration,
    /// Where the whole output was saved, as a path inside the session folder, or none when it
    /// was short or could not be saved.
    pub output_file: Option<String>,
    /// The hosts the command reached and was refused through the session's proxy, or none
    /// when the shell has no proxy or the command asked for no host. A refused host is also
    /// named at the end of `output`.
    pub network: Option<NetworkUse>,
    /// What the command added to Git repositories in the project that could start a program outside
    /// the sandbox, and whether it is gone. It is also told at the end of `output`.
    pub git: GitFindings,
    /// The files outside the folders it may write that its errors name, so a command can put any such
    /// file here. `output` names them too.
    pub closed_outside: Vec<PathBuf>,
}

/// What the command of a job did, once none of its processes is left.
#[derive(Debug)]
pub(crate) struct JobRun {
    /// How it ended.
    pub(crate) ending: Ending,
    /// How long it ran, as in [`ShellRun`].
    pub(crate) ran: Duration,
    /// The hosts its proxy let through and turned away, or none when there is no proxy or it asked
    /// for no host.
    pub(crate) network: Option<NetworkUse>,
}

impl ShellRun {
    /// The status of the tool call.
    pub fn status(&self) -> ToolStatus {
        match self.ending {
            Ending::Exited(_) | Ending::Signalled(_) => ToolStatus::Completed,
            Ending::TimedOut(_) => ToolStatus::TimedOut,
            Ending::Cancelled => ToolStatus::Cancelled,
            Ending::CouldNotStart(_)
            | Ending::Abandoned(_)
            | Ending::ClosedFileOpened(_)
            | Ending::DiskFilled(_) => ToolStatus::Failed,
        }
    }

    /// The exit code, or none when bash did not exit on its own.
    pub fn exit_code(&self) -> Option<i32> {
        match self.ending {
            Ending::Exited(code) => Some(code),
            Ending::Signalled(_)
            | Ending::TimedOut(_)
            | Ending::Cancelled
            | Ending::CouldNotStart(_)
            | Ending::Abandoned(_)
            | Ending::ClosedFileOpened(_)
            | Ending::DiskFilled(_) => None,
        }
    }
}

/// Runs commands with bash in one workspace, one at a time.
///
/// A job a command starts with `&` keeps running after its call returns. Its output is read and
/// thrown away until it closes, so a job that prints is not killed by a closed pipe. Dropping
/// the shell stops that reading, and such a job then dies the next time it prints.
pub struct Shell {
    workspace: PathBuf,
    hidden_env: Vec<String>,
    outputs: OutputFolder,
    leftover_output: JoinSet<()>,
    launch: Launch,
    /// The session's proxy, kept running for as long as this shell can start commands that
    /// use it.
    proxy: Option<Arc<RunningProxy>>,
    /// Replaces the granted credentials' values in every command's output.
    mask: Mask,
    /// What the next command, and only that one, gets for the credentials it lists.
    given_next: GivenKeys,
    /// The folders a command may write in, or none when the operating system's own
    /// permissions say where.
    writable: Option<Vec<PathBuf>>,
    /// The paths that are looked at once a second while a command runs, since it can run for
    /// hours. None for a shell whose commands are over too soon for that to matter.
    watched: Option<Vec<PathBuf>>,
    /// The rules of the sandbox, for a shell that says which files they closed to a command.
    file_rules: Option<FileRules>,
    /// Where to look for Git repositories around each command, or none when that is not done.
    git_watch: Option<GitWatch>,
    /// The ports that a job in this shell serves, until it starts.
    ports: Option<JobPorts>,
    /// The ports of background jobs that the next command, and only that one, reaches on macOS.
    job_ports_open_next: Vec<u16>,
    /// How much of the start and of the end of a long output or answer the model is shown.
    kept_bytes: usize,
    /// Tells how many bytes are free on the disk that holds a folder, or none when nobody knows.
    free_space: FreeSpace,
}

/// What the program inside a job's sandbox gets besides what it gets for a command.
struct ForAJob {
    pause: PausePipes,
    /// The listeners for the ports that the job serves on Linux.
    listeners: Option<OwnedFd>,
    /// The pipes with Halter's questions about who is in the job's sandbox, for one that serves
    /// ports on macOS.
    members: Option<MemberPipes>,
}

/// How a shell learns the free space of a disk.
type FreeSpace = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

// The granted values are secrets, so `Debug` names the variables and leaves the values out.
impl fmt::Debug for Shell {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Shell")
            .field("workspace", &self.workspace)
            .field("hidden_env", &self.hidden_env)
            .field("outputs", &self.outputs)
            .field("leftover_output", &self.leftover_output)
            .field("launch", &self.launch)
            .field("proxy", &self.proxy)
            .field("mask", &self.mask)
            .field("given_next", &self.given_next)
            .field("writable", &self.writable)
            .field("watched", &self.watched)
            .field("file_rules", &self.file_rules)
            .field("git_watch", &self.git_watch)
            .field("ports", &self.ports)
            .field("job_ports_open_next", &self.job_ports_open_next)
            .field("kept_bytes", &self.kept_bytes)
            .finish_non_exhaustive()
    }
}

/// How much of a path that a command asked for is kept.
const PATH_CHARACTERS: usize = 200;

/// Hides in `seen` what the record must not hold: the values that `mask` knows, and what follows the
/// `?` of a path.
fn make_recordable(seen: &mut NetworkUse, mask: &Mask) {
    // Values are hidden first. The rest of one that is cut would not be found, and one can hold a `?`.
    mask.network(seen);
    for path in seen.with_keys.iter_mut().flat_map(|asked| &mut asked.paths) {
        *path = without_query(path).chars().take(PATH_CHARACTERS).collect();
    }
}

/// The line for a server to which no key went because a program did not accept Halter's certificate.
/// `{server}` and `{keys}` are filled in.
pub(crate) const TURNED_DOWN_LINE: &str = "[A program in this command did not accept Halter's \
certificate on a connection to {server}, so {keys} did not go there on that one. Halter puts the key in place of the stand-in \
on the way, and a program must trust the certificates in the file that SSL_CERT_FILE names for \
that. Java, Apple's own python3 and, on a Mac, older Go programs such as Terraform don't read it. \
Use another program, or tell the user, who can start Halter with --hand-over.]";

fn certificate_line(turned_down: &TurnedDown) -> String {
    TURNED_DOWN_LINE
        .replace("{server}", &turned_down.server)
        .replace("{keys}", &turned_down.keys.join(" and "))
}

/// Adds `line` to `text`, on a line of its own. The text the model reads starts with how the command
/// ended, so it is never empty.
fn push_line(text: &mut String, line: &str) {
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line);
}

/// How a command is started.
#[derive(Debug)]
enum Launch {
    /// As Halter's own child, with Halter's environment less the hidden variables.
    Plain,
    /// Through `sandbox-exec` with a Seatbelt profile, with only the variables given. It
    /// replaces itself with the halter binary's hidden mode, which starts bash in the same
    /// group, so everything else is as for a plain command, but that every process the
    /// command left in the sandbox, in the group or out of it, ends when bash exits.
    Seatbelt {
        seatbelt: Seatbelt,
        environment: Vec<(OsString, OsString)>,
    },
    /// In a fresh bubblewrap sandbox, with only the variables given.
    Bubblewrap {
        // Boxed: it holds the session's file rules, which a plain command never needs.
        bubblewrap: Box<Bubblewrap>,
        environment: Vec<(OsString, OsString)>,
    },
}

impl Shell {
    /// Makes a shell whose commands start in `workspace`, with the variables named in
    /// `hidden_env`, such as the one holding the model's API key, taken out of their
    /// environment, and whose long outputs are saved in `outputs`.
    pub fn new(workspace: PathBuf, hidden_env: Vec<String>, outputs: OutputFolder) -> Shell {
        Shell {
            workspace,
            hidden_env,
            outputs,
            leftover_output: JoinSet::new(),
            launch: Launch::Plain,
            proxy: None,
            mask: Mask::default(),
            given_next: GivenKeys::default(),
            writable: None,
            watched: None,
            file_rules: None,
            git_watch: None,
            ports: None,
            job_ports_open_next: Vec::new(),
            kept_bytes: KEPT_BYTES,
            free_space: Arc::new(free_space),
        }
    }

    /// Makes a shell whose commands start in `workspace` under the Seatbelt profile
    /// `seatbelt`, with only the variables in `environment`, and whose long outputs are saved
    /// in `outputs`.
    pub fn in_seatbelt(
        workspace: PathBuf,
        seatbelt: Seatbelt,
        environment: Vec<(OsString, OsString)>,
        outputs: OutputFolder,
    ) -> Shell {
        Shell {
            workspace,
            hidden_env: Vec::new(),
            outputs,
            leftover_output: JoinSet::new(),
            launch: Launch::Seatbelt {
                seatbelt,
                environment,
            },
            proxy: None,
            mask: Mask::default(),
            given_next: GivenKeys::default(),
            writable: None,
            watched: None,
            file_rules: None,
            git_watch: None,
            ports: None,
            job_ports_open_next: Vec::new(),
            kept_bytes: KEPT_BYTES,
            free_space: Arc::new(free_space),
        }
    }

    /// This shell, replacing the values `mask` knows in every command's output.
    #[must_use]
    pub(crate) fn masking(mut self, mask: Mask) -> Shell {
        self.mask = mask;
        self
    }

    /// Passes `keys`, what a call gets for the credentials it lists, to the next command `run`
    /// starts and to no later one. Their stand-ins are of use only while that command runs.
    pub(crate) fn grant_next(&mut self, keys: GivenKeys) {
        self.given_next = keys;
    }

    /// Lets the next command that `run` starts, and no later one, reach these `ports` that background
    /// jobs serve on macOS. On Linux a command reaches them without this.
    pub(crate) fn open_job_ports_next(&mut self, ports: Vec<u16>) {
        self.job_ports_open_next = ports;
    }

    /// Shows as much of the long outputs and answers from now on as suits a conversation that can
    /// grow to `most_tokens`, or to a size that nobody knows.
    pub(crate) fn show_for_room(&mut self, most_tokens: Option<u64>) {
        self.kept_bytes = kept_bytes_for(most_tokens);
    }

    /// This shell, for a job that serves `ports`.
    #[must_use]
    pub(crate) fn serving(mut self, ports: Option<JobPorts>) -> Shell {
        self.ports = ports;
        self
    }

    /// The way to learn which of the ports that the job in this shell serves answer, or none when it
    /// serves none. Call it before [`Shell::run_job`].
    pub(crate) fn answering_ports(&self) -> Option<AnsweringPorts> {
        self.ports.as_ref().map(JobPorts::answering)
    }

    /// This shell, whose commands may write only in `folders`.
    #[must_use]
    pub fn writing_only_in(mut self, folders: Vec<PathBuf>) -> Shell {
        self.writable = Some(folders);
        self
    }

    /// This shell, which looks once a second whether its sandbox still closes the hidden and
    /// protected paths of `rules`, and stops the command when one may be open.
    #[must_use]
    pub(crate) fn watching(mut self, rules: &FileRules) -> Shell {
        self.watched = Some(
            rules
                .hidden
                .iter()
                .chain(&rules.protected)
                .cloned()
                .collect(),
        );
        self
    }

    /// This shell, whose sandbox goes by `rules`. The result of a command says which files these
    /// closed, going by the errors it printed.
    #[must_use]
    pub fn naming_blocked_files(mut self, rules: FileRules) -> Shell {
        self.file_rules = Some(rules);
        self
    }

    /// This shell, which takes away after each command what that command added to Git repositories
    /// in `places` and that could start a program outside the sandbox. A job is not watched.
    #[must_use]
    pub fn watching_git(mut self, places: WatchedPlaces) -> Shell {
        self.git_watch = Some(GitWatch {
            places,
            look: SharedLook::default(),
            watch: None,
        });
        self
    }

    /// Has the next commands keep `rules`: they write in no other folder, a result says which files
    /// the rules closed, and the Git repositories in reach are looked at as by
    /// [`Shell::watching_git`]. The shells that share `look` may run commands side by side, and have
    /// the same rules. In a large workspace they look only where `watch` tells of a change, as long as
    /// it tells of all.
    pub(crate) fn keep_rules(&mut self, rules: &FileRules, look: &SharedLook, watch: &SharedWatch) {
        self.writable = Some(rules.all_writable().map(Path::to_path_buf).collect());
        self.file_rules = Some(rules.clone());
        self.git_watch = rules.git_places().map(|places| GitWatch {
            places,
            look: look.clone(),
            watch: Some(watch.clone()),
        });
    }

    /// Has the next commands start in `bubblewrap`, with the variables they got before.
    pub(crate) fn start_in_bubblewrap(&mut self, bubblewrap: Bubblewrap) {
        if let Launch::Bubblewrap {
            bubblewrap: now, ..
        } = &mut self.launch
        {
            **now = bubblewrap;
        }
    }

    /// As [`Shell::start_in_bubblewrap`], under the Seatbelt profile `seatbelt`.
    pub(crate) fn start_in_seatbelt(&mut self, seatbelt: Seatbelt) {
        if let Launch::Seatbelt { seatbelt: now, .. } = &mut self.launch {
            *now = seatbelt;
        }
    }

    /// Whether this shell looks at Git repositories around its commands.
    pub(crate) fn watches_git(&self) -> bool {
        self.git_watch.is_some()
    }

    /// This shell, which goes by what `free` says is free on the disk that holds a folder.
    #[must_use]
    pub fn told_of_free_space(
        mut self,
        free: impl Fn(&Path) -> Option<u64> + Send + Sync + 'static,
    ) -> Shell {
        self.free_space = Arc::new(free);
        self
    }

    /// The hosts this shell's proxy let through and turned away for the command that just
    /// ran, which made the requests `with_keys` to its keys' servers, all masked by `mask` like its
    /// output. None when there is no proxy or it saw no request.
    fn take_network_use(&self, with_keys: Vec<KeyRequests>, mask: &Mask) -> Option<NetworkUse> {
        let mut seen = self.proxy.as_ref()?.take_network_use();
        seen.with_keys = with_keys;
        if seen == NetworkUse::default() {
            return None;
        }
        make_recordable(&mut seen, mask);
        Some(seen)
    }

    /// What a job that runs in this shell has asked of its proxy, for somebody who looks while it
    /// runs, or none when there is no proxy.
    pub(crate) fn network_so_far(&self) -> Option<NetworkSoFar> {
        Some(NetworkSoFar {
            log: self.proxy.as_ref()?.log(),
            mask: self.mask.clone(),
        })
    }

    /// Lets later commands reach `host`, written as a policy's allowed host, for the rest of
    /// the session. A shell with no proxy has no network to widen and allows nothing.
    ///
    /// # Errors
    ///
    /// Fails when `host` does not read as an allowed host does, or the shell has no proxy.
    pub(crate) fn allow_host(&self, host: &str) -> Result<(), BadHost> {
        match &self.proxy {
            Some(proxy) => proxy.allow_host(host),
            None => Err(BadHost {
                key: "a host for a shell with no proxy".to_owned(),
            }),
        }
    }

    /// Lets later commands reach the hosts in `recorded` and no other that `allow_host` let them
    /// reach. A host that the user took back stays refused.
    pub(crate) fn allow_only_hosts(&self, recorded: &[String]) {
        if let Some(proxy) = &self.proxy {
            proxy.allow_only_hosts(recorded);
        }
    }

    /// This shell, holding `proxy` open until the shell is dropped, since its commands are
    /// sent to it.
    #[must_use]
    pub(crate) fn keeping_open(mut self, proxy: Arc<RunningProxy>) -> Shell {
        self.proxy = Some(proxy);
        self
    }

    /// Makes a shell whose commands each run in a fresh sandbox started by `bubblewrap`, with
    /// only the variables in `environment`, and whose long outputs are saved in `outputs`.
    ///
    /// The sandbox decides where a command starts and what it may read and write. Each
    /// command's sandbox is killed when the thread that started it ends, so the shell must run
    /// on a thread that lives as long as the session, as a runtime on one thread does.
    pub fn in_bubblewrap(
        bubblewrap: Bubblewrap,
        environment: Vec<(OsString, OsString)>,
        outputs: OutputFolder,
    ) -> Shell {
        Shell {
            workspace: PathBuf::new(),
            hidden_env: Vec::new(),
            outputs,
            leftover_output: JoinSet::new(),
            launch: Launch::Bubblewrap {
                bubblewrap: Box::new(bubblewrap),
                environment,
            },
            proxy: None,
            mask: Mask::default(),
            given_next: GivenKeys::default(),
            writable: None,
            watched: None,
            file_rules: None,
            git_watch: None,
            ports: None,
            job_ports_open_next: Vec::new(),
            kept_bytes: KEPT_BYTES,
            free_space: Arc::new(free_space),
        }
    }

    /// Runs `bash -c <command>` and waits for it to end.
    ///
    /// A caller can rely on this:
    /// - The command starts in the workspace in a new process group, with standard input
    ///   empty, standard output and standard error on one pipe, `GIT_TERMINAL_PROMPT=0`, and
    ///   none of the hidden variables. `HALTER_OUTPUTS` holds the outputs folder's path.
    /// - When `limit` runs out or `cancel` resolves, the whole group gets SIGTERM and SIGCONT.
    ///   It gets SIGKILL `GRACE` later, or as soon as bash has exited and nothing holds the
    ///   output open any more, and again once bash has been reaped. The call returns once bash
    ///   has exited. On macOS a signal sent to a group can miss a child forked at that moment:
    ///   one that misses the SIGTERM still gets the SIGKILL, and one that bash was forking as
    ///   the first SIGKILL came gets the second.
    /// - A watchdog process stops the group in the same way if Halter dies while the command
    ///   runs.
    /// - In a sandbox, nothing starts while the workspace holds `HEAD` with `objects` or
    ///   `commondir`, as a bare Git repository does; the run ends as could not start.
    /// - A shell that watches Git looks at the project's repositories before the command, and
    ///   nothing runs when it can't. However the command ends, what it added to their settings and
    ///   hooks that could start a program is taken away again before this returns, and the output
    ///   says so. That is not done when the future is dropped or Halter dies.
    /// - A shell for a job looks once a second whether the paths its sandbox closes are still
    ///   closed, and stops the command when one may be open: with SIGKILL at once on Linux, and
    ///   as at a limit on macOS.
    /// - After bash exits on its own, the watchdog is stopped, so a job the command started with
    ///   `&` keeps running, and the output is read for at most `DRAIN` more.
    /// - Once nine tenths of what was free on the workspace's disk when the command started is
    ///   gone, or less than 1 GB is left where there was more, the command is stopped as at a
    ///   limit and ends as `Ending::DiskFilled`. Halter looks once a second, and can't tell whether
    ///   it was this command or another program that filled the disk.
    /// - Dropping the future kills the command's group at once. The watchdog then kills the
    ///   group again, which reaches a process forked as the first kill came, and exits. In a
    ///   Seatbelt sandbox the group is stopped as when Halter dies, since what has left it is
    ///   stopped from inside.
    /// - The output keeps its first and last 8 KB, or 16 KB in a session whose conversation can grow
    ///   to 128,000 tokens, and the first lines in between that name an error. It never splits a
    ///   character, and shows bytes that are not UTF-8 as U+FFFD.
    /// - An output longer than that is also written whole to `<seq>.txt` in the outputs folder,
    ///   up to the limits, and the line in its middle names the file through `HALTER_OUTPUTS`.
    ///   `seq` is the record number of the call's `tool_call_started` line. A file that cannot
    ///   be written leaves the result as it would be without it, and the line says so. The
    ///   file is closed before this returns.
    /// - A shell that names blocked files adds a line for each of the first few that its sandbox
    ///   closes and an error names in the start or the end that are kept. A command that failed with an error like the
    ///   sandbox's that names no file gets a line that the sandbox may be the cause.
    /// - Every byte of output also goes to `live` as it is read, and its last piece is passed
    ///   on before this returns. `live` never holds the command up.
    pub async fn run(
        &mut self,
        command: &str,
        seq: u64,
        limit: TimeLimit,
        clock: &impl Clock,
        cancel: impl Future<Output = ()>,
        live: LiveOutput,
    ) -> ShellRun {
        let stop = async {
            cancel.await;
            Ending::Cancelled
        };
        self.run_until(command, seq, limit, clock, stop, live).await
    }

    /// As [`Shell::run`], but `stop` also says how a command that it stopped counts as ended.
    pub(crate) async fn run_until(
        &mut self,
        command: &str,
        seq: u64,
        limit: TimeLimit,
        clock: &impl Clock,
        stop: impl Future<Output = Ending>,
        live: LiveOutput,
    ) -> ShellRun {
        let ends = KeptEnds::keeping(self.kept_bytes);
        let saver = self.outputs.saver(seq);
        let saver = saver.shown_whole_up_to(2 * self.kept_bytes);
        let in_network = self.given_next.hidden_by(&self.mask);
        let mut output = CommandOutput {
            cap: OutputCap::new(saver, self.given_next.hidden_by(&self.mask), ends),
            live,
        };
        // This and the steps are on the heap, so the future that holds them stays small.
        let mut stop = Box::pin(stop);
        let looked = match self.given_next.problem() {
            Some(problem) => Err(Ending::CouldNotStart(problem.to_owned())),
            None => Box::pin(self.look_at_git(stop.as_mut(), clock)).await,
        };
        let (ending, duration, git, keys_ended) = match looked {
            Err(ending) => {
                // They were for this command and no other.
                self.given_next = GivenKeys::default();
                (
                    ending,
                    Duration::ZERO,
                    GitFindings::default(),
                    KeysEnded::default(),
                )
            }
            Ok(before) => {
                let stop = async {
                    tokio::select! {
                        biased;
                        () = clock.sleep(limit.duration()) => Ending::TimedOut(limit),
                        ending = stop => ending,
                    }
                };
                // Dropped with this future too, so the keys never outlast the command.
                let filling = self.given_next.start_filling();
                let launched = Box::pin(self.launch(command, clock, stop, None, &mut output));
                let (ending, duration) = launched.await;
                let keys_ended = Box::pin(filling.end(clock)).await;
                let git = match before {
                    Some(before) => Box::pin(self.undo_in_git(before, clock)).await,
                    None => GitFindings::default(),
                };
                (ending, duration, git, keys_ended)
            }
        };
        let CommandOutput { mut cap, mut live } = output;
        cap.end(&mut live);
        let capped = cap.finish();
        live.finish();
        let output_file = path_in_session(&capped.saved);
        let network = self.take_network_use(keys_ended.requests, &in_network);
        let mut output = model_text(&ending, duration, &capped.text);
        if let Some(network) = &network
            && !network.refused.is_empty()
        {
            push_line(&mut output, &refused_hosts_line(&network.refused));
        }
        for server in &keys_ended.turned_down {
            push_line(&mut output, &certificate_line(server));
        }
        let failed = ending != Ending::Exited(0);
        let blocked = self.file_rules.as_ref().map_or_default(|rules| {
            let folder = stays_in_its_folder(command).then_some(rules.workspace.as_path());
            blocked_files(&capped.whole_lines, failed, folder, rules)
        });
        for line in &blocked.lines {
            push_line(&mut output, line);
        }
        if !git.is_empty() {
            push_line(&mut output, &git.for_the_model());
        }
        ShellRun {
            output,
            bytes_left_out: capped.bytes_left_out,
            ending,
            duration,
            output_file,
            network,
            git,
            closed_outside: blocked.outside,
        }
    }

    /// Runs `command` as [`Shell::run`] says, until it ends or `stop` gives a reason to stop it, and
    /// passes its output on to `output`. In a sandbox, everything it started is paused when that is
    /// asked for over `pause`. Returns how it ended and how long it ran.
    async fn launch(
        &mut self,
        command: &str,
        clock: &impl Clock,
        stop: impl Future<Output = Ending>,
        job: Option<ForAJob>,
        output: &mut impl OutputSink,
    ) -> (Ending, Duration) {
        // Readers whose jobs have closed their output are done, and only need collecting.
        while self.leftover_output.try_join_next().is_some() {}
        let started = clock.awake();
        let stop = {
            let disk = disk_filled(self.free_space.clone(), self.workspace.clone(), clock);
            async move {
                tokio::select! {
                    biased;
                    ending = stop => ending,
                    filled = disk => Ending::DiskFilled(filled),
                }
            }
        };
        if let Some(proxy) = &self.proxy {
            proxy.start_command();
        }
        let granted = self.given_next.take_variables();
        let job_ports = std::mem::take(&mut self.job_ports_open_next);
        let ending = match &self.launch {
            // Bubblewrap makes this check itself, against its rules' workspace.
            Launch::Seatbelt { .. }
                if let Err(problem) = refuse_bare_repository(&self.workspace) =>
            {
                Ending::CouldNotStart(problem)
            }
            Launch::Plain | Launch::Seatbelt { .. } => {
                // Taken before the start, so that a change in between shows as one.
                let closed = self.watched.as_ref().map(ClosedNames::of);
                match self.start(command, &granted, &job_ports, job) {
                    Ok(running) => {
                        let opened = async {
                            match &closed {
                                Some(closed) => first_opened(|| closed.first_opened(), clock).await,
                                None => pending().await,
                            }
                        };
                        let stop = stopped_by(stop, opened);
                        let (ending, still_open) = running.finish(clock, stop, output).await;
                        if let Some(pipe) = still_open {
                            self.leftover_output.spawn(discard(pipe));
                        }
                        ending
                    }
                    Err(ending) => ending,
                }
            }
            Launch::Bubblewrap {
                bubblewrap,
                environment,
            } => {
                let environment: Vec<(OsString, OsString)> =
                    environment.iter().chain(&granted).cloned().collect();
                let sandboxed = bubblewrap_run::Sandboxed {
                    bubblewrap,
                    environment: &environment,
                    outputs: self.outputs.path(),
                };
                let started = {
                    // The lock guards no data, so one a panicking thread left poisoned is still
                    // sound.
                    let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
                    bubblewrap_run::Pipes::new(job).and_then(|pipes| {
                        bubblewrap
                            .start(GRACE.as_millis(), pipes.passed())
                            .map_err(Ending::CouldNotStart)
                            .map(|start| {
                                (
                                    bubblewrap_run::start(&sandboxed, &start, pipes, command),
                                    start,
                                )
                            })
                    })
                };
                match started {
                    Ok((Ok(running), start)) => {
                        let closed = self.watched.as_ref().map(|_| &start);
                        let ending = running.finish(clock, stop, closed, output).await;
                        start.restore_protected();
                        ending
                    }
                    Ok((Err(ending), start)) => {
                        start.restore_protected();
                        ending
                    }
                    Err(ending) => ending,
                }
            }
        };
        (ending, clock.awake().saturating_sub(started))
    }

    /// Runs the command of a job and waits for it to end.
    ///
    /// The same holds as for [`Shell::run`], with these differences:
    ///
    /// - No time limit stops it. It runs until it ends, `stop` resolves, which ends it as
    ///   `Ending::Cancelled`, a path that its sandbox closes may be open, or the disk is nearly full.
    /// - Its output goes to `output`, with the granted credentials masked.
    /// - Commands reach each port that it serves for as long as it answers there.
    /// - Everything it started in its sandbox is paused when that is asked for over `pause`. When
    ///   those pipes could not be made, nothing runs.
    pub(crate) async fn run_job(
        &mut self,
        command: &str,
        clock: &impl Clock,
        stop: impl Future<Output = ()>,
        pause: io::Result<PausePipes>,
        output: &mut impl OutputSink,
    ) -> JobRun {
        let pause = match pause {
            Ok(pause) => pause,
            Err(error) => {
                return JobRun {
                    ending: Ending::CouldNotStart(error.to_string()),
                    ran: Duration::ZERO,
                    network: None,
                };
            }
        };
        let stop = async {
            stop.await;
            Ending::Cancelled
        };
        let (mut served, listeners, members) = match self.ports.take() {
            Some(JobPorts::LedThrough(led)) => (Some(led.served), Some(led.inside), None),
            Some(JobPorts::OnTheComputer(_, members)) => (None, None, Some(members)),
            None => (None, None, None),
        };
        let job = ForAJob {
            pause,
            listeners,
            members,
        };
        // On the heap, so the future that holds it stays small.
        let run = Box::pin(self.launch(command, clock, stop, Some(job), output));
        let show_ports = async {
            match &mut served {
                Some(served) => served.follow().await,
                None => pending().await,
            }
        };
        let (ending, ran) = tokio::select! {
            ended = run => ended,
            never = show_ports => match never {},
        };
        JobRun {
            ending,
            ran,
            network: self.take_network_use(Vec::new(), &self.mask),
        }
    }

    /// A mask for one more stream, which hides the credentials that this shell's commands may
    /// print.
    pub(crate) fn fresh_mask(&self) -> Mask {
        self.mask.fresh()
    }

    /// Shortens the answer of a tool beyond the shell and the edit tool as a command's output is
    /// shortened, with granted credentials masked, and saves it to the same folder. Unlike a
    /// command's output it is saved however short it is, since the call may not be one to make
    /// again. `seq` is the record number of the call's `tool_call_started` line.
    pub(crate) fn keep_answer(&mut self, text: &str, seq: u64) -> KeptAnswer {
        let ends = KeptEnds::keeping(self.kept_bytes);
        let mut cap = OutputCap::new(self.outputs.saver(seq), self.mask.fresh(), ends);
        cap.push(text.as_bytes());
        let held = cap.mask.end();
        cap.keep(&held);
        let capped = cap.finish();
        KeptAnswer {
            output_file: path_in_session(&capped.saved),
            text: capped.text,
            bytes_left_out: capped.bytes_left_out,
        }
    }

    /// Saves the files a tool beyond the two answered with to the same folder, and returns a line
    /// about each for the model. Granted credentials in them are masked. `seq` is as in
    /// `keep_answer`.
    pub(crate) fn keep_files(&mut self, files: &[AnsweredFile], seq: u64) -> Vec<String> {
        save_files(&mut self.outputs, &self.mask, files, seq)
    }

    /// Makes an edit, with a watch over Git around it as around a command: a file with any name can
    /// hold the settings of a repository. Returns what came of the edit, and what was found after
    /// it.
    ///
    /// Fails with the reason when `stop` ends the look before the edit, or that look fails, and then
    /// the edit was not made. After that `stop` changes nothing.
    pub(crate) async fn edit_watched(
        &self,
        request: &EditRequest,
        clock: &impl Clock,
        stop: impl Future<Output = Ending>,
    ) -> Result<(EditReply, GitFindings), Ending> {
        let before = self.look_at_git(stop, clock).await?;
        let reply = self.edit(request).await;
        let findings = match before {
            Some(before) => self.undo_in_git(before, clock).await,
            None => GitFindings::default(),
        };
        Ok((reply, findings))
    }

    /// Takes one step of an edit where this shell's commands run: in this process for a plain
    /// shell, and in the sandbox otherwise, so the sandbox's file rules hold for the edit as
    /// they do for a command.
    ///
    /// A caller can rely on what `answer` promises. In the sandbox a step can also come back
    /// `Refused` when the sandbox could not start, and `Unknown` when it ended a write or a
    /// landing check without a reply.
    pub async fn edit(&self, request: &EditRequest) -> EditReply {
        match &self.launch {
            Launch::Plain => answer(request),
            // Bubblewrap makes this check itself, in `start_edit`.
            Launch::Seatbelt { .. }
                if let Err(problem) = refuse_bare_repository(&self.workspace) =>
            {
                sandboxed_edit::not_started(request, &problem)
            }
            Launch::Seatbelt { seatbelt, .. } => {
                let mut program = Command::new(SANDBOX_EXEC);
                program
                    .args(seatbelt.mode_arguments(EDIT_MODE))
                    .current_dir(&self.workspace);
                sandboxed_edit::take_step(program, request).await
            }
            Launch::Bubblewrap { bubblewrap, .. } => match bubblewrap.start_edit() {
                Ok(start) => {
                    let mut program = Command::new(bubblewrap.program());
                    program.args(start.arguments());
                    let reply = sandboxed_edit::take_step(program, request).await;
                    let undone = start.restore_protected();
                    match reply {
                        // The only thing that ran in this sandbox was the edit, so it made what
                        // was removed.
                        EditReply::Made { .. } if undone => EditReply::Refused {
                            text: format!(
                                "{} is protected, so what the edit made there was removed",
                                request.input.path
                            ),
                        },
                        other => other,
                    }
                }
                Err(problem) => sandboxed_edit::not_started(request, &problem),
            },
        }
    }

    /// Starts putting files of `workspace` back, where this shell's commands run: in this
    /// process for a plain shell, and in the sandbox otherwise, so the sandbox's file rules
    /// hold for a restore as they do for a command. It runs no Git, so it also works in a
    /// workspace where no command may run because one planted a repository.
    ///
    /// A caller can rely on what `Restorer` promises for each step. Fails with the reason, and
    /// with no file touched, when the workspace cannot be opened or the sandbox cannot start.
    /// A sandbox can also fail to start only once the first step is given.
    ///
    /// Inside the sandbox a path the rules hide looks as if nothing were there, so give no step
    /// for one. A snapshot taken under the same rules holds none.
    pub fn restore(&self, workspace: &Path) -> Result<Restoration, String> {
        match &self.launch {
            Launch::Plain => Restoration::here(workspace),
            Launch::Seatbelt { seatbelt, .. } => {
                let mut program = Command::new(SANDBOX_EXEC);
                program
                    .args(seatbelt.mode_arguments(RESTORE_MODE))
                    .current_dir(&self.workspace);
                Restoration::in_sandbox(program, None)
            }
            Launch::Bubblewrap { bubblewrap, .. } => {
                let start = bubblewrap.start_mode(RESTORE_MODE)?;
                let mut program = Command::new(bubblewrap.program());
                program.args(start.arguments());
                Restoration::in_sandbox(program, Some(start))
            }
        }
    }

    /// Reads the script files at `paths`, as a command would name them from `workspace`, and
    /// lists the files beside them that changed at or after `changed_since`, where this
    /// shell's commands run: in this process for a plain shell, and in the sandbox otherwise,
    /// so a link to a file a command could not read gives nothing.
    ///
    /// A caller can rely on what `read_scripts` promises, judged against the folders this
    /// shell's commands may write in. Fails with the reason when a file could not be read, or
    /// when the sandbox could not start or gave no list back.
    pub async fn read_scripts(
        &self,
        workspace: &Path,
        paths: Vec<String>,
        changed_since: (i64, i64),
    ) -> Result<ReadScripts, String> {
        let request = ScriptRequest {
            workspace: workspace.to_path_buf(),
            paths,
            writable: self.writable.clone(),
            changed_since,
        };
        match &self.launch {
            Launch::Plain => tokio::task::spawn_blocking(move || read_scripts(&request))
                .await
                .map_err(|error| error.to_string())?,
            Launch::Seatbelt { seatbelt, .. } => {
                let mut program = Command::new(SANDBOX_EXEC);
                program
                    .args(seatbelt.mode_arguments(EDIT_MODE))
                    .current_dir(&self.workspace);
                sandboxed_edit::read_scripts(program, &request).await
            }
            Launch::Bubblewrap { bubblewrap, .. } => {
                let start = bubblewrap.start_edit()?;
                let mut program = Command::new(bubblewrap.program());
                program.args(start.arguments());
                let read = sandboxed_edit::read_scripts(program, &request).await;
                start.restore_protected();
                read
            }
        }
    }

    /// Reads the file `request` names where this shell's commands run: in this process for a plain
    /// shell, and in the sandbox otherwise, so a link to a file a command could not read gives
    /// nothing. It runs no Git, so a planted repository doesn't hold it up.
    ///
    /// Returns its bytes, or why there are none, as `read_file` does. When `over` comes first, the
    /// read is given up and what `over` gave is the error. In the sandbox nothing of it is left
    /// then. Outside, a read that hangs on a network disk can go on by itself, and changes nothing.
    pub(crate) async fn read_file<T>(
        &self,
        request: FileRequest,
        over: impl Future<Output = T>,
        clock: &impl Clock,
    ) -> Result<Result<Vec<u8>, String>, T> {
        match &self.launch {
            Launch::Plain => {
                let reading = tokio::task::spawn_blocking(move || read_file(&request));
                tokio::select! {
                    biased;
                    read = reading => Ok(read.unwrap_or_else(|error| Err(error.to_string()))),
                    why = over => Err(why),
                }
            }
            Launch::Seatbelt { seatbelt, .. } => {
                let mut program = Command::new(SANDBOX_EXEC);
                program
                    .args(seatbelt.mode_arguments(EDIT_MODE))
                    .current_dir(&self.workspace);
                ask_for_file(program, &EntryRequest::File(request), over, clock).await
            }
            Launch::Bubblewrap { bubblewrap, .. } => {
                let start = match bubblewrap.start_mode(EDIT_MODE) {
                    Ok(start) => start,
                    Err(problem) => return Ok(Err(problem)),
                };
                let mut program = Command::new(bubblewrap.program());
                program.args(start.arguments());
                let read = ask_for_file(program, &EntryRequest::File(request), over, clock).await;
                start.restore_protected();
                read
            }
        }
    }

    /// The folder that holds what this shell saves.
    pub(crate) fn outputs(&self) -> &Path {
        self.outputs.path()
    }

    /// Saves `bytes`, a file that Halter made itself, to the same folder under the new name `name`.
    /// Returns where it is, as a path inside the session folder.
    pub(crate) fn keep_file(&mut self, name: &str, bytes: &[u8]) -> Result<String, NotSaved> {
        self.outputs.save_file(name, bytes)?;
        Ok(format!("{OUTPUTS_FOLDER}/{name}"))
    }

    /// The command that starts bash: bash itself with Halter's environment less the hidden
    /// variables, or `sandbox-exec` with the profile and only the clean environment. In the
    /// Seatbelt sandbox it comes with the read end of the status pipe that Halter's hidden mode
    /// writes how bash ended on. That mode gets the pipes of `job` too, and with them a way to ask
    /// for the system's processes.
    fn bash(&self, job_ports: &[u16], job: Option<ForAJob>) -> Result<Bash, Ending> {
        match &self.launch {
            Launch::Seatbelt {
                seatbelt,
                environment,
            } => {
                let could_not_start = |error: io::Error| Ending::CouldNotStart(error.to_string());
                let (reader, writer) = io::pipe().map_err(could_not_start)?;
                let reader = Receiver::from_owned_fd(reader.into()).map_err(could_not_start)?;
                let mut bash = Command::new(SANDBOX_EXEC);
                // Each is passed at the number it has here, which the arguments name, so nothing is
                // moved onto a number in the new process that the standard library may be using
                // there.
                let (lister, lists) = match &job {
                    Some(_) => list_pipes().map(|(lister, lists)| (Some(lister), Some(lists))),
                    None => Ok((None, None)),
                }
                .map_err(could_not_start)?;
                let (pause, members) = match job {
                    Some(job) => (Some(job.pause), job.members),
                    None => (None, None),
                };
                let numbers = PassedPipes {
                    status: writer.as_raw_fd(),
                    pause: pause.as_ref().map(PausePipes::numbers),
                    lists: lists.as_ref().map(ListPipes::numbers),
                    members: members.as_ref().map(MemberPipes::numbers),
                };
                let arguments = seatbelt
                    .reaching(job_ports)
                    .arguments(GRACE.as_millis(), numbers);
                let mut passed: Vec<OwnedFd> = vec![writer.into()];
                passed.extend(pause.into_iter().flat_map(PausePipes::into_files));
                passed.extend(lists.into_iter().flat_map(ListPipes::into_files));
                passed.extend(members.into_iter().flat_map(MemberPipes::into_files));
                bash.args(arguments)
                    .env_clear()
                    .envs(environment.iter().map(|(name, value)| (name, value)))
                    .preserved_fds(passed);
                Ok(Bash {
                    command: bash,
                    status: Some(reader),
                    lister,
                })
            }
            Launch::Plain | Launch::Bubblewrap { .. } => {
                let mut bash = Command::new("bash");
                for name in &self.hidden_env {
                    bash.env_remove(name);
                }
                Ok(Bash {
                    command: bash,
                    status: None,
                    lister: None,
                })
            }
        }
    }

    /// Starts bash and its watchdog, or says how the command ended without running.
    fn start(
        &self,
        command: &str,
        granted: &[(OsString, OsString)],
        job_ports: &[u16],
        job: Option<ForAJob>,
    ) -> Result<Running, Ending> {
        // The lock guards no data, so one a panicking thread left poisoned is still sound.
        let starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let could_not_start = |error: io::Error| Ending::CouldNotStart(error.to_string());
        let (output, writer) = io::pipe().map_err(could_not_start)?;
        let writer_too = writer.try_clone().map_err(could_not_start)?;
        let output = Receiver::from_owned_fd(output.into()).map_err(could_not_start)?;
        let (gate, mut let_go) = io::pipe().map_err(could_not_start)?;
        let Bash {
            command: mut bash,
            status,
            lister,
        } = self.bash(job_ports, job)?;
        bash.arg("-c")
            .arg(GATE_SCRIPT)
            .arg("bash")
            .arg(command)
            .env_remove(BASH_STARTUP_VARIABLE)
            .current_dir(&self.workspace)
            .stdin(gate)
            .stdout(writer_too)
            .stderr(writer)
            .env(GIT_PROMPT_VARIABLE, "0")
            .env(OUTPUTS_VARIABLE, self.outputs.path())
            .envs(granted.iter().map(|(name, value)| (name, value)))
            .process_group(0);
        // A sandboxed command starts from the clean environment, which holds no startup script.
        if let Launch::Plain = self.launch
            && let Some(startup) = std::env::var_os(BASH_STARTUP_VARIABLE)
        {
            bash.arg(startup);
        }
        let bash_process = bash.spawn().map_err(could_not_start)?;
        // The parent's ends of the pipe go with `bash`, so the output ends when the command's
        // processes close it.
        drop(bash);
        let mut group = Group {
            command: group_of(&bash_process),
            watchdog: None,
            stops: match self.launch {
                Launch::Seatbelt { .. } => Stops::ThroughItsFirst,
                Launch::Plain | Launch::Bubblewrap { .. } => Stops::ByItself,
            },
        };
        match Watchdog::start(group.command, &starting) {
            Ok(watchdog) => group.watchdog = Some(watchdog),
            Err(error) => {
                // bash is still waiting at the gate, so nothing of the command has run.
                group.kill();
                return Err(Ending::CouldNotStart(format!(
                    "its watchdog could not start: {error}"
                )));
            }
        }
        // The write fails only if bash has already died, and then the group is killed as the
        // group is dropped, with nothing of the command run.
        let_go
            .write_all(b"\n")
            .map_err(|error| Ending::CouldNotStart(format!("bash went away: {error}")))?;
        drop(let_go);
        // In the sandbox a command's jobs end with it, as they do inside bubblewrap. A plain
        // command may leave a server running for the next one.
        let jobs = match self.launch {
            Launch::Seatbelt { .. } => Jobs::EndWithCommand,
            Launch::Plain | Launch::Bubblewrap { .. } => Jobs::Outlive,
        };
        Ok(Running {
            bash: bash_process,
            output,
            group,
            jobs,
            status,
            lister,
        })
    }
}

/// The command that starts bash, and what Halter keeps of the pipes it passes on.
struct Bash {
    command: Command,
    /// Its status pipe in a Seatbelt sandbox.
    status: Option<Receiver>,
    /// What gives a job's Seatbelt sandbox the system's processes.
    lister: Option<ProcessLister>,
}

/// What happens to the jobs a command leaves in its group when bash exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Jobs {
    /// They keep running.
    Outlive,
    /// They are killed with the group.
    EndWithCommand,
}

/// A command that has started, with its watchdog.
struct Running {
    bash: Child,
    output: Receiver,
    group: Group,
    jobs: Jobs,
    /// The status pipe of a command in a Seatbelt sandbox, which says how bash ended. The
    /// process Halter waits for there may have ended itself with SIGKILL once it had written.
    status: Option<Receiver>,
    /// What gives a job's Seatbelt sandbox the system's processes.
    lister: Option<ProcessLister>,
}

impl Running {
    /// Waits for the command to end, or stops it when `stop` gives a reason. Returns how it ended,
    /// and the pipe if a process that it left still holds it open.
    async fn finish(
        mut self,
        clock: &impl Clock,
        stop: impl Future<Output = Ending>,
        output: &mut impl OutputSink,
    ) -> (Ending, Option<Receiver>) {
        let Some(lister) = self.lister.take() else {
            return self.finish_without_lists(clock, stop, output).await;
        };
        tokio::select! {
            ended = self.finish_without_lists(clock, stop, output) => ended,
            never = lister.serve(clock) => match never {},
        }
    }

    /// The same for a command that is given no list of processes.
    async fn finish_without_lists(
        mut self,
        clock: &impl Clock,
        stop: impl Future<Output = Ending>,
        output: &mut impl OutputSink,
    ) -> (Ending, Option<Receiver>) {
        let mut reading = Reading::Open;
        let ending = {
            let mut read = pin!(read_into(&mut self.output, output));
            let mut stop = pin!(stop);
            let stop = loop {
                // Biased, so an exit that came at the same moment as the limit counts as an
                // exit, and an output that never pauses cannot keep the limit from being seen.
                tokio::select! {
                    biased;
                    status = self.bash.wait() => break Stop::Exited(status),
                    ending = &mut stop => break Stop::Stopped(ending),
                    result = &mut read, if reading.is_open() => reading = Reading::Ended(result),
                }
            };
            match stop {
                Stop::Exited(status) => {
                    if status.is_err() || self.jobs == Jobs::EndWithCommand {
                        self.group.kill();
                    }
                    self.group.stop_watchdog().await;
                    drain(&mut read, &mut reading, clock).await;
                    match &mut self.status {
                        Some(pipe) => seatbelt_ending(status, pipe, clock).await,
                        None => exit_ending(status),
                    }
                }
                Stop::Stopped(ending) => {
                    stop_group(
                        &mut self.bash,
                        &mut self.group,
                        &mut read,
                        &mut reading,
                        clock,
                    )
                    .await;
                    drain(&mut read, &mut reading, clock).await;
                    ending
                }
            }
        };
        if let Reading::Ended(Err(error)) = &reading {
            output.note_read_error(error);
        }
        if reading.is_open() {
            take_last(&self.output, output);
        }
        (ending, reading.is_open().then_some(self.output))
    }
}

/// The first closed path that may be open, once `look` tells of one. It looks now and then once a
/// second.
async fn first_opened<'a>(look: impl Fn() -> Option<&'a Path>, clock: &impl Clock) -> PathBuf {
    loop {
        if let Some(path) = look() {
            return path.to_owned();
        }
        clock.sleep(LOOK_PAUSE).await;
    }
}

/// How little is left on the disk that holds `workspace`, once that is too little. The first look
/// starts with the call and the others follow a second apart.
///
/// A network disk that stopped answering holds a look for as long as that lasts. So each is on a
/// thread of its own, where it keeps nothing else waiting.
fn disk_filled(
    free_space: FreeSpace,
    workspace: PathBuf,
    clock: &impl Clock,
) -> impl Future<Output = DiskFilled> {
    let look = move || {
        let (free_space, workspace) = (free_space.clone(), workspace.clone());
        tokio::task::spawn_blocking(move || free_space(&workspace))
    };
    let first = look();
    async move {
        let Ok(Some(before)) = first.await else {
            return pending().await;
        };
        loop {
            clock.sleep(LOOK_PAUSE).await;
            if let Ok(Some(left)) = look().await
                && let Some(filled) = filled(before, left)
            {
                return filled;
            }
        }
    }
}

/// Why the command is to stop, once `stop` says so or a closed path may be open.
async fn stopped_by(
    stop: impl Future<Output = Ending>,
    opened: impl Future<Output = PathBuf>,
) -> Ending {
    tokio::select! {
        biased;
        ending = stop => ending,
        path = opened => Ending::ClosedFileOpened(path),
    }
}

/// Stops the command's group: asks it to end, then kills it once bash has exited and the output has
/// closed, or after `GRACE`. Returns once bash has exited.
async fn stop_group<F>(
    bash: &mut Child,
    group: &mut Group,
    read: &mut Pin<&mut F>,
    reading: &mut Reading,
    clock: &impl Clock,
) where
    F: Future<Output = io::Result<()>>,
{
    group.ask_to_end();
    let ended = async {
        let status = bash.wait().await;
        if reading.is_open() {
            *reading = Reading::Ended(read.await);
        }
        status
    };
    tokio::select! {
        _ = ended => {}
        () = clock.sleep(GRACE) => {}
    }
    group.kill();
    // SIGKILL cannot be caught, so this returns at once, and it reaps bash. A failure here
    // leaves nothing to do: the group has already been killed.
    let _ = bash.wait().await;
    // A child that bash was forking as the kill came is in the group now that bash is gone.
    group.kill();
    group.stop_watchdog().await;
}

/// What ended the wait for bash.
enum Stop {
    Exited(io::Result<ExitStatus>),
    Stopped(Ending),
}

/// Whether the output pipe is still being read.
enum Reading {
    Open,
    Ended(io::Result<()>),
}

impl Reading {
    fn is_open(&self) -> bool {
        matches!(self, Reading::Open)
    }
}

/// Reads what is left of the output, for at most `DRAIN`.
async fn drain<F>(read: &mut Pin<&mut F>, reading: &mut Reading, clock: &impl Clock)
where
    F: Future<Output = io::Result<()>>,
{
    if reading.is_open() {
        tokio::select! {
            result = read => *reading = Reading::Ended(result),
            () = clock.sleep(DRAIN) => {}
        }
    }
}

/// The hosts that a running command has reached and was refused.
#[derive(Debug)]
pub(crate) struct NetworkSoFar {
    log: Arc<NetworkLog>,
    mask: Mask,
}

impl NetworkSoFar {
    /// They as they are now, masked like the command's output.
    pub(crate) fn now(&self) -> NetworkUse {
        let mut seen = self.log.so_far();
        self.mask.network(&mut seen);
        seen
    }
}

/// Where the output of a running command goes.
pub(crate) trait OutputSink: Send {
    /// Takes the next bytes of the output. The command is held up once its pipe is full while this
    /// waits.
    fn push(&mut self, bytes: &[u8]) -> impl Future<Output = ()> + Send;

    /// Takes what was left in the pipe when the command had ended and a wait in `push` was given
    /// up. It waits for nothing.
    fn push_last(&mut self, bytes: &[u8]);

    /// Hears that the rest of the output is lost.
    fn note_read_error(&mut self, error: &io::Error);
}

/// The output of a command that a tool call waits for.
struct CommandOutput {
    cap: OutputCap,
    live: LiveOutput,
}

impl OutputSink for CommandOutput {
    async fn push(&mut self, bytes: &[u8]) {
        self.push_last(bytes);
    }

    fn push_last(&mut self, bytes: &[u8]) {
        let shown = self.cap.push(bytes);
        self.live.push(&shown);
    }

    fn note_read_error(&mut self, error: &io::Error) {
        self.cap.note_read_error(error);
    }
}

/// Reads the pipe into `output` until every process holding its other end has closed it.
async fn read_into(pipe: &mut Receiver, output: &mut impl OutputSink) -> io::Result<()> {
    // On the heap, so the future that holds it stays small.
    let mut buffer = vec![0; 8 * 1024];
    loop {
        match pipe.read(&mut buffer).await {
            Ok(0) => return Ok(()),
            Ok(count) => output.push(&buffer[..count]).await,
            Err(error) => return Err(error),
        }
    }
}

/// Reads what is in the pipe now, and fails when that is nothing.
///
/// The pipe's own `try_read` is not enough: it says that there is nothing until the runtime has heard
/// from the system that there is something, and on a busy computer that comes later.
fn read_now(pipe: &Receiver, buffer: &mut [u8]) -> io::Result<usize> {
    Ok(rustix::io::read(pipe, buffer)?)
}

/// Takes what is in the pipe now, once the wait for its end is over. A process that the command left
/// may still write, so it takes no more than a pipe holds.
fn take_last(pipe: &Receiver, output: &mut impl OutputSink) {
    let mut buffer = vec![0; MOST_IN_A_PIPE];
    let mut taken = 0;
    // An error means that the pipe is empty for now or can't be read.
    while taken < MOST_IN_A_PIPE
        && let Ok(count @ 1..) = read_now(pipe, &mut buffer[taken..])
    {
        taken += count;
    }
    output.push_last(&buffer[..taken]);
}

/// Reads a pipe that a background job still holds and throws the bytes away, until the job
/// closes it or the read fails.
async fn discard(mut pipe: Receiver) {
    let mut buffer = vec![0; 8 * 1024];
    // Nothing is waiting for these bytes. A failed read ends the job's output early, which is
    // what the end of the call would have done anyway.
    while let Ok(1..) = pipe.read(&mut buffer).await {}
}

/// How a command in a Seatbelt sandbox ended: as its status pipe says, or, when the pipe
/// says nothing, as the sandbox's process exited, which is all there is to go on when a
/// command killed it or `sandbox-exec` refused to start.
async fn seatbelt_ending(
    status: io::Result<ExitStatus>,
    pipe: &mut Receiver,
    clock: &impl Clock,
) -> Ending {
    match EntryReport::read(&bubblewrap_run::read_all(pipe, clock).await) {
        EntryReport::Ended(EntryStatus::Exited(code)) => Ending::Exited(code),
        EntryReport::Ended(EntryStatus::Signalled(signal)) => Ending::Signalled(signal),
        EntryReport::Failed(reason) => Ending::CouldNotStart(reason),
        EntryReport::Started | EntryReport::NotStarted => exit_ending(status),
    }
}

/// How bash ended, from what waiting for it returned.
pub(crate) fn exit_ending(status: io::Result<ExitStatus>) -> Ending {
    match status {
        Ok(status) => match (status.code(), status.signal()) {
            (Some(code), _) => Ending::Exited(code),
            (None, Some(signal)) => Ending::Signalled(signal),
            (None, None) => {
                Ending::Abandoned("bash ended with neither an exit code nor a signal".into())
            }
        },
        Err(error) => Ending::Abandoned(format!("waiting for bash failed: {error}")),
    }
}

/// The process group of a command that was just started in a new group of its own, whose id is
/// its own process id.
fn group_of(child: &Child) -> Pid {
    let id = child
        .id()
        .expect("a child has an id until it has been waited for, and this one was just started");
    let id = i32::try_from(id).expect("process ids on Linux and macOS fit in an i32");
    Pid::from_raw(id)
}

/// The command's process group and its watchdog. Dropping it while the command may be running stops
/// the command.
struct Group {
    command: Pid,
    watchdog: Option<Watchdog>,
    stops: Stops,
}

/// How a group is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stops {
    /// Each process in it is asked to end. When it is dropped it is killed at once, and the watchdog
    /// kills it again and exits.
    ByItself,
    /// Only its first process is asked, and stops the others. It reaches also what has left the
    /// group, and it lets nothing go on that is paused. When the group is dropped it is asked too,
    /// since nobody could reach the others after a kill, and the watchdog kills it a moment later.
    ThroughItsFirst,
}

impl Group {
    fn ask_to_end(&self) {
        // A stopped process cannot act on SIGTERM until it is woken.
        for signal in [Signal::SIGTERM, Signal::SIGCONT] {
            match self.stops {
                Stops::ByItself => send(self.command, signal),
                Stops::ThroughItsFirst => {
                    // The one error is ESRCH: it has ended.
                    let _ = kill(self.command, signal);
                }
            }
        }
    }

    fn kill(&self) {
        send(self.command, Signal::SIGKILL);
    }

    async fn stop_watchdog(&mut self) {
        if let Some(watchdog) = self.watchdog.take() {
            watchdog.stop().await;
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(mut watchdog) = self.watchdog.take() {
            // Still set only when the run was dropped part way, so the command may be running.
            match self.stops {
                Stops::ByItself => {
                    self.kill();
                    watchdog.kill_again();
                }
                Stops::ThroughItsFirst => {
                    self.ask_to_end();
                    // It acts as if Halter had died: it asks once more, and then kills the group.
                    drop(watchdog);
                }
            }
        }
    }
}

/// A bash process that stops the command's group when Halter dies.
///
/// Its standard input is a pipe whose other end only Halter holds. When Halter dies for any
/// reason, the kernel closes that end, the script's `read` returns, and the script stops the
/// group. Dropping this does the same. When Halter writes a line to it instead, the script kills
/// the group at once. It runs in a group of its own, so stopping the command's group leaves it alone.
struct Watchdog {
    process: Child,
    group: Pid,
    // Closing it is the signal that Halter has gone. Rust opens pipes close-on-exec, and on
    // macOS before any other shell can start a process, so no command a shell starts inherits
    // this end and keeps the watchdog waiting after Halter has gone.
    alive: PipeWriter,
}

impl Watchdog {
    /// Starts the watchdog of `command_group`. The caller holds the lock `STARTING`: on macOS the
    /// watchdog could otherwise inherit the pipe on which another thread waits for its process to
    /// start, and each would wait for the other for good.
    fn start(command_group: Pid, _starting: &MutexGuard<'_, Starting>) -> io::Result<Watchdog> {
        let (input, alive) = io::pipe()?;
        let mut watchdog = Command::new("bash");
        watchdog
            .arg("-c")
            .arg(WATCHDOG_SCRIPT)
            .arg("halter-watchdog")
            .arg(command_group.as_raw().to_string())
            .arg(GRACE.as_secs().to_string())
            // The command can read the watchdog's environment, and the script needs only PATH.
            .env_clear()
            .stdin(input)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        if let Some(path) = std::env::var_os("PATH") {
            watchdog.env("PATH", path);
        }
        let process = watchdog.spawn()?;
        let group = group_of(&process);
        Ok(Watchdog {
            process,
            group,
            alive,
        })
    }

    /// Tells the watchdog, after Halter has killed the group, to kill the group once more and
    /// exit.
    ///
    /// Nothing waits for it once it is dropped: it exits as soon as its kill is sent, and the
    /// runtime reaps a child whose handle was dropped.
    fn kill_again(&mut self) {
        // A failed write means the watchdog has already gone, and with it any way to kill the
        // group again.
        let _ = self.alive.write_all(b"\n");
    }

    async fn stop(mut self) {
        send(self.group, Signal::SIGKILL);
        // The kill cannot be ignored, and waiting reaps the process.
        let _ = self.process.wait().await;
    }
}

/// Sends a signal to a process group.
fn send(group: Pid, signal: Signal) {
    // The one error that can come back is ESRCH: no process is left in the group, which is
    // what the signal was for. Halter started the group as its own user, so it is not refused.
    let _ = killpg(group, signal);
}

/// The answer of a tool beyond the shell and the edit tool, as the model reads it.
#[derive(Debug)]
pub(crate) struct KeptAnswer {
    pub(crate) text: String,
    pub(crate) bytes_left_out: u64,
    /// Where it was saved, as a path inside the session folder.
    pub(crate) output_file: Option<String>,
}

/// Where a saved output is, as a path inside the session folder.
fn path_in_session(saved: &Saved) -> Option<String> {
    match saved {
        Saved::File { name, .. } => Some(format!("{OUTPUTS_FOLDER}/{name}")),
        Saved::NoNeed | Saved::Not(_) => None,
    }
}

/// A command's output with its middle cut out, and what was saved of it.
#[derive(Debug, PartialEq, Eq)]
struct Capped {
    text: String,
    /// The lines of the command's own that are whole in `text`, but for those from the middle.
    whole_lines: String,
    bytes_left_out: u64,
    saved: Saved,
}

impl Default for Capped {
    fn default() -> Capped {
        Capped {
            text: String::new(),
            whole_lines: String::new(),
            bytes_left_out: 0,
            saved: Saved::NoNeed,
        }
    }
}

/// Keeps the start and the end of a command's output, and passes every byte to the saver.
#[derive(Debug)]
struct OutputCap {
    saver: OutputSaver,
    mask: Mask,
    ends: KeptEnds,
    read_error: Option<String>,
}

impl OutputCap {
    fn new(saver: OutputSaver, mask: Mask, ends: KeptEnds) -> OutputCap {
        OutputCap {
            saver,
            mask,
            ends,
            read_error: None,
        }
    }

    /// Takes the next bytes of the output and returns them with granted values masked, as
    /// they are kept and saved. The end of a value may be held back until the next bytes come.
    fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        let shown = self.mask.push(bytes);
        self.keep(&shown);
        shown
    }

    /// Ends the output: keeps what the mask held back, and passes it to `live` too.
    fn end(&mut self, live: &mut LiveOutput) {
        let held = self.mask.end();
        self.keep(&held);
        live.push(&held);
    }

    fn keep(&mut self, bytes: &[u8]) {
        self.saver.push(bytes);
        self.ends.push(bytes);
    }

    fn note_read_error(&mut self, error: &io::Error) {
        self.read_error = Some(format!(
            "\n[the rest of the output could not be read: {error}]"
        ));
    }

    fn finish(self) -> Capped {
        let saved = self.saver.finish();
        let shown = self.ends.shown();
        let whole_lines = shown.whole_lines();
        let Shown {
            mut text,
            left_out: bytes_left_out,
            error_lines,
            end,
        } = shown;
        if bytes_left_out > 0 {
            let line = left_out_line(bytes_left_out, &saved);
            text = format!("{text}\n{line}\n{}{end}", shown_between(&error_lines));
        }
        if let Some(note) = self.read_error {
            text.push_str(&note);
        }
        Capped {
            text,
            whole_lines,
            bytes_left_out,
            saved,
        }
    }
}

/// The line in place of the middle of an output, which says where the whole output is.
fn left_out_line(left_out: u64, saved: &Saved) -> String {
    // `{bytes}` goes in first, so a reason that happens to hold that text is left alone.
    let with_bytes = |template: &str| template.replace("{bytes}", &left_out.to_string());
    match saved {
        Saved::File {
            name, whole: true, ..
        } => with_bytes(LEFT_OUT_SAVED_LINE).replace("{file}", name),
        Saved::File {
            name,
            bytes,
            whole: false,
        } => with_bytes(LEFT_OUT_PART_SAVED_LINE)
            .replace("{saved}", &bytes.to_string())
            .replace("{file}", name),
        Saved::Not(problem) => {
            with_bytes(LEFT_OUT_NOT_SAVED_LINE).replace("{reason}", problem.reason())
        }
        // The saver makes a file for every output longer than the part kept, so this does not
        // come; if it did, the line would still be true.
        Saved::NoNeed => {
            with_bytes(LEFT_OUT_NOT_SAVED_LINE).replace("{reason}", "no file was made")
        }
    }
}

/// How long a command runs before its result says the time. From here on the wait costs enough to
/// change what the model does next, such as to set a longer time limit. The tests of real commands
/// end well before it, so no result in them depends on the speed of the machine.
const TIME_IS_SAID_FROM: Duration = Duration::from_secs(10);

/// The text the model reads: how the command, which ran for `duration`, ended, then what it
/// printed.
pub(crate) fn model_text(ending: &Ending, duration: Duration, output: &str) -> String {
    let headline = Headline { ending, duration };
    if let Ending::CouldNotStart(_) = ending {
        return headline.to_string();
    }
    let output = if output.is_empty() { NO_OUTPUT } else { output };
    format!("{headline}\n{output}")
}

/// The first line of a result. A command that ended by itself after a long time gets the time. The
/// other endings say what stopped the command, and a time limit is a time already.
struct Headline<'a> {
    ending: &'a Ending,
    duration: Duration,
}

impl Headline<'_> {
    fn time(&self) -> String {
        if self.duration < TIME_IS_SAID_FROM {
            return String::new();
        }
        format!(
            " after {}",
            duration_words::duration(self.duration.as_secs())
        )
    }
}

impl fmt::Display for Headline<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.ending {
            Ending::Exited(code) => write!(f, "exit code {code}{}", self.time()),
            Ending::Signalled(number) => {
                match Signal::try_from(*number) {
                    Ok(signal) => write!(f, "stopped by signal {}", signal.as_str())?,
                    Err(_) => write!(f, "stopped by signal {number}")?,
                }
                f.write_str(&self.time())
            }
            Ending::TimedOut(TimeLimit::Command(limit)) => {
                write!(f, "timed out after {} and was stopped", Seconds(*limit))
            }
            Ending::TimedOut(TimeLimit::PromptTime(limit)) => write!(
                f,
                "stopped after {} because the prompt's time ran out",
                Seconds(*limit)
            ),
            Ending::Cancelled => write!(f, "stopped because the prompt was cancelled"),
            Ending::CouldNotStart(reason) => write!(f, "the command could not start: {reason}"),
            Ending::Abandoned(reason) => {
                write!(
                    f,
                    "the command started and was then killed, because {reason}"
                )
            }
            Ending::ClosedFileOpened(path) => write!(
                f,
                "stopped because something else is at {} now, which the sandbox had closed",
                path.display()
            ),
            Ending::DiskFilled(filled) => write!(f, "stopped because {filled}"),
        }
    }
}

/// A duration in seconds, whole when it is whole, as in "120 s" or "0.5 s".
struct Seconds(Duration);

impl fmt::Display for Seconds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.subsec_nanos() == 0 {
            write!(f, "{} s", self.0.as_secs())
        } else {
            write!(f, "{:.1} s", self.0.as_secs_f64())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::tool::output_file::OutputLimits;

    /// Runs `command` behind the gate as `Shell::start` does, passing `startup` the way it
    /// passes Halter's `BASH_ENV`, then writes `input` to bash's input and closes it. Returns
    /// bash's exit code and its output.
    fn behind_the_gate_with(
        command: &str,
        input: &[u8],
        startup: Option<&std::path::Path>,
    ) -> (Option<i32>, String) {
        let starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let (gate, mut let_go) = io::pipe().unwrap();
        let mut bash = std::process::Command::new("bash");
        bash.arg("-c")
            .arg(GATE_SCRIPT)
            .arg("bash")
            .arg(command)
            .env_remove("BASH_ENV")
            .stdin(gate)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(startup) = startup {
            bash.arg(startup);
        }
        let mut bash = bash.spawn().unwrap();
        drop(starting);
        let_go.write_all(input).unwrap();
        drop(let_go);
        let mut output = String::new();
        let mut stdout = bash.stdout.take().unwrap();
        io::Read::read_to_string(&mut stdout, &mut output).unwrap();
        let mut stderr = String::new();
        io::Read::read_to_string(&mut bash.stderr.take().unwrap(), &mut stderr).unwrap();
        output.push_str(&stderr);
        (bash.wait().unwrap().code(), output)
    }

    fn behind_the_gate(command: &str, input: &[u8]) -> (Option<i32>, String) {
        behind_the_gate_with(command, input, None)
    }

    #[tokio::test]
    async fn a_credential_goes_to_no_later_command_when_the_one_it_was_for_does_not_start() {
        let folder = std::env::temp_dir().join(format!("halter-grant-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let outputs = OutputFolder::new(
            &folder,
            OutputLimits {
                per_call: 1000,
                per_session: 1000,
            },
        );
        // Outside a sandbox nobody can look at the repositories, so no command starts.
        let mut shell =
            Shell::new(folder.clone(), Vec::new(), outputs).watching_git(WatchedPlaces::default());
        let mut given = GivenKeys::default();
        given.add_itself("CI_TOKEN", "made-up".as_ref());
        shell.grant_next(given);
        let clock = crate::clock::ManualClock::new(jiff::Timestamp::UNIX_EPOCH);
        let (live, _pieces) = LiveOutput::channel(1);
        let limit = TimeLimit::Command(Duration::from_secs(1));
        let run = shell.run("true", 1, limit, &clock, pending(), live).await;
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(
            matches!(run.ending, Ending::CouldNotStart(_)),
            "{:?}",
            run.ending
        );
        assert_eq!(shell.given_next.take_variables(), []);
    }

    #[test]
    fn a_startup_script_runs_once_and_only_after_the_gate_opens() {
        let folder = std::env::temp_dir().join(format!("halter-gate-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let startup = folder.join("startup.sh");
        let log = folder.join("log");
        std::fs::write(&startup, format!("echo sourced >> '{}'\n", log.display())).unwrap();
        let sourced = || std::fs::read_to_string(&log).unwrap_or_default();

        behind_the_gate_with("true", b"", Some(&startup));
        let held = sourced();
        behind_the_gate_with("true", b"\n", Some(&startup));
        let let_go = sourced();
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(held, "");
        assert_eq!(let_go, "sourced\n");
    }

    #[test]
    fn a_command_that_starts_with_a_dash_or_a_plus_is_a_command_not_an_option() {
        for command in ["-x", "+x"] {
            // The line after the release would reach the command if its input were not reset.
            let (code, output) = behind_the_gate(command, b"\nleft-over\n");
            // bash 3.2, the one macOS ships, leaves out the "line 1: " that later ones print.
            assert_eq!(code, Some(127), "{output}");
            assert!(output.ends_with(&format!("{command}: command not found\n")));
        }
    }

    #[test]
    fn nothing_runs_if_the_gate_closes_unopened() {
        assert_eq!(behind_the_gate("echo ran", b""), (Some(1), String::new()));
    }

    fn plain_bash(command: &str) -> (Option<i32>, String) {
        let starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let bash = std::process::Command::new("bash")
            .arg("-c")
            .arg(command)
            .arg("bash")
            .env_remove("BASH_ENV")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(starting);
        let ran = bash.wait_with_output().unwrap();
        let mut output = String::from_utf8(ran.stdout).unwrap();
        output.push_str(&String::from_utf8(ran.stderr).unwrap());
        (ran.status.code(), output)
    }

    #[test]
    fn a_command_let_through_the_gate_runs_as_plain_bash_would_run_it() {
        let command =
            "echo \"args=$# zero=$0 line=$LINENO\"; read -r x || echo no-input; missing_x; exit 7";
        // The line after the release would reach the command if its input were not reset.
        let (code, output) = behind_the_gate(command, b"\nleft-over\n");
        assert_eq!(code, Some(7));
        assert!(output.starts_with("args=0 zero=bash line="), "{output}");
        assert!(output.contains("\nno-input\nbash: "), "{output}");
        assert!(
            output.ends_with("missing_x: command not found\n"),
            "{output}"
        );
        // The line number and the error's form differ between bash versions, so the same
        // machine's bash, run directly, is the reference.
        assert_eq!((code, output), plain_bash(command));
    }

    /// A cap whose saver has no room, so it never touches the disk and every cut output reads
    /// as not saved.
    fn cap_with_no_room() -> OutputCap {
        let limits = OutputLimits {
            per_call: 0,
            per_session: 0,
        };
        let folder = OutputFolder::new(Path::new("/nonexistent-halter-session"), limits);
        OutputCap::new(
            folder.saver(1).shown_whole_up_to(2 * KEPT_BYTES),
            Mask::default(),
            KeptEnds::default(),
        )
    }

    fn unwatched() -> CommandOutput {
        CommandOutput {
            cap: cap_with_no_room(),
            live: LiveOutput::channel(1).0,
        }
    }

    /// The line for `left_out` bytes cut from an output that `cap_with_no_room` could not save.
    fn not_saved_line(left_out: usize) -> String {
        format!(
            "[{left_out} bytes left out. The full output was not saved: the session's limit for \
             saved output is reached]"
        )
    }

    fn capped(chunks: &[&[u8]]) -> Capped {
        let mut cap = cap_with_no_room();
        for chunk in chunks {
            cap.push(chunk);
        }
        cap.finish()
    }

    /// The mask for a made-up `CI_TOKEN` granted to the session.
    fn token_mask(token: &str) -> Mask {
        let current = [(OsString::from("CI_TOKEN"), OsString::from(token))];
        crate::grant::mask_for(&["CI_TOKEN".to_owned()], &current)
    }

    #[test]
    fn debug_output_names_the_next_grant_and_hides_its_value() {
        let mut shell = Shell::new(
            PathBuf::from("/nowhere"),
            Vec::new(),
            OutputFolder::new(Path::new("/nowhere/outputs"), OutputLimits::DEFAULT),
        );
        let mut given = GivenKeys::default();
        given.add_itself("CI_TOKEN", "made-up-ci-token-0123456789".as_ref());
        shell.grant_next(given);

        let shown = format!("{shell:?}");

        assert!(shown.contains("variables: [\"CI_TOKEN\"]"), "{shown}");
        assert!(!shown.contains("made-up-ci-token"), "{shown}");
    }

    #[test]
    fn a_granted_value_is_masked_in_the_text_the_saved_file_and_the_live_output() {
        const TOKEN: &str = "made-up-ci-token-0123456789";
        let folder = std::env::temp_dir().join(format!("halter-mask-{}", std::process::id()));
        // A folder left by an earlier run would hold an old file; none is fine too.
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let outputs = OutputFolder::new(&folder, OutputLimits::DEFAULT);
        let mut cap = OutputCap::new(
            outputs.saver(1).shown_whole_up_to(2 * KEPT_BYTES),
            token_mask(TOKEN),
            KeptEnds::default(),
        );
        let (mut live, mut pieces) = LiveOutput::channel(16);
        let filler = "x".repeat(2 * KEPT_BYTES);
        let whole = format!("start {TOKEN} {filler} middle {TOKEN} {filler} end {TOKEN}");
        // Each piece but the last ends part way through a value, so the mask must carry the
        // value's start over to the next piece. Few pieces, as reads of 8 KiB would give.
        let mut cuts: Vec<usize> = whole.match_indices(TOKEN).map(|(at, _)| at + 5).collect();
        cuts.push(whole.len());
        let mut from = 0;
        for cut in cuts {
            let shown = cap.push(&whole.as_bytes()[from..cut]);
            live.push(&shown);
            from = cut;
        }
        cap.end(&mut live);
        live.finish();
        let capped = cap.finish();
        let mut watched = String::new();
        while let Ok(piece) = pieces.try_recv() {
            watched.push_str(&piece.text);
        }
        let Saved::File { name, .. } = &capped.saved else {
            panic!("the long output was not saved: {:?}", capped.saved);
        };
        let saved = std::fs::read_to_string(outputs.path().join(name)).unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        for (place, text) in [("text", &capped.text), ("live", &watched), ("file", &saved)] {
            assert!(!text.contains(TOKEN), "{place} holds the value");
            assert!(text.contains("start [CI_TOKEN]"), "{place}");
            assert!(text.ends_with("end [CI_TOKEN]"), "{place}");
        }
        assert!(saved.contains("middle [CI_TOKEN]"));
        assert!(watched.contains("middle [CI_TOKEN]"));
    }

    #[tokio::test]
    async fn bytes_that_the_runtime_has_not_heard_of_yet_are_still_read() {
        let (reader, mut writer) = io::pipe().unwrap();
        let pipe = Receiver::from_owned_fd(OwnedFd::from(reader)).unwrap();
        writer.write_all(b"late").unwrap();
        let mut output = unwatched();
        take_last(&pipe, &mut output);
        assert_eq!(output.cap.finish().text, "late");
    }

    #[test]
    fn output_up_to_twice_the_kept_size_is_kept_whole() {
        let bytes = vec![b'x'; 2 * KEPT_BYTES];

        let capped = capped(&[&bytes]);

        assert_eq!(capped.text.len(), 2 * KEPT_BYTES);
        assert_eq!(capped.bytes_left_out, 0);
    }

    #[test]
    fn the_tail_is_the_last_bytes_whatever_the_chunk_sizes() {
        let bytes: Vec<u8> = (0..3 * KEPT_BYTES + 5)
            .map(|index| b'a' + u8::try_from(index % 26).unwrap())
            .collect();
        let whole = capped(&[&bytes]);

        let in_pieces: Vec<&[u8]> = bytes.chunks(1000).collect();
        let pieces = capped(&in_pieces);

        let expected = format!(
            "{}\n{}\n{}",
            String::from_utf8_lossy(&bytes[..KEPT_BYTES]),
            not_saved_line(KEPT_BYTES + 5),
            String::from_utf8_lossy(&bytes[bytes.len() - KEPT_BYTES..])
        );
        assert_eq!(whole.text, expected);
        assert_eq!(pieces, whole);
    }

    #[test]
    fn a_nul_byte_on_either_side_of_a_cut_shows_as_the_replacement_mark() {
        let mut bytes = b"\0".to_vec();
        bytes.extend_from_slice(&vec![b'a'; 3 * KEPT_BYTES]);
        bytes.push(0);

        let capped = capped(&[&bytes]);

        assert!(capped.text.starts_with('\u{FFFD}'));
        assert!(capped.text.ends_with('\u{FFFD}'));
        assert!(!capped.text.contains('\0'));
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        // "é" is two bytes and "€" three, placed so each cut would land inside one.
        let mut bytes = vec![b'a'; KEPT_BYTES - 1];
        bytes.extend_from_slice("é".as_bytes());
        bytes.extend_from_slice(&vec![b'b'; KEPT_BYTES]);
        bytes.extend_from_slice("€".as_bytes());
        bytes.extend_from_slice(&vec![b'c'; KEPT_BYTES - 1]);

        let capped = capped(&[&bytes]);

        let head = "a".repeat(KEPT_BYTES - 1);
        let tail = "c".repeat(KEPT_BYTES - 1);
        let left_out = bytes.len() - head.len() - tail.len();
        assert_eq!(capped.bytes_left_out, left_out as u64);
        assert_eq!(
            capped.text,
            format!("{head}\n{}\n{tail}", not_saved_line(left_out))
        );
    }

    #[test]
    fn a_read_error_is_shown_after_the_output() {
        let mut cap = cap_with_no_room();
        cap.push(b"partial");
        cap.note_read_error(&io::Error::other("broken"));

        let capped = cap.finish();

        assert_eq!(
            capped.text,
            "partial\n[the rest of the output could not be read: broken]"
        );
    }

    #[test]
    fn durations_read_as_seconds() {
        assert_eq!(Seconds(Duration::from_secs(120)).to_string(), "120 s");
        assert_eq!(Seconds(Duration::from_millis(500)).to_string(), "0.5 s");
    }

    #[test]
    fn a_signal_is_named() {
        assert_eq!(
            model_text(&Ending::Signalled(9), Duration::ZERO, ""),
            "stopped by signal SIGKILL\n(no output)"
        );
        assert_eq!(
            model_text(
                &Ending::Abandoned("it was lost".into()),
                Duration::from_secs(20),
                "x"
            ),
            "the command started and was then killed, because it was lost\nx"
        );
    }

    /// Starts bash with `script` in a group of its own, and the group's watchdog. The output ends
    /// once the whole group has.
    fn watched(script: &str) -> (Child, Receiver, Watchdog) {
        let starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let (output, writer) = io::pipe().unwrap();
        let bash = Command::new("bash")
            .args(["-c", script])
            .stdin(Stdio::null())
            .stdout(writer)
            .process_group(0)
            .spawn()
            .unwrap();
        let watchdog = Watchdog::start(group_of(&bash), &starting).unwrap();
        (
            bash,
            Receiver::from_owned_fd(output.into()).unwrap(),
            watchdog,
        )
    }

    #[tokio::test]
    async fn a_watchdog_told_to_kill_again_kills_the_whole_group_at_once_and_exits() {
        // Both children start before the line that says the group is ready, so nothing forks when
        // the kill comes: on macOS a group kill can miss a child that is being forked, which
        // Halter's own kill before the watchdog's covers, and this test sends only the watchdog's.
        let (mut bash, mut output, mut watchdog) =
            watched("trap '' TERM; sleep 30 & sleep 30 & echo; wait");
        let group = group_of(&bash);
        output.read_exact(&mut [0]).await.unwrap();

        // Every process of the group ignores SIGTERM and holds the output open, so only a kill
        // of the whole group sent at once, not the forced stop 2 seconds after a polite one,
        // closes the output within the bound.
        watchdog.kill_again();
        let stopped = tokio::time::timeout(Duration::from_secs(1), async {
            read_into(&mut output, &mut unwatched()).await.unwrap();
            (
                bash.wait().await.unwrap(),
                watchdog.process.wait().await.unwrap(),
            )
        })
        .await;

        send(watchdog.group, Signal::SIGKILL);
        send(group, Signal::SIGKILL);
        let (bash, watchdog) = stopped.expect("the group should be killed and the watchdog gone");
        assert_eq!(bash.signal(), Some(Signal::SIGKILL as i32));
        assert!(watchdog.success());
    }

    #[tokio::test]
    async fn the_watchdog_stops_the_group_once_its_pipe_closes() {
        let (mut bash, mut output, watchdog) = watched("sleep 30 & sleep 30");
        let Watchdog {
            process,
            group: watchdog_group,
            alive,
        } = watchdog;

        // The end of the pipe closes as it would if Halter died.
        drop(alive);
        let mut unwatched = unwatched();
        let stopped = tokio::time::timeout(Duration::from_secs(3), async {
            read_into(&mut output, &mut unwatched).await.unwrap();
            bash.wait().await.unwrap()
        })
        .await;

        send(watchdog_group, Signal::SIGKILL);
        drop(process);
        assert_eq!(
            stopped.expect("the group should be stopped").signal(),
            Some(Signal::SIGTERM as i32)
        );
    }

    #[test]
    fn what_a_command_asked_of_a_server_is_recorded_with_no_part_of_a_granted_value() {
        let names = ["DOOR_CODE".to_owned(), "ACCOUNT".to_owned()];
        let current = [
            ("DOOR_CODE", "made-up?code-0123"),
            ("ACCOUNT", "made-up-tenant-42"),
        ];
        let current = current.map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let mut seen = NetworkUse {
            with_keys: vec![KeyRequests {
                server: "made-up-tenant-42.shop.example".to_owned(),
                method: "GET".to_owned(),
                requests: 2,
                statuses: vec![200],
                paths: vec![
                    "/login/made-up?code-0123?next=home".to_owned(),
                    format!("/{}", "a".repeat(PATH_CHARACTERS)),
                ],
            }],
            ..NetworkUse::default()
        };
        make_recordable(&mut seen, &crate::grant::mask_for(&names, &current));
        let asked = &seen.with_keys[0];
        assert_eq!(asked.server, "[ACCOUNT].shop.example");
        assert_eq!(asked.paths[0], "/login/[DOOR_CODE]");
        assert_eq!(asked.paths[1].len(), PATH_CHARACTERS);
    }
}
