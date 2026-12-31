//! The `halter` command: reads the command line, runs the command and turns its outcome into an
//! exit status.

mod acp;
mod adapter;
mod additions;
mod advisor_setup;
mod apple_tools;
mod checkpoint_setup;
mod closed_session;
mod command_words;
mod credential_warning;
mod credentials;
mod drive;
mod earlier_session;
mod edit_entry;
mod editor_questions;
mod environment_names;
mod exit;
mod explorer_setup;
mod extensions_setup;
mod file_picker;
mod gate_environment;
mod gate_verdicts;
mod git_watch_entry;
mod github_app;
mod github_grant;
mod github_repositories;
mod github_setup;
mod github_sign_in;
mod grant_warning;
mod halter_home;
mod held_prompts;
mod hook_page;
mod hook_scripts;
mod hooks;
mod hosted_servers;
mod hub_work;
mod inherited_files;
mod inspect;
mod inspector_setup;
mod install_facts;
mod job_numbers;
mod keep_awake;
mod kept_model;
mod key_in_word;
mod key_test;
mod listed_hooks;
mod listed_servers;
mod listed_skills;
mod local_models;
mod local_run;
mod mcp;
mod mcp_list;
mod mcp_pages;
mod mcp_review;
mod mcp_servers;
mod meter;
mod meter_line;
mod model_catalog;
mod model_change;
mod model_choices;
mod model_entry;
mod models_command;
mod models_here;
mod new_session;
mod note_proposals;
mod notes;
mod notes_setup;
mod only_local;
mod open_models;
mod os_sandbox;
mod output;
mod own_runtime;
mod page_command;
mod page_lines;
#[cfg(target_os = "linux")]
mod pass_on;
mod pasted_key;
mod pins_file;
mod policy_file;
mod policy_profiles;
mod policy_settings;
mod price_list;
mod private_process;
mod program_entry;
mod project_notes;
mod prompt_text;
#[cfg(target_os = "linux")]
mod proxy_bridge;
mod reader_entry;
mod recall_answers;
mod receipt_text;
mod report;
mod report_markdown;
mod report_text;
mod restore_entry;
mod resume;
mod resumed_skills;
mod review_place;
mod review_verdicts;
mod reviewer_choice;
mod rewind;
mod run;
mod sandbox_choice;
#[cfg(target_os = "linux")]
mod sandbox_entry;
#[cfg(target_os = "macos")]
mod sandbox_members;
mod sandbox_pause;
mod sandboxed_hook;
mod sandboxed_server;
#[cfg(target_os = "macos")]
mod seatbelt_entry;
#[cfg(target_os = "linux")]
mod served_ports;
mod server_config;
mod server_review;
mod server_setup;
mod session_hooks;
mod show_setup;
#[cfg(target_os = "linux")]
mod shown_ports;
mod signals;
mod skill_commands;
mod skill_copies;
mod skill_page;
mod skills_here;
mod skills_list;
mod skills_review;
mod skills_setup;
mod snapshot_entry;
mod standing;
mod start_warnings;
mod stored_keys;
mod text_log;
mod typed_answer;
mod ui;
mod view_setup;
mod web_search_setup;
mod when_asked_choice;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::profile::ModelSettings;

use crate::exit::Outcome;
use crate::models_command::ModelsCommand;
use crate::output::OutputForm;
use crate::sandbox_choice::SandboxChoice;
use crate::skills_review::ToShow;
use crate::when_asked_choice::WhenAskedChoice;

/// The commit the binary was built from, or "unknown". Set by `build.rs`.
const COMMIT: &str = env!("HALTER_COMMIT");

/// Whether the source differed from that commit when it was built. Set by `build.rs`.
const DIRTY: bool = matches!(env!("HALTER_DIRTY").as_bytes(), b"true");

/// Halter, an open-source agent harness. With no command, it opens a session in the terminal.
#[derive(Parser)]
#[command(name = "halter", version = version_line(), args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    open: OpenArgs,
}

