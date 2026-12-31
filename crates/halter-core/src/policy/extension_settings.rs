//! The policy file's tables for what a user adds to Halter: MCP servers, web search, hooks and
//! notes.
//!
//! Only the user's own file has them. A table says what is wanted; whether a server or a hook
//! may run is a separate yes to its exact content.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use url::{Host, Url};

use crate::advisor::ASK_ADVISOR;
use crate::brew::BREW_INSTALL;
use crate::copy_out::COPY_OUT;
use crate::explorer::EXPLORE;
use crate::extensions::{HookTime, SearchService};
use crate::policy::project_extensions::ProjectExtensions;
use crate::policy::{BadValue, check_hosts, ends_like_a_credential, expand};
use crate::profile::is_variable_name;
use crate::push::push_tool::PUSH;
use crate::show_tool::SHOW;
use crate::tool_word::ToolWord;

/// The only MCP endpoint that receives a managed GitHub access token.
pub const GITHUB_MCP_URL: &str = "https://api.githubcopilot.com/mcp/";

/// The name in the policy file of the one server that uses a managed GitHub sign-in.
pub const GITHUB_SERVER: &str = "github";

/// How long a call to a server may take when its table sets no limit.
const SERVER_DEFAULT_SECONDS: u32 = 60;

/// How long a hook may take when its table sets no limit.
const HOOK_DEFAULT_SECONDS: u32 = 10;

/// The longest time limit a table may set.
const MOST_SECONDS: u32 = 3_600;

/// The longest tool name every model provider takes.
const LONGEST_TOOL_NAME: usize = 64;

/// What stands between a server's name and its tool's in the name the model calls.
const NAME_SEPARATOR: &str = "__";

/// Halter's own tools, which a hook may name whether or not the session offers them.
const OWN_TOOLS: [&str; 12] = [
    "shell",
    "edit",
    "view",
    "web_search",
    "web_fetch",
    "propose_note",
    COPY_OUT,
    PUSH,
    BREW_INSTALL,
    EXPLORE,
    ASK_ADVISOR,
    SHOW,
];

/// Programs that look up or download the code they run each time they start.
const PACKAGE_RUNNERS: [&str; 13] = [
    "npm", "npx", "pnpm", "pnpx", "yarn", "yarnpkg", "corepack", "bunx", "dx", "uv", "uvx", "pipx",
    "poetry",
];

/// The endings of the scripts Deno runs.
const SCRIPT_ENDINGS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// Programs that run the code in a container of their own.
const CONTAINERS: [&str; 3] = ["docker", "podman", "nerdctl"];

/// What the policy says about extensions, for one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtensionSettings {
    /// Every MCP server the file describes, by name.
    pub servers: BTreeMap<String, ServerSettings>,
    /// The names of the servers that are on in this workspace. Where the project tables that
    /// apply differ on one, the table of the deepest folder decides.
    pub project_servers: BTreeSet<String>,
    /// The names of the skills that are off in this workspace, whatever else the user said to them.
    pub skills_off: BTreeSet<String>,
    /// Those of `skills_off` that the table of a folder above this workspace has off, so a setting
    /// of this workspace can't turn them on.
    pub skills_off_above: BTreeSet<String>,
    /// What each project table says that bears on extensions, in the file's order. These are all
    /// tables, whichever the workspace is.
    pub projects: Vec<ProjectExtensions>,
    /// The hooks, in the order they run: the file's own, then those of each project table that
    /// applies.
    pub hooks: Vec<HookSettings>,
    /// The web search, or none when the file doesn't say whether it is on.
    pub search: Option<SearchSettings>,
    /// How notes about the project are kept.
    pub notes: NoteSettings,
}

impl ExtensionSettings {
    /// Every variable that holds a credential of a server or of the search.
    pub fn credentials(&self) -> impl Iterator<Item = &String> {
        let servers = self.servers.values();
        let of_servers = servers.flat_map(|server| server.place.credentials());
        of_servers.chain(self.search.iter().filter_map(|search| search.key.as_ref()))
    }
}

/// An MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettings {
    /// Where it runs.
    pub place: ServerPlace,
    /// The tools the model may be offered, by the server's own names, with the user's word on
    /// each.
    pub tools: BTreeMap<String, ToolWord>,
    /// How long one call may take.
    pub time_limit: Duration,
}

