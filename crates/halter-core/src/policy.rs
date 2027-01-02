//! The user's policy file and the project's rule file, read once when a session starts.
//!
//! The user's file lives in Halter's home folder, outside every workspace, and can allow hosts,
//! pass variables, hide paths, widen the writable folders of a project and say who answers a
//! call that needs a decision. The project's file lives inside the workspace, where the agent
//! works, so it may only add rules.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::OFlag;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::grant_use::GrantUse;
use crate::held_key::LoginHeader;
use crate::host_rule::{check_host, is_public_host};
use crate::key_reach::KeyRule;
use crate::key_server::KeyServer;
use crate::manifest::Credit;
use crate::profile::{is_variable_name, type_problem};
use crate::sandbox::changeable_link::follow_unchangeable;
use crate::sandbox::stand_in::is_left_stand_in;
use crate::sandbox_setting::SandboxSetting;
use crate::sha256::sha256_hex;
use crate::when_asked::WhenAsked;

mod changed_text;
mod extension_settings;
mod name_list;
mod project_extensions;
mod setting_change;

use extension_settings::{HookTable, NotesTable, SearchTable, ServerSwitches, ServerTable};

pub use changed_text::server_table;
pub use extension_settings::{
    ExtensionSettings, GITHUB_MCP_URL, GITHUB_SERVER, HookSettings, LocalServer, NoteSettings,
    SearchSettings, ServerPlace, ServerSettings, ServerWorkspace, is_tool_name, offered_tool_name,
    server_name_for,
};
pub use project_extensions::ProjectExtensions;
pub use setting_change::{ChangeError, ChangeOutcome, PolicyChange, change_policy};

/// The user's policy file, in Halter's home folder.
pub const USER_POLICY_FILE: &str = "policy.toml";

/// Where a project keeps its own rules, relative to the workspace.
pub const PROJECT_RULES_FILE: &str = ".halter/policy.toml";

/// How many minutes a session with a person at it waits for a model that can't be reached, when
/// the user's file doesn't say.
pub const WAIT_FOR_MODEL_MINUTES: u32 = 60;

/// The largest policy file Halter reads. A real one is a few hundred bytes.
const LARGEST_FILE: u64 = 1024 * 1024;

/// Endings that mark a variable's name as a credential's, which only a grant by name may pass.
/// The list catches the usual names. A credential under another name still gets through.
const CREDENTIAL_ENDINGS: [&str; 9] = [
    "TOKEN",
    "KEY",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "CREDENTIAL",
    "AUTH",
    "PAT",
    "COOKIE",
];

/// Variables that reach a credential without holding one, such as the SSH agent's socket.
const CREDENTIAL_NAMES: [&str; 1] = ["SSH_AUTH_SOCK"];

/// The policy for one workspace: the user's file, its project tables that apply there, and the
/// project's rules.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Policy {
    /// The sandbox the user's file sets, or none when it leaves the choice to the command line.
    pub sandbox: Option<SandboxSetting>,
    /// Who answers a call that needs a decision, unless the command line says. Never `Allow`.
    pub when_asked: Option<WhenAsked>,
    /// The reviewer the user's file names, if any.
    pub review: Option<ReviewSettings>,
    /// The advisor the user's file names, if any.
    pub advisor: Option<AdvisorSettings>,
    /// The profile file of the inspector that the user's file names, with `~` expanded, or none when
    /// the session's own model inspects. It lies where the reviewer's may lie.
    pub inspector: Option<PathBuf>,
    /// What the user's file says about checkpoints of the workspace.
    pub checkpoints: CheckpointSettings,
    /// How many minutes a session with a person at it waits for a model that can't be reached, or
    /// none when the user's file doesn't say.
    pub wait_for_model_minutes: Option<u32>,
    /// Whether commits and pull requests credit Halter, or none when the user's file doesn't say.
    pub credits_halter: Option<bool>,
    /// The hosts commands may reach, as written: the file's own and those of each project table
    /// that applies.
    pub allowed_hosts: Vec<String>,
    /// More hosts commands may reach, as written in the project tables that apply. A name
    /// here never leads to this machine or a private network, unless an allowed host names it too.
    pub public_hosts: Vec<String>,
    /// Those of `allowed_hosts` that stand in no project table, so they hold in every project.
    pub hosts_everywhere: Vec<String>,
    /// Those of `public_hosts` that stand in a table of exactly this workspace, which are the
    /// ones a changed setting can take away.
    pub own_public_hosts: Vec<String>,
    /// The environment variables passed to every command beyond Halter's own list.
    pub pass: Vec<String>,
    /// The paths hidden from commands beyond Halter's own list: the file's own with `~`
    /// expanded, then those of each project table that applies, joined to its folder.
    pub hidden: Vec<PathBuf>,
    /// The files with credentials that the user lets commands read, from the project tables that
    /// apply, joined to each table's folder. Nothing asks or warns about them.
    pub left_readable: Vec<PathBuf>,
    /// The folders commands may write beyond the workspace, from the project tables that apply,
    /// with `~` expanded.
    pub writable: Vec<PathBuf>,
    /// Whether a project table that applies opens the machine's local ports to commands.
    pub loopback: bool,
    /// How each credential named by a project table that applies is used once granted. When
    /// two tables name one credential, `Ask` wins. A name here grants nothing.
    pub grant_use: BTreeMap<String, GrantUse>,
    /// The servers that may receive each credential the user's file names. Only that file says so,
    /// since a stranger may have written the project's. A name here grants nothing.
    pub keys: BTreeMap<String, KeyRule>,
    /// The rules of both files, the user's first.
    pub rules: Vec<SourcedRule>,
    /// The servers, the hooks, the search and the notes, which only the user's file sets up.
    pub extensions: ExtensionSettings,
    /// Whether the model of a session at the terminal can ask explorers about the code. Only the
    /// user's file says so.
    pub explore: bool,
    /// Whether the model gets the tool that shows it pictures and PDFs in the `outside` setting too.
    pub view_in_container: bool,
    /// Whether only models that run on this machine may be used.
    pub only_local: OnlyLocal,
    /// The files that were read, the user's first. A file that does not exist is not listed.
    pub sources: Vec<PolicySource>,
}