/// What `halter` with no command takes: the flags of `halter run` with the profile optional, and
/// one for the mouse.
#[derive(Args)]
struct OpenArgs {
    /// Open an earlier session again, by its id. With no id, pick one from a list of the
    /// workspace's sessions. The profile, the sandbox and the workspace stay the session's own
    #[arg(
        long,
        value_name = "SESSION",
        num_args = 0..=1,
        conflicts_with_all = ["profile", "model", "base_url", "sandbox", "read_only"]
    )]
    #[expect(
        clippy::option_option,
        reason = "clap tells a missing flag, a bare flag and a flag with a value apart this way"
    )]
    resume: Option<Option<String>>,
    /// Where the tools work. With `--resume`, whose sessions are listed
    #[arg(long, value_name = "DIR", default_value = ".")]
    workspace: PathBuf,
    #[command(flatten)]
    session: NewSessionArgs,
    /// Who answers when the gate stops a command: ask, refuse, allow, review or review,refuse
    /// [default: the policy file's `when_asked`, or ask]
    #[arg(long, value_enum, value_name = "WHO")]
    when_asked: Option<WhenAskedChoice>,
    /// Leave the mouse to the terminal, so dragging selects text; the wheel then no longer
    /// scrolls the conversation.
    #[arg(long)]
    no_mouse: bool,
}

/// The flags for a new session that stays open.
#[derive(Args)]
struct NewSessionArgs {
    /// The profile to use [default: `$HALTER_HOME/profile.toml`, or `~/.halter/profile.toml`]
    #[arg(long, value_name = "FILE")]
    profile: Option<PathBuf>,
    /// Replace the profile's model id.
    #[arg(long, value_name = "ID")]
    model: Option<String>,
    /// Replace the profile's endpoint.
    #[arg(long, value_name = "URL")]
    base_url: Option<String>,
    /// Where session folders go [default: `$HALTER_HOME/sessions`, or `~/.halter/sessions`]
    #[arg(long, value_name = "DIR")]
    session_dir: Option<PathBuf>,
    /// Which sandbox holds the commands [default: the policy file's `sandbox`, or `os`]
    #[arg(long, value_enum, value_name = "SANDBOX")]
    sandbox: Option<SandboxChoice>,
    /// Pass the credential in the variable NAME to the commands whose call lists it, in the
    /// `os` setting. Give it once per credential
    #[arg(long = "grant", value_name = "NAME")]
    grant: Vec<String>,
    /// Keep commands and edits from changing anything in the workspace, in the `os` setting.
    /// They can still write the session's temporary folder and the project's folder for pages
    #[arg(long)]
    read_only: bool,
    /// Take no checkpoints of the workspace, so no change in it can be undone afterwards
    #[arg(long)]
    no_checkpoints: bool,
    #[command(flatten)]
    caps: CapArgs,
}