impl ServerSettings {
    /// What the user approves of these settings, by the keys of the server's table: where it runs
    /// and all it may use. The words on its tools and the time limit are left out, so a change of
    /// one of those needs no new yes, unless it switches on a tool that was off at the yes and so not
    /// shown.
    pub fn pinned(&self) -> BTreeMap<String, serde_json::Value> {
        let settings = match &self.place {
            ServerPlace::Local(local) => vec![
                ("command", json!(local.command)),
                ("credentials", json!(local.credentials)),
                ("hosts", json!(local.hosts)),
                ("workspace", json!(local.workspace)),
                ("read", texts(&local.read)),
            ],
            ServerPlace::Hosted { url, token } => {
                vec![("url", json!(url.as_str())), ("token", json!(token))]
            }
            ServerPlace::GitHub { connection } => vec![
                ("url", json!(GITHUB_MCP_URL)),
                ("github_connection", json!(connection)),
            ],
        };
        settings
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect()
    }
}

/// Where a server runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerPlace {
    /// On this machine, in a sandbox of its own.
    Local(LocalServer),
    /// At an address, where Halter starts nothing.
    Hosted {
        /// Its address.
        url: Url,
        /// The variable that holds its key, if it needs one.
        token: Option<String>,
    },
    /// GitHub's hosted server, with a managed connection from Halter's own key store.
    GitHub {
        /// An opaque sign-in identifier, never a key or a variable name.
        connection: String,
    },
}

impl ServerPlace {
    /// The variables that hold what the server gets as credentials.
    pub fn credentials(&self) -> &[String] {
        match self {
            ServerPlace::Local(local) => &local.credentials,
            ServerPlace::Hosted { token, .. } => token.as_slice(),
            ServerPlace::GitHub { .. } => &[],
        }
    }
}

/// A server Halter starts, with all it may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServer {
    /// The program, by its absolute path, and its arguments. A `~/` that starts one is
    /// expanded.
    pub command: Vec<String>,
    /// The variables that hold the credentials it gets.
    pub credentials: Vec<String>,
    /// The hosts it may reach, as written.
    pub hosts: Vec<String>,
    /// What it may do with the workspace.
    pub workspace: ServerWorkspace,
    /// More files and folders it may read, with `~` expanded.
    pub read: Vec<PathBuf>,
}

/// What a server may do with the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerWorkspace {
    /// It cannot see the workspace.
    #[default]
    None,
    /// It can read it.
    Read,
    /// It can read and change it.
    Write,
}

/// A script that runs before or after calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookSettings {
    /// When it runs.
    pub when: HookTime,
    /// The names of the tools whose calls it runs for, as the model calls them.
    pub tools: Vec<String>,
    /// The program, by its absolute path, and its arguments. A `~/` that starts one is
    /// expanded.
    pub command: Vec<String>,
    /// More files and folders it may read, such as a program that the script calls, with `~`
    /// expanded.
    pub read: Vec<PathBuf>,
    /// How long it may take.
    pub time_limit: Duration,
    /// Whether it runs. One that is switched off keeps its place in the file.
    pub enabled: bool,
}

impl HookSettings {
    /// What the user approves of these settings, by the keys of the hook's table. The time limit is
    /// left out, and so is whether the hook is on, so a change of one of those needs no new yes.
    pub fn pinned(&self) -> BTreeMap<String, serde_json::Value> {
        [
            ("when", json!(self.when)),
            ("tools", json!(self.tools)),
            ("command", json!(self.command)),
            ("read", texts(&self.read)),
        ]
        .map(|(key, value)| (key.to_owned(), value))
        .into()
    }
}

fn texts(paths: &[PathBuf]) -> serde_json::Value {
    paths.iter().map(|path| path.to_string_lossy()).collect()
}

/// The web search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSettings {
    /// Whether the model is offered it.
    pub enabled: bool,
    /// The service that answers.
    pub provider: SearchService,
    /// The variable that holds the service's key, or none to use it without an account.
    pub key: Option<String>,
}

/// How notes about the project are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteSettings {
    /// Whether the model may propose notes in the terminal UI. Each still waits for a yes.
    pub propose: bool,
}

impl Default for NoteSettings {
    fn default() -> NoteSettings {
        NoteSettings { propose: true }
    }
}