impl Policy {
    /// How many minutes a session with a person at it waits for a model that can't be reached.
    pub fn wait_for_model(&self) -> u32 {
        self.wait_for_model_minutes
            .unwrap_or(WAIT_FOR_MODEL_MINUTES)
    }

    /// Whom the model is told to credit in commits and pull requests: Halter, unless the user's file
    /// says no.
    pub fn credit(&self) -> Credit {
        if self.credits_halter.unwrap_or(true) {
            Credit::Halter
        } else {
            Credit::Nobody
        }
    }

    /// Every host commands may reach, as written.
    pub fn reachable_hosts(&self) -> Vec<String> {
        [self.allowed_hosts.as_slice(), &self.public_hosts].concat()
    }
}

/// The reviewer that answers under `WhenAsked::Review`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewSettings {
    /// The reviewer's profile file, with `~` expanded. It lies outside the workspace and every
    /// writable folder the policy names, so the agent cannot change which model answers.
    pub profile: PathBuf,
    /// Whether the files a questioned command runs are sent to the reviewer with it.
    pub send_files: bool,
}

/// The stronger model that a session's model can ask for advice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvisorSettings {
    /// The advisor's profile file, with `~` expanded. It lies where the reviewer's may lie, so the
    /// agent cannot change which model gets the user's code.
    pub profile: PathBuf,
    /// Whether sessions get it.
    pub enabled: bool,
}

/// Whether Halter takes checkpoints of the workspace, and what it keeps of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointSettings {
    /// Whether checkpoints are taken at all.
    pub enabled: bool,
    /// The largest file a checkpoint holds, in mebibytes.
    pub max_file_mb: u32,
    /// How many days a session's checkpoints are kept after its last one.
    pub keep_days: u32,
    /// Whether a checkpoint holds the small files that the workspace's ignore rules name, such
    /// as `.env`.
    pub ignored_files: bool,
}

impl Default for CheckpointSettings {
    fn default() -> CheckpointSettings {
        CheckpointSettings {
            enabled: true,
            max_file_mb: 10,
            keep_days: 30,
            ignored_files: true,
        }
    }
}

/// A policy file that was read, and the SHA-256 of its bytes in lowercase hex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicySource {
    /// The file.
    pub path: PathBuf,
    /// The SHA-256 of the bytes that were read.
    pub sha256: String,
}

/// A rule and the file it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourcedRule {
    /// What the rule does.
    pub rule: PolicyRule,
    /// The policy file that holds it.
    pub from: PathBuf,
}

/// What a rule does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyRule {
    /// A path inside the workspace, relative to it, that commands and edits may not write.
    Frozen(PathBuf),
    /// A host the proxy refuses even when the allowed hosts name it, as written.
    RefusedHost(String),
    /// A command that starts with these words is refused with no question.
    Refuse(Vec<String>),
    /// A command that starts with these words needs a decision.
    Ask(Vec<String>),
}

/// What is wrong with the name of a credential that no variable would have.
const NOT_A_VARIABLE_NAME: &str =
    "its name is not a variable name: capital letters, digits and '_', in short words";

/// A key of a policy file, and what is wrong with its value.
type BadValue = (String, String);

/// Which files allow only models that run on this machine. One is enough, so a project's file can
/// ask for it and never lift it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OnlyLocal {
    /// The user's own file does.
    pub by_user: bool,
    /// The project's file does.
    pub by_project: bool,
}

impl OnlyLocal {
    /// Whether any file does.
    pub fn is_on(self) -> bool {
        self.by_user || self.by_project
    }
}

/// Why a policy file stops the session before it starts.
#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    /// The file exists and could not be read.
    #[error("cannot read the policy file {}: {error}", .path.display())]
    Unreadable {
        /// The file.
        path: PathBuf,
        /// What the operating system said.
        error: io::Error,
    },
    /// The file is not TOML of the policy's shape: bad syntax, an unknown key or a wrong type.
    #[error("the policy file {} is not valid: {}{problem}", .path.display(), at_line(*.line))]
    NotValid {
        /// The file.
        path: PathBuf,
        /// The line, counted from 1, where toml names it.
        line: Option<usize>,
        /// What is wrong, with the key where toml names it.
        problem: String,
    },
    /// A value has the right type and still cannot be used.
    #[error("the policy file {} has a bad {key}: {problem}", .path.display())]
    BadValue {
        /// The file.
        path: PathBuf,
        /// The key, such as `environment.pass`.
        key: String,
        /// What is wrong with its value.
        problem: String,
    },
    /// The project's file holds a key other than the rules, so it would allow something.
    #[error(
        "the project's policy file {} may hold only the [rules] table, and it holds {key:?}",
        .path.display()
    )]
    ProjectFileAllows {
        /// The file.
        path: PathBuf,
        /// The key it may not hold.
        key: String,
    },
}