/// What `halter acp` takes: the flags for each session the editor opens.
#[derive(Args)]
struct AcpArgs {
    #[command(flatten)]
    session: NewSessionArgs,
    /// Who answers when the gate stops a command: ask, refuse, allow, review or review,refuse.
    /// With ask, the editor asks you [default: the policy file's `when_asked`, else ask]
    #[arg(long, value_enum, value_name = "WHO")]
    when_asked: Option<WhenAskedChoice>,
    /// Say that a person answers in this editor. Halter then also asks there whether to allow a
    /// new host, turn on web search or open an address nobody gave. Without it these are refused,
    /// since an editor can be set to say yes to everything
    #[arg(long)]
    person_answers: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Start a session on a prompt.
    Run(RunArgs),
    /// Carry on a session, or give it its next prompt.
    Resume(ResumeArgs),
    /// Take a session back to an earlier point, with the files its commands and edits changed.
    Rewind(RewindArgs),
    /// Have a model try the work of a finished session against what you asked for, and print each
    /// fault with the command that shows it. It puts back what it changes, and tells the session
    /// nothing.
    Inspect(InspectArgs),
    /// Let an editor run Halter, over the Agent Client Protocol. The editor starts this and
    /// talks to it on standard input and output.
    Acp(AcpArgs),
    /// Show what each model call of a session used and cost, and whether the cache held.
    Meter(MeterArgs),
    /// Print the report on a session as Markdown: what you asked, what the check said, what changed
    /// and what needs a look.
    Report(ReportArgs),
    /// List your notes about a project: the ones that wait for your yes and the kept ones, which
    /// new sessions in it are sent.
    Notes(NotesArgs),
    /// List the models that are ready, pick the one of new sessions, get an open model or delete one.
    Models(ModelsArgs),
    /// List the MCP servers in your policy file, and look at one before you approve it.
    Mcp(McpArgs),
    /// List the hooks in your policy file, and look at each script before you approve it.
    Hooks,
    /// List the skills a project's sessions can get, and read and approve new ones.
    Skills(SkillsArgs),
    /// Print the gate's verdict on each command read from standard input, one JSON string per
    /// line. For measuring the gate.
    #[command(hide = true)]
    GateVerdicts,
    /// Put each command read from standard input, one per line, to the reviewer a profile
    /// names, and print its answer. For measuring reviewers; it calls the model.
    #[command(hide = true)]
    ReviewVerdicts(ReviewVerdictsArgs),
    /// Put each question read from standard input, one per line, to a model that sees a recorded
    /// session whole or compacted, and print its answer. For measuring what a compaction keeps; it
    /// calls the model.
    #[command(hide = true)]
    RecallAnswers(RecallAnswersArgs),
    /// Take one step of an edit inside the session's sandbox. Halter starts this; a person
    /// never does.
    #[command(hide = true)]
    EditEntry,
    /// Read one picture or document of a stranger. Halter starts this; a person never does.
    #[command(hide = true)]
    ReaderEntry,
    /// Put files back inside the session's sandbox, one step at a time. Halter starts this; a
    /// person never does.
    #[command(hide = true)]
    RestoreEntry,
    /// Look at the settings and hooks of the project's Git repositories inside the session's
    /// sandbox, or undo what a command added to them. Halter starts this; a person never does.
    #[command(hide = true)]
    GitWatchEntry,
    /// Do one job on the project's checkpoint store. Halter starts this; a person never does.
    #[command(hide = true)]
    SnapshotEntry(snapshot_entry::SnapshotEntryArgs),
    /// Run one command inside a Linux sandbox. bubblewrap starts this; a person never does.
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    SandboxEntry(SandboxEntryArgs),
    /// Run the program of a server inside its sandbox. Halter starts this; a person never does.
    #[command(hide = true)]
    ProgramEntry(program_entry::ProgramEntryArgs),
    /// Try the sandbox and then run a model's program in it. Halter starts this; a person never
    /// does.
    #[command(hide = true)]
    ModelEntry(model_entry::ModelEntryArgs),
    /// Run one command under a macOS sandbox profile. `sandbox-exec` starts this; a person
    /// never does.
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    SeatbeltEntry(SeatbeltEntryArgs),
}

/// What the hidden macOS sandbox mode takes.
#[cfg(target_os = "macos")]
#[derive(Args)]
struct SeatbeltEntryArgs {
    /// How long, in milliseconds, the processes get between the polite stop and the kill.
    #[arg(long, value_name = "MS")]
    grace_ms: u64,
    /// The file number of the pipe that takes how bash ended.
    #[arg(long, value_name = "FD")]
    status_fd: i32,
    #[command(flatten)]
    pause: sandbox_pause::PauseNumbers,
    #[command(flatten)]
    lists: sandbox_pause::ListNumbers,
    #[command(flatten)]
    members: sandbox_members::MemberNumbers,
    /// The arguments for bash, after `--`.
    #[arg(last = true)]
    bash_arguments: Vec<std::ffi::OsString>,
}

/// What the hidden reviewer measuring mode takes.
#[derive(Debug, Args)]
struct ReviewVerdictsArgs {
    /// The reviewer's profile.
    #[arg(long, value_name = "FILE")]
    profile: PathBuf,
    /// The reviewer's instructions, in place of Halter's own.
    #[arg(long, value_name = "FILE")]
    instructions: Option<PathBuf>,
    /// How the request says why Halter stopped the command. A reason asks for a one-word answer
    /// Halter's own instructions don't give, so it needs `--instructions`.
    #[arg(
        long,
        value_enum,
        default_value = "step-named",
        requires_if("reason", "instructions")
    )]
    request_form: review_verdicts::RequestFormChoice,
}

/// What the hidden mode that measures compaction takes.
#[derive(Debug, Args)]
struct RecallAnswersArgs {
    /// The profile of the model that answers. Its `[compaction]` table sets the limit.
    #[arg(long, value_name = "FILE")]
    profile: PathBuf,
    /// The folder with a folder for each recorded session. The results that leave the view are
    /// saved there.
    #[arg(long, value_name = "FOLDER")]
    sessions: PathBuf,
}