/// The name the model calls a server's tool by.
pub fn offered_tool_name(server: &str, tool: &str) -> String {
    format!("{server}{NAME_SEPARATOR}{tool}")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ServerTable {
    command: Option<Vec<String>>,
    url: Option<String>,
    token: Option<String>,
    github_connection: Option<String>,
    #[serde(default)]
    tools: ToolList,
    credentials: Option<Vec<String>>,
    hosts: Option<Vec<String>>,
    workspace: Option<ServerWorkspace>,
    read: Option<Vec<String>>,
    timeout_s: Option<u32>,
}

/// The tools of a server: names with a word each, or names alone, which all ask.
#[derive(Debug, Deserialize)]
#[serde(
    untagged,
    expecting = "expected a list of names, or a word for each: read, ask, free or off"
)]
enum ToolList {
    Words(BTreeMap<String, ToolWord>),
    Names(Vec<String>),
}

impl Default for ToolList {
    fn default() -> ToolList {
        ToolList::Names(Vec::new())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HookTable {
    when: HookTime,
    tools: Vec<String>,
    command: Vec<String>,
    #[serde(default)]
    read: Vec<String>,
    timeout_s: Option<u32>,
    enabled: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchTable {
    enabled: Option<bool>,
    #[serde(default)]
    provider: SearchService,
    key: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NotesTable {
    propose: Option<bool>,
}

/// The servers the `[mcp]` tables describe. Fails at the first value that cannot be used.
pub(super) fn servers(
    tables: BTreeMap<String, ServerTable>,
    home: Option<&Path>,
) -> Result<BTreeMap<String, ServerSettings>, BadValue> {
    let mut servers = BTreeMap::new();
    for (index, (name, table)) in tables.into_iter().enumerate() {
        if !is_server_name(&name) {
            return Err((
                format!("mcp, entry {index}"),
                "a server's name is made of small letters, digits, '-' and single '_', and \
                 starts and ends with a letter or a digit"
                    .to_owned(),
            ));
        }
        let server = server(&name, table, home)
            .map_err(|(key, problem)| (format!("mcp.{name}.{key}"), problem))?;
        servers.insert(name, server);
    }
    Ok(servers)
}

fn server(name: &str, table: ServerTable, home: Option<&Path>) -> Result<ServerSettings, BadValue> {
    let time_limit = time_limit(table.timeout_s, SERVER_DEFAULT_SECONDS)?;
    let github = match &table.github_connection {
        Some(connection) => Some(github_place(name, connection, &table)?),
        None => None,
    };
    let tools = match table.tools {
        ToolList::Words(words) => words,
        ToolList::Names(names) => names
            .into_iter()
            .map(|name| (name, ToolWord::Ask))
            .collect(),
    };
    for (index, tool) in tools.keys().enumerate() {
        if !is_tool_name(name, tool) {
            return Err((
                format!("tools, entry {index}"),
                format!(
                    "the model calls it by {name}{NAME_SEPARATOR} and its name, which model \
                     providers take only up to {LONGEST_TOOL_NAME} letters, digits, '-' and '_'"
                ),
            ));
        }
    }
    if let Some(place) = github {
        return Ok(ServerSettings {
            place,
            tools,
            time_limit,
        });
    }
    let place = match (table.command, table.url) {
        (Some(command), None) => {
            if table.token.is_some() {
                return Err(only_with("token", "url"));
            }
            ServerPlace::Local(local_server(
                &command,
                table.credentials.unwrap_or_default(),
                table.hosts.unwrap_or_default(),
                table.workspace.unwrap_or_default(),
                &table.read.unwrap_or_default(),
                home,
            )?)
        }
        (None, Some(url)) => {
            for (key, is_set) in [
                ("credentials", table.credentials.is_some()),
                ("hosts", table.hosts.is_some()),
                ("workspace", table.workspace.is_some()),
                ("read", table.read.is_some()),
            ] {
                if is_set {
                    return Err(only_with(key, "command"));
                }
            }
            let url = hosted_address(&url).map_err(|problem| ("url".to_owned(), problem))?;
            if let Some(token) = &table.token {
                check_variable(token).map_err(|problem| ("token".to_owned(), problem))?;
                if url.scheme() != "https" {
                    // While the server is not there, any program can answer at its port.
                    let problem = "a key is sent to an address with https:// only".to_owned();
                    return Err(("token".to_owned(), problem));
                }
            }
            ServerPlace::Hosted {
                url,
                token: table.token,
            }
        }
        (Some(_), Some(_)) | (None, None) => {
            return Err((
                "command".to_owned(),
                "a server needs either command, for a program that Halter starts, or url, for a \
                 server at an address"
                    .to_owned(),
            ));
        }
    };
    Ok(ServerSettings {
        place,
        tools,
        time_limit,
    })
}

/// GitHub's own server with the sign-in `connection`, which only `/settings` writes.
fn github_place(
    name: &str,
    connection: &str,
    table: &ServerTable,
) -> Result<ServerPlace, BadValue> {
    let refused = [
        ("command", table.command.is_some()),
        ("url", table.url.is_some()),
        ("token", table.token.is_some()),
        ("credentials", table.credentials.is_some()),
        ("hosts", table.hosts.is_some()),
        ("workspace", table.workspace.is_some()),
        ("read", table.read.is_some()),
    ];
    if let Some((key, _)) = refused.into_iter().find(|(_, is_set)| *is_set) {
        return Err((
            key.to_owned(),
            "a GitHub connection can't take this setting".to_owned(),
        ));
    }
    let is_reference =
        connection.len() == 32 && connection.bytes().all(|byte| byte.is_ascii_hexdigit());
    if name != GITHUB_SERVER || !is_reference {
        return Err((
            "github_connection".to_owned(),
            "use Sign in with GitHub in /settings to set this connection".to_owned(),
        ));
    }
    Ok(ServerPlace::GitHub {
        connection: connection.to_owned(),
    })
}

fn local_server(
    command: &[String],
    credentials: Vec<String>,
    hosts: Vec<String>,
    workspace: ServerWorkspace,
    read: &[String],
    home: Option<&Path>,
) -> Result<LocalServer, BadValue> {
    for (index, name) in credentials.iter().enumerate() {
        check_variable(name).map_err(|problem| (format!("credentials[{index}]"), problem))?;
    }
    check_hosts(&hosts, "hosts")?;
    Ok(LocalServer {
        command: program_and_arguments(command, home)?,
        credentials,
        hosts,
        workspace,
        read: readable(read, home)?,
    })
}

/// The paths of a `read` list.
fn readable(read: &[String], home: Option<&Path>) -> Result<Vec<PathBuf>, BadValue> {
    let mut paths = Vec::new();
    for (index, path) in read.iter().enumerate() {
        let path = expand(path, home).map_err(|problem| (format!("read[{index}]"), problem))?;
        paths.push(path);
    }
    Ok(paths)
}

/// The hooks of a `hooks` list. A hook may name only tools that exist: Halter's
/// own and those `servers` lists. A guard on a misspelled tool would never run, and nobody would
/// notice.
pub(super) fn hooks(
    tables: Vec<HookTable>,
    servers: &BTreeMap<String, ServerSettings>,
    home: Option<&Path>,
) -> Result<Vec<HookSettings>, BadValue> {
    let mut hooks = Vec::new();
    for (index, table) in tables.into_iter().enumerate() {
        let hook = hook(table, servers, home)
            .map_err(|(key, problem)| (format!("hooks[{index}].{key}"), problem))?;
        hooks.push(hook);
    }
    Ok(hooks)
}

fn hook(
    table: HookTable,
    servers: &BTreeMap<String, ServerSettings>,
    home: Option<&Path>,
) -> Result<HookSettings, BadValue> {
    if table.tools.is_empty() {
        return Err((
            "tools".to_owned(),
            "it must name at least one tool, such as shell".to_owned(),
        ));
    }
    for (index, tool) in table.tools.iter().enumerate() {
        let is_server_tool = tool
            .split_once(NAME_SEPARATOR)
            .and_then(|(server, tool)| servers.get(server)?.tools.get(tool))
            .is_some();
        if !OWN_TOOLS.contains(&tool.as_str()) && !is_server_tool {
            return Err((
                format!("tools[{index}]"),
                format!(
                    "no tool has this name; use {}, or server{NAME_SEPARATOR}tool for a tool \
                     that an [mcp] table lists",
                    OWN_TOOLS.join(", ")
                ),
            ));
        }
    }
    hook_settings(table, home)
}

/// The settings of a hook's table, whatever tools there are.
pub(super) fn hook_settings(
    table: HookTable,
    home: Option<&Path>,
) -> Result<HookSettings, BadValue> {
    Ok(HookSettings {
        when: table.when,
        tools: table.tools,
        command: program_and_arguments(&table.command, home)?,
        read: readable(&table.read, home)?,
        time_limit: time_limit(table.timeout_s, HOOK_DEFAULT_SECONDS)?,
        enabled: table.enabled.unwrap_or(true),
    })
}

/// The web search a `[search]` table sets up, which is on unless the table says otherwise.
pub(super) fn search(table: SearchTable) -> Result<SearchSettings, BadValue> {
    if let Some(key) = &table.key {
        check_variable(key).map_err(|problem| ("search.key".to_owned(), problem))?;
    }
    Ok(SearchSettings {
        enabled: table.enabled.unwrap_or(true),
        provider: table.provider,
        key: table.key,
    })
}

/// The settings a `[notes]` table gives, with Halter's own for each key it leaves out.
pub(super) fn notes(table: &NotesTable) -> NoteSettings {
    let own = NoteSettings::default();
    NoteSettings {
        propose: table.propose.unwrap_or(own.propose),
    }
}

/// What the project tables that apply say about which servers are on.
#[derive(Debug, Default)]
pub(super) struct ServerSwitches(Vec<(usize, bool, String)>);

impl ServerSwitches {
    /// Adds what the table of `folder` says: `on` lists servers to have, and `off` those to
    /// leave out.
    pub(super) fn add(&mut self, folder: &Path, on: Vec<String>, off: Vec<String>) {
        let depth = folder.components().count();
        self.0
            .extend(on.into_iter().map(|name| (depth, false, name)));
        self.0
            .extend(off.into_iter().map(|name| (depth, true, name)));
    }

    /// The servers that are on. The deepest folder that names a server decides, and there off
    /// wins over on.
    pub(super) fn servers_on(mut self) -> BTreeSet<String> {
        self.0.sort();
        let mut servers = BTreeSet::new();
        for (_, is_off, name) in self.0 {
            if is_off {
                servers.remove(&name);
            } else {
                servers.insert(name);
            }
        }
        servers
    }
}

/// Checks that each of `names`, the project's list under `key`, is a server that `servers`
/// describes.
pub(super) fn check_project_servers(
    key: &str,
    names: &[String],
    servers: &BTreeMap<String, ServerSettings>,
) -> Result<(), BadValue> {
    match names.iter().position(|name| !servers.contains_key(name)) {
        Some(index) => Err((
            format!("{key}[{index}]"),
            "no [mcp] table has this name".to_owned(),
        )),
        None => Ok(()),
    }
}

// The checks below never quote the value they refuse: a token pasted into the wrong place
// would otherwise be printed.

/// Whether a server may have this name. With no `__` in it and no `_` at its end, the first
/// `__` of a tool's offered name always ends the server's, so no two tools share one.
fn is_server_name(name: &str) -> bool {
    let is_edge = |c: Option<char>| c.is_some_and(|c| c != '-' && c != '_');
    name.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && !name.contains(NAME_SEPARATOR)
        && is_edge(name.chars().next())
        && is_edge(name.chars().next_back())
}

/// The name of a server in the form a policy file takes, for one that is called `name` elsewhere:
/// small letters, digits and single `-` between them.
pub fn server_name_for(name: &str) -> String {
    let parts: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if parts.is_empty() {
        return "server".to_owned();
    }
    parts.join("-")
}

/// Whether every model provider takes the name `tool` is offered under.
pub fn is_tool_name(server: &str, tool: &str) -> bool {
    !tool.is_empty()
        && offered_tool_name(server, tool).len() <= LONGEST_TOOL_NAME
        && tool
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A command whose program is an absolute path and is not one that fetches the code it runs.
/// A `~/` at the start of a word is expanded, as a shell would.
fn program_and_arguments(command: &[String], home: Option<&Path>) -> Result<Vec<String>, BadValue> {
    let bad = |index: usize, problem: String| (format!("command[{index}]"), problem);
    let Some(program) = command.first() else {
        return Err(("command".to_owned(), "it must name a program".to_owned()));
    };
    if let Some(problem) = runs_code_no_yes_can_cover(program, &command[1..]) {
        return Err(bad(0, problem));
    }
    let mut words = Vec::new();
    for (index, word) in command.iter().enumerate() {
        if word.contains('\0') {
            return Err(bad(index, "it holds a zero byte".to_owned()));
        }
        if index > 0 && !word.starts_with("~/") {
            words.push(word.clone());
            continue;
        }
        let path = expand(word, home).map_err(|problem| bad(index, problem))?;
        let path = path.into_os_string().into_string();
        words.push(path.map_err(|_| bad(index, "HOME is not UTF-8 text".to_owned()))?);
    }
    Ok(words)
}

/// Why a yes to `program`, started with `arguments`, would not cover the code that runs, or none
/// when it can.
fn runs_code_no_yes_can_cover(program: &str, arguments: &[String]) -> Option<String> {
    let name = Path::new(program).file_name()?.to_str()?;
    if CONTAINERS.contains(&name) {
        return Some(format!(
            "{name} runs it in a container, outside the sandbox Halter gives each program; \
             install the program itself and give its path"
        ));
    }
    if name == "env" {
        return Some("env only starts another program; give the path of that one".to_owned());
    }
    let runs_packages = PACKAGE_RUNNERS.contains(&name)
        || (name == "bun" && first_word_is(arguments, &["x"]))
        || (name == "deno" && deno_downloads(arguments));
    runs_packages.then(|| {
        format!(
            "{name} finds or downloads the code it runs when it starts, so your yes to it would \
             not hold for what runs; install the package at a fixed version, then give the path \
             of the installed file"
        )
    })
}

/// Whether Deno, started with `arguments`, downloads what it runs, or finds it in another file.
fn deno_downloads(arguments: &[String]) -> bool {
    let is_address = |word: &String| {
        // As in `--import-map=https://...`.
        let value = word.split_once('=').filter(|_| word.starts_with('-'));
        let word = value.map_or(word.as_str(), |(_, value)| value);
        word.starts_with("https:") || word.starts_with("http:")
    };
    // An address after the script is the script's own. A flag's value can stand before it.
    let is_script = |word: &&String| {
        let ending = Path::new(word).extension().and_then(OsStr::to_str);
        !is_address(word) && ending.is_some_and(|ending| SCRIPT_ENDINGS.contains(&ending))
    };
    let is_package = |word: &String| word.starts_with("npm:") || word.starts_with("jsr:");
    first_word_is(arguments, &["x", "task", "create"])
        || arguments.iter().any(is_package)
        || arguments
            .iter()
            .take_while(|word| !is_script(word))
            .any(is_address)
}

/// Whether the first of `arguments` that is no flag is one of `words`.
fn first_word_is(arguments: &[String], words: &[&str]) -> bool {
    arguments
        .iter()
        .find(|word| !word.starts_with('-'))
        .is_some_and(|first| words.contains(&first.as_str()))
}

fn time_limit(seconds: Option<u32>, default: u32) -> Result<Duration, BadValue> {
    let seconds = seconds.unwrap_or(default);
    if !(1..=MOST_SECONDS).contains(&seconds) {
        return Err((
            "timeout_s".to_owned(),
            format!("it must be from 1 to {MOST_SECONDS} seconds"),
        ));
    }
    Ok(Duration::from_secs(u64::from(seconds)))
}

fn check_variable(name: &str) -> Result<(), String> {
    if is_variable_name(name) {
        return Ok(());
    }
    Err(
        "it must be the name of the variable that holds the credential, not the credential: \
         capital letters, digits and '_', in short words"
            .to_owned(),
    )
}

/// A hosted server's address: HTTPS, or HTTP to this machine, where nobody on the way can read it.
/// It has no user name, password or fragment, and no parameter named like a credential, since any
/// of these could hold a secret that belongs in a variable.
fn hosted_address(text: &str) -> Result<Url, String> {
    let url = Url::parse(text).map_err(|error| format!("it is not an address: {error}"))?;
    let is_this_machine = match url.host() {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain(_)) | None => false,
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && is_this_machine) {
        return Err(
            "it must start with https://, or with http://127.0.0.1 for a server on this machine"
                .to_owned(),
        );
    }
    let holds_a_key = url
        .query_pairs()
        .any(|(name, _)| ends_like_a_credential(&name.to_ascii_uppercase()));
    if !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || holds_a_key
    {
        return Err(
            "it may hold no user name, password, fragment or parameter for a key; name the \
             variable that holds the key in token"
                .to_owned(),
        );
    }
    Ok(url)
}

fn only_with(key: &str, needed: &str) -> BadValue {
    (key.to_owned(), format!("it goes with {needed} only"))
}