/// How a message starts that is about a line.
fn at_line(line: Option<usize>) -> String {
    line.map_or(String::new(), |line| format!("line {line}: "))
}

impl PolicyError {
    /// The file it is about.
    pub fn path(&self) -> &Path {
        match self {
            PolicyError::Unreadable { path, .. }
            | PolicyError::NotValid { path, .. }
            | PolicyError::BadValue { path, .. }
            | PolicyError::ProjectFileAllows { path, .. } => path,
        }
    }

    /// The line of the file that is wrong, counted from 1, where it is known.
    pub fn line(&self) -> Option<usize> {
        match self {
            PolicyError::NotValid { line, .. } => *line,
            PolicyError::Unreadable { .. }
            | PolicyError::BadValue { .. }
            | PolicyError::ProjectFileAllows { .. } => None,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct UserFile {
    sandbox: Option<SandboxSetting>,
    when_asked: Option<WhenAsked>,
    review: Option<ReviewTable>,
    advisor: Option<AdvisorTable>,
    inspect: Option<InspectTable>,
    wait_for_model_minutes: Option<u32>,
    credit: Option<bool>,
    #[serde(default)]
    checkpoints: CheckpointsTable,
    #[serde(default)]
    network: NetworkTable,
    #[serde(default)]
    environment: EnvironmentTable,
    #[serde(default)]
    files: FilesTable,
    #[serde(default)]
    keys: BTreeMap<String, KeyTable>,
    #[serde(default)]
    project: Vec<ProjectTable>,
    #[serde(default)]
    rules: RulesTable,
    #[serde(default)]
    mcp: BTreeMap<String, ServerTable>,
    search: Option<SearchTable>,
    #[serde(default)]
    hooks: Vec<HookTable>,
    #[serde(default)]
    notes: NotesTable,
    explore: Option<ExploreTable>,
    #[serde(default)]
    view_in_container: bool,
}

/// The switch for the explorers, which are on once there is a table unless it says otherwise.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExploreTable {
    enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewTable {
    profile: String,
    #[serde(default = "sends_files")]
    send_files: bool,
}

/// The advisor, which is on once there is a table unless it says otherwise.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AdvisorTable {
    profile: String,
    enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InspectTable {
    profile: String,
}

/// Script files go to the reviewer unless the user's file says not to.
fn sends_files() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointsTable {
    enabled: Option<bool>,
    max_file_mb: Option<u32>,
    keep_days: Option<u32>,
    ignored_files: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NetworkTable {
    #[serde(default)]
    allowed_hosts: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvironmentTable {
    #[serde(default)]
    pass: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilesTable {
    #[serde(default)]
    hidden: Vec<String>,
}

/// Where one credential may go.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyTable {
    hosts: Vec<String>,
    header: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectTable {
    path: String,
    #[serde(default)]
    writable: Vec<String>,
    #[serde(default)]
    allowed_hosts: Vec<String>,
    #[serde(default)]
    public_hosts: Vec<String>,
    #[serde(default)]
    loopback: Loopback,
    #[serde(default)]
    hidden: Vec<String>,
    #[serde(default)]
    left_readable: Vec<String>,
    #[serde(default)]
    grant_use: BTreeMap<String, GrantUse>,
    #[serde(default)]
    mcp: Vec<String>,
    #[serde(default)]
    mcp_off: Vec<String>,
    #[serde(default)]
    skills_off: Vec<String>,
    #[serde(default)]
    hooks: Vec<HookTable>,
}

/// Whether a project's commands may reach the machine's local ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Loopback {
    Open,
    #[default]
    Closed,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesTable {
    #[serde(default)]
    frozen: Vec<String>,
    #[serde(default)]
    refused_hosts: Vec<String>,
    #[serde(default)]
    refuse: Vec<Vec<String>>,
    #[serde(default)]
    ask: Vec<Vec<String>>,
    #[serde(default)]
    local_only: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectFile {
    #[serde(default)]
    rules: RulesTable,
}

/// Reads the user's policy file and the project's rule file, and works out the policy for
/// `workspace`.
///
/// `workspace` must already have its links followed, so a project table's folder can be compared
/// with it. `home` expands a path that starts with `~`. With no `user_file`, as when Halter has
/// no home folder, or with no file at either place, that part of the policy is empty. When the
/// two places name the same file, as with the home folder as the workspace, it is read once, as
/// the user's. A file that cannot be read, is not a plain file of at most 1 MiB, is not TOML of
/// the policy's shape, or holds a value that cannot be used is an error, and nothing of either
/// file is used then. The project's file may hold only rules, and may not be a link, since the
/// agent can write it. A `.halter` that is the empty file a sandbox puts where the folder is
/// missing counts as missing.
pub fn read_policy(
    user_file: Option<&Path>,
    workspace: &Path,
    home: Option<&Path>,
) -> Result<Policy, PolicyError> {
    let text = match user_file {
        Some(path) => read_file(path, OFlag::empty())?,
        None => None,
    };
    policy_with(user_file.zip(text.as_deref()), workspace, home)
}

/// Checks `text` as [`read_policy`] checks the user's file, so that lines can be tried before the
/// user puts them there. The error names the first value that can't be used and what is wrong
/// with it. No policy file is read, and an `Ok` does not say that a server would start.
pub fn check_user_text(text: &str, workspace: &Path) -> Result<(), String> {
    // Only the form of a path that starts with `~` is checked, so any home folder will do.
    let home = Path::new("/");
    let path = home.join("policy.toml");
    parse(text, &path)
        .and_then(|file| {
            apply_user_file(file, &path, workspace, Some(home), &mut Policy::default())
        })
        .map_err(|error| match error {
            PolicyError::NotValid { problem, .. } => problem,
            PolicyError::BadValue { key, problem, .. } => format!("{key}: {problem}"),
            PolicyError::Unreadable { .. } | PolicyError::ProjectFileAllows { .. } => {
                error.to_string()
            }
        })
}

/// The policy that [`read_policy`] gives when the user's file, if there is one, is at this path
/// and holds this text.
fn policy_with(
    user_file: Option<(&Path, &str)>,
    workspace: &Path,
    home: Option<&Path>,
) -> Result<Policy, PolicyError> {
    let mut policy = Policy::default();
    if let Some((path, text)) = user_file {
        policy.sources.push(source(path, text));
        let file: UserFile = parse(text, path)?;
        apply_user_file(file, path, workspace, home, &mut policy)?;
    }
    let project_path = workspace.join(PROJECT_RULES_FILE);
    if user_file.is_some_and(|(path, _)| same_file(path, &project_path)) {
        return Ok(policy);
    }
    // Another session's command may be running, or have been killed, in a workspace with no
    // `.halter`. No rule file can lie under the empty file that keeps the folder from being made.
    if is_left_stand_in(workspace, &workspace.join(".halter")) {
        return Ok(policy);
    }
    if let Some(text) = read_file(&project_path, OFlag::O_NOFOLLOW)? {
        policy.sources.push(source(&project_path, &text));
        let file = project_file(&text, &project_path)?;
        policy.only_local.by_project = file.rules.local_only;
        add_rules(file.rules, &project_path, &mut policy.rules)?;
    }
    Ok(policy)
}

/// Whether two paths name one file that exists.
fn same_file(one: &Path, other: &Path) -> bool {
    // A path that cannot be resolved names no file that could be read twice.
    matches!(
        (fs::canonicalize(one), fs::canonicalize(other)),
        (Ok(one), Ok(other)) if one == other
    )
}

/// The file at `path`, which holds `text`, as one of a policy's sources.
fn source(path: &Path, text: &str) -> PolicySource {
    PolicySource {
        path: path.to_owned(),
        sha256: sha256_hex(text.as_bytes()),
    }
}

/// What is wrong with a policy file at `path` that Halter would not read to its end.
fn too_large(path: &Path) -> PolicyError {
    PolicyError::NotValid {
        path: path.to_owned(),
        line: None,
        problem: "it is larger than 1 MiB".to_owned(),
    }
}

/// A file's text, or none when it does not exist.
///
/// The file is opened without waiting, with `flags` added, and must be a plain file, so a pipe
/// or a device in its place is refused rather than read forever.
fn read_file(path: &Path, flags: OFlag) -> Result<Option<String>, PolicyError> {
    let not_valid = |problem: &str| PolicyError::NotValid {
        path: path.to_owned(),
        line: None,
        problem: problem.to_owned(),
    };
    let unreadable = |error| PolicyError::Unreadable {
        path: path.to_owned(),
        error,
    };
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags((flags | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC).bits())
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) if error.raw_os_error() == Some(Errno::ELOOP as i32) => {
            return Err(not_valid("it is a link, and this file may not be one"));
        }
        Err(error) => return Err(unreadable(error)),
    };
    if !file.metadata().map_err(unreadable)?.is_file() {
        return Err(not_valid("it is not a plain file"));
    }
    let mut bytes = Vec::new();
    file.take(LARGEST_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > LARGEST_FILE {
        return Err(too_large(path));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| not_valid("it is not UTF-8 text"))
}

/// Parses a policy file's text into its shape.
///
/// A message names the line and the key, and leaves out the file's longer strings: serde quotes
/// a value it refuses, and a token pasted into the wrong place would otherwise be printed.
fn parse<T: DeserializeOwned>(text: &str, path: &Path) -> Result<T, PolicyError> {
    let not_valid = |error: &toml::de::Error, problem: String| PolicyError::NotValid {
        path: path.to_owned(),
        line: error
            .span()
            .map(|span| text[..span.start].matches('\n').count() + 1),
        problem,
    };
    let table: toml::Table =
        toml::from_str(text).map_err(|error| not_valid(&error, error.message().to_owned()))?;
    toml::from_str(text).map_err(|error| {
        let problem = type_problem(&toml::Value::Table(table), &error);
        not_valid(&error, problem)
    })
}

/// Parses the project's file, refusing any key at its top but the rules.
fn project_file(text: &str, path: &Path) -> Result<ProjectFile, PolicyError> {
    let table: toml::Table = parse(text, path)?;
    if let Some(key) = table.keys().find(|key| *key != "rules") {
        return Err(PolicyError::ProjectFileAllows {
            path: path.to_owned(),
            key: key.clone(),
        });
    }
    parse(text, path)
}

fn apply_user_file(
    file: UserFile,
    path: &Path,
    workspace: &Path,
    home: Option<&Path>,
    policy: &mut Policy,
) -> Result<(), PolicyError> {
    let bad = |key: &str, problem: String| PolicyError::BadValue {
        path: path.to_owned(),
        key: key.to_owned(),
        problem,
    };
    policy.sandbox = file.sandbox;
    let only_on_the_command_line = match file.when_asked {
        Some(WhenAsked::Allow) => Some("allow runs every questioned call with no answer"),
        Some(WhenAsked::Bypass) => Some("bypass asks nothing and opens what a command needs"),
        Some(WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Refuse | WhenAsked::Review) | None => {
            None
        }
    };
    if let Some(what_it_does) = only_on_the_command_line {
        return Err(bad(
            "when_asked",
            format!(
                "{what_it_does}, so only the command line may set it; use ask, wait, refuse or \
                 review"
            ),
        ));
    }
    if file.when_asked == Some(WhenAsked::Review) && file.review.is_none() {
        return Err(bad(
            "when_asked",
            "review needs a [review] table that names the reviewer's profile".to_owned(),
        ));
    }
    policy.when_asked = file.when_asked;
    policy.view_in_container = file.view_in_container;
    policy.explore = file
        .explore
        .is_some_and(|table| table.enabled.unwrap_or(true));
    policy.wait_for_model_minutes = file.wait_for_model_minutes;
    policy.credits_halter = file.credit;
    policy.checkpoints =
        checkpoint_settings(&file.checkpoints).map_err(|(key, problem)| bad(key, problem))?;
    check_hosts(&file.network.allowed_hosts, "network.allowed_hosts")
        .map_err(|(key, problem)| bad(&key, problem))?;
    policy
        .hosts_everywhere
        .clone_from(&file.network.allowed_hosts);
    policy.allowed_hosts = file.network.allowed_hosts;
    for (index, name) in file.environment.pass.iter().enumerate() {
        let key = format!("environment.pass[{index}]");
        check_passed_name(name).map_err(|problem| bad(&key, problem))?;
    }
    policy.pass = file.environment.pass;
    for (index, hidden) in file.files.hidden.iter().enumerate() {
        let key = format!("files.hidden[{index}]");
        let hidden = expand(hidden, home).map_err(|problem| bad(&key, problem))?;
        policy.hidden.push(hidden);
    }
    policy.keys = key_rules(file.keys).map_err(|(key, problem)| bad(&key, problem))?;
    if let Some(index) = policy
        .pass
        .iter()
        .position(|name| policy.keys.contains_key(name))
    {
        return Err(bad(
            &format!("environment.pass[{index}]"),
            "a `keys` table says where it may go, and what is passed goes to every command"
                .to_owned(),
        ));
    }
    apply_extension_tables(file.mcp, file.hooks, file.search, &file.notes, home, policy)
        .map_err(|(key, problem)| bad(&key, problem))?;
    let mut switches = ServerSwitches::default();
    for (index, project) in file.project.into_iter().enumerate() {
        apply_project_table(project, workspace, home, policy, &mut switches)
            .map_err(|(key, problem)| bad(&format!("project[{index}].{key}"), problem))?;
    }
    policy.extensions.project_servers = switches.servers_on();
    if let Some(review) = file.review {
        let profile = profile_out_of_reach(&review.profile, workspace, home, policy)
            .map_err(|problem| bad("review.profile", problem))?;
        policy.review = Some(ReviewSettings {
            profile,
            send_files: review.send_files,
        });
    }
    if let Some(advisor) = file.advisor {
        let profile = profile_out_of_reach(&advisor.profile, workspace, home, policy)
            .map_err(|problem| bad("advisor.profile", problem))?;
        policy.advisor = Some(AdvisorSettings {
            profile,
            enabled: advisor.enabled.unwrap_or(true),
        });
    }
    if let Some(inspect) = file.inspect {
        let profile = profile_out_of_reach(&inspect.profile, workspace, home, policy)
            .map_err(|problem| bad("inspect.profile", problem))?;
        policy.inspector = Some(profile);
    }
    policy.only_local.by_user = file.rules.local_only;
    add_rules(file.rules, path, &mut policy.rules)
}

/// What the `[keys]` tables say about each credential. Fails with the key and what is wrong with its
/// value.
fn key_rules(tables: BTreeMap<String, KeyTable>) -> Result<BTreeMap<String, KeyRule>, BadValue> {
    let mut rules = BTreeMap::new();
    for (entry, (name, table)) in tables.into_iter().enumerate() {
        if !is_variable_name(&name) {
            return Err((
                format!("keys, entry {entry}"),
                NOT_A_VARIABLE_NAME.to_owned(),
            ));
        }
        if table.hosts.is_empty() {
            return Err((
                format!("keys.{name}.hosts"),
                "it names no server, and the key goes only to those it names".to_owned(),
            ));
        }
        let mut servers = Vec::new();
        for (index, host) in table.hosts.iter().enumerate() {
            let server = KeyServer::read(host).ok_or_else(|| {
                (
                    format!("keys.{name}.hosts[{index}]"),
                    "it is not one exact host name, with an optional port from 1 to 65535. A key \
                     goes to no address and to no `*.` and a domain name"
                        .to_owned(),
                )
            })?;
            servers.push(server);
        }
        let header = match table.header {
            Some(header) if is_header_name(&header) => LoginHeader::Named(header),
            Some(_) => {
                return Err((
                    format!("keys.{name}.header"),
                    "it is not the name of a header: letters, digits, '-' and '_'".to_owned(),
                ));
            }
            None => LoginHeader::AnyUsual,
        };
        rules.insert(name, KeyRule { servers, header });
    }
    Ok(rules)
}

/// Whether `name` has the usual shape of the name of a header.
fn is_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The place of the profile that a table names as `named`, or what is wrong with it. No command may be
/// able to write there.
fn profile_out_of_reach(
    named: &str,
    workspace: &Path,
    home: Option<&Path>,
    policy: &Policy,
) -> Result<PathBuf, String> {
    let profile = expand(named, home)?;
    if !outside_writable_folders(&profile, workspace, &policy.writable) {
        return Err(
            "it lies in the workspace or a writable folder, where a command could change \
             which model answers, or its place cannot be known"
                .to_owned(),
        );
    }
    Ok(profile)
}

/// Adds the servers, the hooks, the search and the notes of the user's file. The hooks and the
/// project tables name servers, so this comes before the project tables.
fn apply_extension_tables(
    servers: BTreeMap<String, ServerTable>,
    hooks: Vec<HookTable>,
    search: Option<SearchTable>,
    notes: &NotesTable,
    home: Option<&Path>,
    policy: &mut Policy,
) -> Result<(), BadValue> {
    let extensions = &mut policy.extensions;
    extensions.servers = extension_settings::servers(servers, home)?;
    extensions.hooks = extension_settings::hooks(hooks, &extensions.servers, home)?;
    extensions.search = search.map(extension_settings::search).transpose()?;
    extensions.notes = extension_settings::notes(notes);
    let passed = policy.pass.iter().position(|name| {
        extensions
            .credentials()
            .any(|credential| credential == name)
    });
    if let Some(index) = passed {
        return Err((
            format!("environment.pass[{index}]"),
            "a server or the search uses it as a credential, and commands never get those"
                .to_owned(),
        ));
    }
    Ok(())
}

/// Checks a project table, and adds what it says when it applies to `workspace`. A key in a
/// failure is relative to the table.
fn apply_project_table(
    project: ProjectTable,
    workspace: &Path,
    home: Option<&Path>,
    policy: &mut Policy,
    switches: &mut ServerSwitches,
) -> Result<(), BadValue> {
    let folder = expand(&project.path, home).map_err(|problem| ("path".to_owned(), problem))?;
    let mut writable = Vec::new();
    for (entry, folder) in project.writable.iter().enumerate() {
        let folder =
            expand(folder, home).map_err(|problem| (format!("writable[{entry}]"), problem))?;
        writable.push(folder);
    }
    check_hosts(&project.allowed_hosts, "allowed_hosts")?;
    check_public_hosts(&project.public_hosts)?;
    let hidden = paths_inside(&project.hidden, "hidden")?;
    let left_readable = paths_inside(&project.left_readable, "left_readable")?;
    for (entry, name) in project.grant_use.keys().enumerate() {
        if !is_variable_name(name) {
            return Err((
                format!("grant_use, entry {entry}"),
                NOT_A_VARIABLE_NAME.to_owned(),
            ));
        }
    }
    let servers = &policy.extensions.servers;
    extension_settings::check_project_servers("mcp", &project.mcp, servers)?;
    extension_settings::check_project_servers("mcp_off", &project.mcp_off, servers)?;
    let hooks = extension_settings::hooks(project.hooks, servers, home)?;
    policy.extensions.projects.push(ProjectExtensions {
        folder: folder.clone(),
        on: project.mcp.clone(),
        off: project.mcp_off.clone(),
        hooks: hooks.clone(),
        writable: writable.clone(),
    });
    if let Some(folder) = applied_folder(&folder, workspace) {
        policy.writable.append(&mut writable);
        policy.allowed_hosts.extend(project.allowed_hosts);
        if folder == workspace {
            let own = project.public_hosts.iter().cloned();
            policy.own_public_hosts.extend(own);
        }
        policy.public_hosts.extend(project.public_hosts);
        policy.loopback |= project.loopback == Loopback::Open;
        policy
            .hidden
            .extend(hidden.iter().map(|path| folder.join(path)));
        policy
            .left_readable
            .extend(left_readable.iter().map(|path| folder.join(path)));
        for (name, used) in project.grant_use {
            let kept = policy.grant_use.entry(name).or_insert(used);
            *kept = (*kept).min(used);
        }
        switches.add(&folder, project.mcp, project.mcp_off);
        if folder != workspace {
            let above = project.skills_off.iter().cloned();
            policy.extensions.skills_off_above.extend(above);
        }
        policy.extensions.skills_off.extend(project.skills_off);
        policy.extensions.hooks.extend(hooks);
    }
    Ok(())
}

/// The settings a `[checkpoints]` table gives, with Halter's own for each key it leaves out. Fails
/// with the key and what is wrong with its value.
fn checkpoint_settings(
    table: &CheckpointsTable,
) -> Result<CheckpointSettings, (&'static str, String)> {
    let at_least_1 = "it must be at least 1; to take no checkpoints, set enabled = false";
    if table.max_file_mb == Some(0) {
        return Err(("checkpoints.max_file_mb", at_least_1.to_owned()));
    }
    if table.keep_days == Some(0) {
        return Err(("checkpoints.keep_days", at_least_1.to_owned()));
    }
    let own = CheckpointSettings::default();
    Ok(CheckpointSettings {
        enabled: table.enabled.unwrap_or(own.enabled),
        max_file_mb: table.max_file_mb.unwrap_or(own.max_file_mb),
        keep_days: table.keep_days.unwrap_or(own.keep_days),
        ignored_files: table.ignored_files.unwrap_or(own.ignored_files),
    })
}

/// Whether `profile` lies outside the workspace and each of `writable`, once links are followed
/// as far as each path exists, and no link on the way to it lies in one. A profile path with `..`
/// in it, or one that passes through a link that leads nowhere, is never taken, since where it
/// ends cannot be known.
fn outside_writable_folders(profile: &Path, workspace: &Path, writable: &[PathBuf]) -> bool {
    if profile
        .components()
        .any(|component| component == Component::ParentDir)
    {
        return false;
    }
    // A folder whose place can't be known could be any folder.
    let Some(folders) = writable
        .iter()
        .map(|folder| resolved(folder))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let is_written = |place: &Path| {
        place.starts_with(workspace) || folders.iter().any(|folder| place.starts_with(folder))
    };
    resolved(profile).is_some_and(|place| !is_written(&place))
        && follow_unchangeable(profile, is_written).is_ok()
}

/// `path` with the links of its longest part that exists followed, and the rest as written, so a
/// file that does not exist yet is still placed behind any link above it. None when a part is a
/// link that leads nowhere, since a command could create what it leads to.
fn resolved(path: &Path) -> Option<PathBuf> {
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        if let Ok(found) = fs::canonicalize(existing) {
            return Some(
                missing
                    .iter()
                    .rev()
                    .fold(found, |path, name| path.join(name)),
            );
        }
        if fs::symlink_metadata(existing).is_ok() {
            return None;
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name);
                existing = parent;
            }
            _ => return Some(path.to_owned()),
        }
    }
}

/// The folder of a project table that applies to `workspace`, with its links followed: the
/// workspace is that folder or a folder under it. None when the table does not apply.
fn applied_folder(folder: &Path, workspace: &Path) -> Option<PathBuf> {
    // A folder that does not exist, or cannot be looked at, cannot hold the workspace either, so
    // its table is left out rather than stopping every session.
    fs::canonicalize(folder)
        .ok()
        .filter(|folder| workspace.starts_with(folder))
}

/// Checks a rules table and adds its rules, marked with the file they came from.
fn add_rules(
    rules: RulesTable,
    path: &Path,
    added: &mut Vec<SourcedRule>,
) -> Result<(), PolicyError> {
    let bad = |key: &str, problem: String| PolicyError::BadValue {
        path: path.to_owned(),
        key: format!("rules.{key}"),
        problem,
    };
    let mut push = |rule| {
        added.push(SourcedRule {
            rule,
            from: path.to_owned(),
        });
    };
    for (index, frozen) in rules.frozen.iter().enumerate() {
        let key = format!("frozen[{index}]");
        let frozen = inside_workspace(frozen).map_err(|problem| bad(&key, problem))?;
        push(PolicyRule::Frozen(frozen));
    }
    check_hosts(&rules.refused_hosts, "refused_hosts")
        .map_err(|(key, problem)| bad(&key, problem))?;
    for host in rules.refused_hosts {
        push(PolicyRule::RefusedHost(host));
    }
    for words in rules.refuse {
        check_words(&words).map_err(|problem| bad("refuse", problem))?;
        push(PolicyRule::Refuse(words));
    }
    for words in rules.ask {
        check_words(&words).map_err(|problem| bad("ask", problem))?;
        push(PolicyRule::Ask(words));
    }
    Ok(())
}

// The checks below never quote the value they refuse: a token pasted into the wrong place
// would otherwise be printed. The caller names the key and the entry instead.

/// A path the user wrote, which must be absolute or start with `~/`, with `~` expanded.
fn expand(text: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    let not_absolute = || "it must be absolute or start with ~/".to_owned();
    let rest = match text.strip_prefix('~') {
        None if Path::new(text).is_absolute() => return Ok(PathBuf::from(text)),
        None => return Err(not_absolute()),
        Some(rest) => rest,
    };
    let Some(home) = home else {
        return Err("it starts with ~, and HOME is not set".to_owned());
    };
    match rest.strip_prefix('/') {
        // Joining a path that starts with a slash would leave the home folder.
        Some(below) => Ok(home.join(below.trim_start_matches('/'))),
        None if rest.is_empty() => Ok(home.to_owned()),
        // `~name` means another user's home, which Halter does not look up.
        None => Err(not_absolute()),
    }
}

/// The paths of a project's `list`, each of which must stay inside its folder.
fn paths_inside(paths: &[String], list: &str) -> Result<Vec<PathBuf>, BadValue> {
    let inside = paths.iter().enumerate().map(|(entry, path)| {
        inside_workspace(path).map_err(|problem| (format!("{list}[{entry}]"), problem))
    });
    inside.collect()
}

/// A path of a list in the project's table, which must be relative and stay inside the workspace.
fn inside_workspace(text: &str) -> Result<PathBuf, String> {
    let path = Path::new(text);
    let stays_inside = path
        .components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir));
    if text.is_empty() || !stays_inside {
        return Err(
            "it must be a path inside the workspace, relative to it, with no ..".to_owned(),
        );
    }
    Ok(path.to_owned())
}

/// Checks that each host reads as the proxy will read it, and names the first that does not by
/// its key under `list`.
fn check_hosts(hosts: &[String], list: &str) -> Result<(), BadValue> {
    match hosts.iter().position(|host| !check_host(host)) {
        Some(index) => Err((
            format!("{list}[{index}]"),
            "it is not a host name, `*.` and a domain name, or an address, with an optional \
             port from 1 to 65535"
                .to_owned(),
        )),
        None => Ok(()),
    }
}

/// Checks a project's `public_hosts`: each reads as a host, and none is an address off the
/// public internet.
fn check_public_hosts(hosts: &[String]) -> Result<(), BadValue> {
    check_hosts(hosts, "public_hosts")?;
    match hosts.iter().position(|host| !is_public_host(host)) {
        Some(index) => Err((
            format!("public_hosts[{index}]"),
            "it is not a public address, and this list takes only names and public addresses"
                .to_owned(),
        )),
        None => Ok(()),
    }
}

/// How many words a rule may have. Each option that no table knows is read with and without a value,
/// so the readings of a rule double with every one of them.
const MOST_RULE_WORDS: usize = 24;

/// Checks a rule's words: at least one, not too many, and none empty.
fn check_words(words: &[String]) -> Result<(), String> {
    if words.is_empty() || words.iter().any(String::is_empty) {
        return Err("each rule needs at least one word, and no word may be empty".to_owned());
    }
    if words.len() > MOST_RULE_WORDS {
        return Err(format!("a rule has at most {MOST_RULE_WORDS} words"));
    }
    Ok(())
}

/// Whether a name in capital letters ends the way the name of a credential usually does.
pub fn ends_like_a_credential(name: &str) -> bool {
    let singular = name.strip_suffix('S').unwrap_or(name);
    CREDENTIAL_ENDINGS
        .iter()
        .any(|ending| singular.ends_with(ending))
}

/// Checks a variable the user passes to every command: a plain name that does not read like a
/// credential's.
fn check_passed_name(name: &str) -> Result<(), String> {
    if !is_variable_name(name) {
        return Err(
            "it is not a variable name: capital letters, digits and '_', in short words".to_owned(),
        );
    }
    // A name of that shape is safe to print: a pasted token has small letters or long runs.
    if ends_like_a_credential(name) || CREDENTIAL_NAMES.contains(&name) {
        return Err(format!(
            "{name} reads like a credential; grant it to one session with --grant {name}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tilde_path_is_expanded_and_a_relative_one_refused() {
        let home = Some(Path::new("/home/dev"));
        assert_eq!(expand("~/data", home), Ok(PathBuf::from("/home/dev/data")));
        assert_eq!(expand("~//data", home), Ok(PathBuf::from("/home/dev/data")));
        assert_eq!(expand("~", home), Ok(PathBuf::from("/home/dev")));
        assert_eq!(expand("/srv/data", None), Ok(PathBuf::from("/srv/data")));
        assert!(expand("data", home).is_err());
        assert!(expand("~other/data", home).is_err());
        assert!(expand("~/data", None).is_err());
    }

    #[test]
    fn a_frozen_path_must_stay_inside_the_workspace() {
        assert_eq!(inside_workspace("Makefile"), Ok(PathBuf::from("Makefile")));
        assert_eq!(
            inside_workspace("./ci/deploy.yml"),
            Ok(PathBuf::from("./ci/deploy.yml"))
        );
        for bad in ["", "/etc/passwd", "../other", "ci/../../x"] {
            assert!(inside_workspace(bad).is_err(), "{bad:?} was taken");
        }
    }

    #[test]
    fn a_name_that_reads_like_a_credential_is_refused_with_a_pointer_to_the_grant() {
        for name in [
            "GITHUB_TOKEN",
            "AWS_SECRET",
            "API_KEY",
            "API_KEYS",
            "DB_PASSWORD",
            "PGPASSWD",
            "GCP_CREDENTIALS",
            "NPM_AUTH",
            "GH_PAT",
            "SESSION_COOKIE",
            "SSH_AUTH_SOCK",
        ] {
            let problem = check_passed_name(name).unwrap_err();
            assert!(problem.contains(&format!("--grant {name}")), "{problem}");
        }
        for name in ["GOFLAGS", "PIP_INDEX_URL", "KEYBOARD_LAYOUT", "CI"] {
            assert_eq!(check_passed_name(name), Ok(()), "{name}");
        }
        assert!(check_passed_name("lower_case").is_err());
    }

    #[test]
    fn a_rule_needs_words_and_no_empty_one() {
        assert_eq!(
            check_words(&["npm".to_owned(), "publish".to_owned()]),
            Ok(())
        );
        assert!(check_words(&[]).is_err());
        assert!(check_words(&["npm".to_owned(), String::new()]).is_err());
        assert_eq!(check_words(&vec!["a".to_owned(); 24]), Ok(()));
        assert!(check_words(&vec!["a".to_owned(); 25]).is_err());
    }
}