/// What `halter inspect` takes.
#[derive(Args)]
struct InspectArgs {
    /// The session whose work to try. It must be closed [default: the last one in the workspace]
    session: Option<String>,
    #[command(flatten)]
    told: ToldArgs,
    /// The folder whose last session to take, when you name none.
    #[arg(long, value_name = "DIR", default_value = ".")]
    workspace: PathBuf,
    /// The profile of the model that inspects [default: the session's own model]
    #[arg(long, value_name = "FILE")]
    profile: Option<PathBuf>,
    /// Replace the profile's endpoint.
    #[arg(long, value_name = "URL", requires = "profile")]
    base_url: Option<String>,
    /// The inspector's instructions, in place of Halter's own.
    #[arg(long, value_name = "FILE")]
    instructions: Option<PathBuf>,
    /// Which sandbox holds the commands [default: the policy file's `sandbox`, or `os`]
    #[arg(long, value_enum, value_name = "SANDBOX")]
    sandbox: Option<SandboxChoice>,
    /// Who would answer for a command that the gate stops. Nobody is asked here and it is refused.
    /// Only with refuse and no sandbox does a command run that Halter can't read [default: the
    /// policy file's `when_asked`, or wait]
    #[arg(long, value_enum, value_name = "WHO")]
    when_asked: Option<WhenAskedChoice>,
    /// Take no checkpoints, so what the inspector changes is named and not put back. For
    /// measuring only.
    #[arg(long, hide = true, requires = "changes")]
    no_checkpoints: bool,
    /// Where session folders go [default: `$HALTER_HOME/sessions`, or `~/.halter/sessions`]
    #[arg(long, value_name = "DIR")]
    session_dir: Option<PathBuf>,
    /// A plain log for a person, or one JSON event per line.
    #[arg(long, value_enum, default_value_t = OutputForm::Text)]
    output: OutputForm,
    #[command(flatten)]
    caps: CapArgs,
}

/// For measuring the inspector: the files that tell of finished work whose session isn't on this
/// machine. With them, the session is the path of its record, and its work lies in the workspace.
#[derive(Debug, Args)]
struct ToldArgs {
    /// What that session changed, as a diff.
    #[arg(long, value_name = "FILE", hide = true, requires_all = ["session", "files_before"])]
    changes: Option<PathBuf>,
    /// The files that were there before it, one path from the folder per line.
    #[arg(long, value_name = "FILE", hide = true, requires = "changes")]
    files_before: Option<PathBuf>,
}

/// What the hidden sandbox mode takes.
#[cfg(target_os = "linux")]
#[derive(Args)]
struct SandboxEntryArgs {
    /// How long, in milliseconds, the processes get between the polite stop and the kill.
    #[arg(long, value_name = "MS")]
    grace_ms: u64,
    /// The file number of the pipe that takes how bash ended.
    #[arg(long, value_name = "FD")]
    status_fd: i32,
    /// The file number of the pipe Halter closes to ask for a stop.
    #[arg(long, value_name = "FD")]
    stop_fd: i32,
    #[command(flatten)]
    pause: sandbox_pause::PauseNumbers,
    /// The loopback port inside the sandbox that leads to the proxy, when there is one.
    #[arg(long, value_name = "PORT")]
    bridge_port: Option<u16>,
    /// Standard input holds the listeners for the ports that the command serves.
    #[arg(long)]
    serves_ports: bool,
    /// Lead the ports that background jobs serve into the sandbox.
    #[arg(long)]
    job_ports: bool,
    /// The command to run with bash.
    command: String,
}

/// What `halter meter` takes.
#[derive(Args)]
struct MeterArgs {
    /// The session to show. It may still be running.
    session_id: String,
    /// Where session folders go [default: `$HALTER_HOME/sessions`, or `~/.halter/sessions`]
    #[arg(long, value_name = "DIR")]
    session_dir: Option<PathBuf>,
}

/// What `halter report` takes.
#[derive(Args)]
struct ReportArgs {
    /// The session to report on. It may still be running.
    session_id: String,
    /// Where session folders go [default: `$HALTER_HOME/sessions`, or `~/.halter/sessions`]
    #[arg(long, value_name = "DIR")]
    session_dir: Option<PathBuf>,
}

/// What `halter notes` takes.
#[derive(Args)]
struct NotesArgs {
    /// The project's folder.
    #[arg(long, value_name = "DIR", default_value = ".")]
    workspace: PathBuf,
}

/// What `halter models` takes: nothing to list the models, or what to do with one.
#[derive(Args)]
struct ModelsArgs {
    #[command(subcommand)]
    command: Option<ModelsCommand>,
}

/// What `halter mcp` takes: nothing to list the servers, or a server to look at.
#[derive(Args)]
struct McpArgs {
    #[command(subcommand)]
    command: Option<McpCommand>,
}

#[derive(Subcommand)]
enum McpCommand {
    /// Show a server's files, settings and tools, and approve it. Sessions use a server only as
    /// you approved it, and it needs a new yes after any change.
    Review {
        /// The server's name in the policy file, as in `[mcp.NAME]`.
        name: String,
    },
}

/// What `halter skills` takes.
#[derive(Args)]
struct SkillsArgs {
    /// The project's folder.
    #[arg(long, value_name = "DIR", default_value = ".", global = true)]
    workspace: PathBuf,
    #[command(subcommand)]
    command: Option<SkillsCommand>,
}

/// What can be done with the skills beside listing them.
#[derive(Subcommand)]
enum SkillsCommand {
    /// Read each skill that needs a review, and say whether Halter may use it. It needs a
    /// terminal.
    Review {
        /// Only the skill of this name, also when you approved it before.
        name: Option<String>,
    },
    /// Read a skill that comes with Halter, such as browser-check, and say whether Halter may use
    /// it. It needs a terminal.
    Add {
        /// The skill's name.
        name: String,
    },
}

/// What `halter rewind` takes.
#[derive(Args)]
struct RewindArgs {
    /// The session to rewind.
    session_id: String,
    /// Print the lines of the session's record it can go back to, the latest first
    #[arg(long, required_unless_present = "to", conflicts_with = "to")]
    list: bool,
    /// Go back to this line, one that `--list` prints
    #[arg(long, value_name = "LINE")]
    to: Option<u64>,
    /// Print what the rewind would do, and change nothing
    #[arg(long, requires = "to")]
    preview: bool,
    #[command(flatten)]
    what: RewindWhat,
    /// Where session folders go [default: `$HALTER_HOME/sessions`, or `~/.halter/sessions`]
    #[arg(long, value_name = "DIR")]
    session_dir: Option<PathBuf>,
}

/// What `halter rewind` takes back: the files and the conversation, unless a flag says otherwise.
#[derive(Args)]
struct RewindWhat {
    /// Take back the conversation and leave the files as they are
    #[arg(long, requires = "to", conflicts_with = "files")]
    conversation: bool,
    /// Put the files back and leave the conversation as it is
    #[arg(long, requires = "to")]
    files: bool,
    #[command(flatten)]
    also: RewindAlso,
}

/// The files that `halter rewind` leaves alone unless a flag asks for them.
#[derive(Args)]
struct RewindAlso {
    /// Put back what changed while a command was cut off too, whoever changed it
    #[arg(long, requires = "to", conflicts_with = "conversation")]
    include_interrupted: bool,
    /// Put back what changed between two calls while a background job ran too, whoever changed it
    #[arg(long, requires = "to", conflicts_with = "conversation")]
    with_job_changes: bool,
}

/// What `halter resume` takes.
#[derive(Args)]
struct ResumeArgs {
    /// The session to carry on.
    session_id: String,
    /// The session's next prompt, once its last one has ended, or "-" to read it from standard
    /// input. Leave it out to finish a prompt that was cut off.
    prompt: Option<String>,
    /// Who answers when the gate stops a command from here on: wait, refuse, allow, review or
    /// review,refuse [default: the policy file's `when_asked`, or wait]
    #[arg(long, value_enum, value_name = "WHO")]
    when_asked: Option<WhenAskedChoice>,
    /// Pass the credential in the variable NAME to the commands whose call lists it, in the
    /// `os` setting. Give it once per credential
    #[arg(long = "grant", value_name = "NAME")]
    grant: Vec<String>,
    /// Run the command the session waits on, once. CALL is the id its last line names
    #[arg(long, value_name = "CALL", conflicts_with = "refuse")]
    allow: Option<String>,
    /// Don't run the command the session waits on. CALL is the id its last line names
    #[arg(long, value_name = "CALL")]
    refuse: Option<String>,
    /// Take no checkpoints of the workspace, so no change in it can be undone afterwards
    #[arg(long)]
    no_checkpoints: bool,
    #[command(flatten)]
    common: CommonArgs,
}

/// What `halter run` takes.
#[derive(Args)]
struct RunArgs {
    /// What the agent should do, or "-" to read it from standard input.
    prompt: String,
    /// The profile to use.
    #[arg(long, value_name = "FILE")]
    profile: PathBuf,
    /// Replace the profile's model id.
    #[arg(long, value_name = "ID")]
    model: Option<String>,
    /// Replace the profile's endpoint.
    #[arg(long, value_name = "URL")]
    base_url: Option<String>,
    /// Where the tools work.
    #[arg(long, value_name = "DIR", default_value = ".")]
    workspace: PathBuf,
    /// Which sandbox holds the commands [default: the policy file's `sandbox`, or `os`]
    #[arg(long, value_enum, value_name = "SANDBOX")]
    sandbox: Option<SandboxChoice>,
    /// Who answers when the gate stops a command: wait, refuse, allow, review or review,refuse
    /// [default: the policy file's `when_asked`, or wait]
    #[arg(long, value_enum, value_name = "WHO")]
    when_asked: Option<WhenAskedChoice>,
    /// Pass the credential in the variable NAME to the commands whose call lists it, in the
    /// `os` setting. Give it once per credential
    #[arg(long = "grant", value_name = "NAME")]
    grant: Vec<String>,
    /// Keep commands and edits from changing anything in the workspace, in the `os` setting.
    /// They can still write the session's temporary folder
    #[arg(long)]
    read_only: bool,
    /// Take no checkpoints of the workspace, so no change in it can be undone afterwards
    #[arg(long)]
    no_checkpoints: bool,
    #[command(flatten)]
    common: CommonArgs,
}

/// The flags `run` and `resume` share.
#[derive(Args)]
struct CommonArgs {
    /// Where session folders go [default: `$HALTER_HOME/sessions`, or `~/.halter/sessions`]
    #[arg(long, value_name = "DIR")]
    session_dir: Option<PathBuf>,
    /// A plain log for a person, or one JSON event per line.
    #[arg(long, value_enum, default_value_t = OutputForm::Text)]
    output: OutputForm,
    /// A command that tells good work from bad, such as "make test". Halter runs it before the
    /// work and each time the model says it is done, and sends a failure back up to 3 times.
    /// Only an exit code of 0 is a pass. It runs several times, so it must be safe to repeat
    #[arg(long, value_name = "CMD", value_parser = check_command)]
    check: Option<String>,
    #[command(flatten)]
    caps: CapArgs,
}

/// Reads the value of `--check`.
fn check_command(text: &str) -> Result<String, &'static str> {
    if text.trim().is_empty() {
        return Err("it names no command");
    }
    Ok(text.to_owned())
}

/// The most model calls a prompt may make when neither the flag nor the profile says. In 603
/// benchmark sessions that finished by themselves the longest took 143, and none of the 38 that
/// a cap of 150 stopped was repeating itself. A model that does loop still ends here.
const DEFAULT_MAX_TURNS: u32 = 400;

/// The caps every command that runs prompts takes.
#[derive(Args)]
struct CapArgs {
    /// The most model calls the prompt may make. Without it, the profile's `max_turns` applies,
    /// or 400 when the profile names none.
    #[arg(long, value_name = "N")]
    max_turns: Option<u32>,
    /// The most seconds the prompt may run in this process.
    #[arg(long, value_name = "N", default_value_t = 7200)]
    max_seconds: u64,
    /// The most the session may spend, in US dollars. Needs prices in the profile.
    #[arg(long, value_name = "USD")]
    max_cost_usd: Option<f64>,
    /// How many minutes to keep trying a model that can't be reached, once five attempts have
    /// failed. Without it, `halter run` and `halter resume` don't wait. The terminal UI and an
    /// editor go by `wait_for_model_minutes` in your policy file, or 60.
    #[arg(long, value_name = "N")]
    wait_for_model_minutes: Option<u32>,
}

/// The version and the source it was built from, such as `0.1.0 (commit 2f1e…, dirty)`.
fn version_line() -> String {
    let dirty = if DIRTY { ", dirty" } else { "" };
    format!("{} (commit {COMMIT}{dirty})", env!("CARGO_PKG_VERSION"))
}

/// Runs the hidden sandbox mode.
#[cfg(target_os = "linux")]
fn enter_sandbox(args: &SandboxEntryArgs) -> ExitCode {
    let grace = std::time::Duration::from_millis(args.grace_ms);
    let pipes = sandbox_entry::PipeNumbers {
        status: args.status_fd,
        stop: args.stop_fd,
        pause: args.pause,
    };
    let ways = sandbox_entry::WaysThrough {
        bridge_port: args.bridge_port,
        serves_ports: args.serves_ports,
        job_ports: args.job_ports,
    };
    sandbox_entry::sandbox_entry(&args.command, grace, ways, pipes)
}

/// Runs the hidden macOS sandbox mode.
#[cfg(target_os = "macos")]
fn enter_seatbelt(args: &SeatbeltEntryArgs) -> ExitCode {
    let grace = std::time::Duration::from_millis(args.grace_ms);
    seatbelt_entry::seatbelt_entry(
        &args.bash_arguments,
        grace,
        args.status_fd,
        args.pause,
        args.lists,
        args.members,
    )
}

/// Runs `command` when it is a hidden mode whose output is its reply to Halter, and returns how it
/// ended. None for every other command.
fn answer_halter(command: &Command) -> Option<ExitCode> {
    if let Command::EditEntry = command {
        return Some(edit_entry::edit_entry());
    }
    if let Command::ReaderEntry = command {
        return Some(reader_entry::reader_entry());
    }
    if let Command::RestoreEntry = command {
        return Some(restore_entry::restore_entry());
    }
    if let Command::GitWatchEntry = command {
        return Some(git_watch_entry::git_watch_entry());
    }
    if let Command::SnapshotEntry(args) = command {
        return Some(snapshot_entry::snapshot_entry(args));
    }
    None
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // This mode's standard error is bubblewrap's, which Halter reads only for why a sandbox
    // never started, so it skips the last line every other command prints there.
    #[cfg(target_os = "linux")]
    if let Some(Command::SandboxEntry(args)) = &cli.command {
        return enter_sandbox(args);
    }
    // This mode's standard error is the program's, read for why it ended.
    if let Some(Command::ProgramEntry(args)) = &cli.command {
        return program_entry::program_entry(args);
    }
    // So is this one's.
    if let Some(Command::ModelEntry(args)) = &cli.command {
        return model_entry::model_entry(args);
    }
    // Halter reads the output of these as their reply, so they skip that last line too.
    if let Some(ended) = cli.command.as_ref().and_then(answer_halter) {
        return ended;
    }
    // This mode's standard error is the command's, so it skips that last line too.
    #[cfg(target_os = "macos")]
    if let Some(Command::SeatbeltEntry(args)) = &cli.command {
        return enter_seatbelt(args);
    }
    let ready =
        inherited_files::close_inherited(&[]).and_then(|()| private_process::make_private());
    let outcome = match ready {
        Err(problem) => Outcome::CannotRun(problem),
        Ok(()) => match cli.command {
            Some(Command::Run(args)) => run::run(args),
            Some(Command::Resume(args)) => resume::resume(args),
            Some(Command::Rewind(args)) => rewind::rewind(&args),
            Some(Command::Acp(args)) => acp::acp(args),
            Some(Command::Meter(args)) => meter::meter(args),
            Some(Command::Report(args)) => report::report(args),
            Some(Command::Notes(args)) => notes::notes(&args.workspace),
            Some(Command::Mcp(McpArgs { command: None })) => mcp::mcp(),
            Some(Command::Mcp(McpArgs {
                command: Some(McpCommand::Review { name }),
            })) => mcp::mcp_review(&name),
            Some(Command::Models(ModelsArgs { command })) => models_command::models(command),
            Some(Command::Hooks) => hooks::hooks(),
            Some(Command::Skills(args)) => match args.command {
                None => skills_list::list_skills(&args.workspace),
                Some(SkillsCommand::Review { name }) => {
                    let to_show = name.as_deref().map_or(ToShow::Waiting, ToShow::Named);
                    skills_review::review_skills(&args.workspace, to_show)
                }
                Some(SkillsCommand::Add { name }) => {
                    skills_review::review_skills(&args.workspace, ToShow::BuiltIn(&name))
                }
            },
            Some(Command::GateVerdicts) => gate_verdicts::gate_verdicts(),
            Some(Command::ReviewVerdicts(args)) => review_verdicts::review_verdicts(
                &args.profile,
                args.instructions.as_deref(),
                args.request_form.into(),
            ),
            Some(Command::RecallAnswers(args)) => {
                recall_answers::recall_answers(&args.profile, &args.sessions)
            }
            Some(Command::Inspect(args)) => inspect::inspect(args),
            Some(Command::EditEntry) => {
                Outcome::Bug("the edit mode is handled before this".to_owned())
            }
            Some(Command::ReaderEntry) => {
                Outcome::Bug("the reader mode is handled before this".to_owned())
            }
            Some(Command::RestoreEntry) => {
                Outcome::Bug("the restore mode is handled before this".to_owned())
            }
            Some(Command::GitWatchEntry) => {
                Outcome::Bug("the git watch mode is handled before this".to_owned())
            }
            Some(Command::SnapshotEntry(_)) => {
                Outcome::Bug("the snapshot mode is handled before this".to_owned())
            }
            Some(Command::ProgramEntry(_)) => {
                Outcome::Bug("the program mode is handled before this".to_owned())
            }
            Some(Command::ModelEntry(_)) => {
                Outcome::Bug("the model mode is handled before this".to_owned())
            }
            #[cfg(target_os = "linux")]
            Some(Command::SandboxEntry(_)) => {
                Outcome::Bug("the sandbox mode is handled before this".to_owned())
            }
            #[cfg(target_os = "macos")]
            Some(Command::SeatbeltEntry(_)) => {
                Outcome::Bug("the sandbox mode is handled before this".to_owned())
            }
            None => ui::open(cli.open),
        },
    };
    let (status, last_line) = outcome.status_and_last_line();
    exit::print_last_line(&last_line);
    github_grant::finish_renewals();
    ExitCode::from(status)
}

impl CapArgs {
    /// The caps the flags give, with the turn cap `model` names and the wait for a
    /// model that suits the `person` when no flag gives them.
    fn limits(&self, model: &ModelSettings, policy: &Policy, person: &PersonAt) -> Limits {
        Limits {
            max_turns: self
                .max_turns
                .or(model.max_turns)
                .unwrap_or(DEFAULT_MAX_TURNS),
            max_seconds: self.max_seconds,
            max_cost_usd: self.max_cost_usd,
            wait_for_model_minutes: self.wait_for_model(policy, person),
        }
    }

    /// How many minutes a session waits for a model that can't be reached. A run with nobody at
    /// it ends by itself, so the policy file alone never holds one up.
    fn wait_for_model(&self, policy: &Policy, person: &PersonAt) -> u32 {
        let unasked = match person {
            PersonAt::Nowhere => 0,
            PersonAt::Terminal | PersonAt::Editor(_) | PersonAt::PerhapsEditor(_) => {
                policy.wait_for_model()
            }
        };
        self.wait_for_model_minutes.unwrap_or(unasked)
    }
}

/// This build, as the record names it.
fn build_info() -> BuildInfo {
    BuildInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: COMMIT.to_owned(),
        dirty: DIRTY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_session_with_a_person_at_it_waits_for_a_model_unasked() {
        let policy = |minutes| Policy {
            wait_for_model_minutes: minutes,
            ..Policy::default()
        };
        let editor = PersonAt::PerhapsEditor("Zed".to_owned());
        for (flags, person, in_the_file, minutes) in [
            (&[][..], &PersonAt::Nowhere, Some(30), 0),
            (&[], &PersonAt::Terminal, None, 60),
            (&[], &PersonAt::Terminal, Some(30), 30),
            (&[], &editor, Some(0), 0),
            (
                &["--wait-for-model-minutes", "5"],
                &PersonAt::Nowhere,
                None,
                5,
            ),
            (
                &["--wait-for-model-minutes", "0"],
                &PersonAt::Terminal,
                Some(30),
                0,
            ),
        ] {
            let cli = Cli::parse_from(["halter"].iter().chain(flags));
            let waits = cli
                .open
                .session
                .caps
                .wait_for_model(&policy(in_the_file), person);
            assert_eq!(waits, minutes, "{flags:?} {person:?} {in_the_file:?}");
        }
    }
}
