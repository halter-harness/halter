//! The user's policy file and the project's rule file, read once when a session starts.
//!
//! The user's file lives in Halter's home folder, outside every workspace, and can allow hosts,
//! pass variables, hide paths and widen the writable folders of a project. The project's file
//! lives inside the workspace, where the agent works, so it may only add rules.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::OFlag;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::host_rule::check_host;
use crate::profile::{is_variable_name, toml_problem, type_problem};
use crate::sandbox_setting::SandboxSetting;
use crate::sha256::sha256_hex;

/// Where a project keeps its own rules, relative to the workspace.
pub const PROJECT_RULES_FILE: &str = ".halter/policy.toml";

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
    /// The hosts commands may reach, as written: the file's own and those of each project table
    /// that applies.
    pub allowed_hosts: Vec<String>,
    /// The environment variables passed to every command beyond Halter's own list.
    pub pass: Vec<String>,
    /// The paths hidden from commands beyond Halter's own list, with `~` expanded.
    pub hidden: Vec<PathBuf>,
    /// The folders commands may write beyond the workspace, from the project tables that apply,
    /// with `~` expanded.
    pub writable: Vec<PathBuf>,
    /// Whether a project table that applies opens the machine's local ports to commands.
    pub loopback: bool,
    /// The rules of both files, the user's first.
    pub rules: Vec<SourcedRule>,
    /// The files that were read, the user's first. A file that does not exist is not listed.
    pub sources: Vec<PolicySource>,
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
    #[error("the policy file {} is not valid: {problem}", .path.display())]
    NotValid {
        /// The file.
        path: PathBuf,
        /// What is wrong, with the line and the key where toml names them.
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

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct UserFile {
    sandbox: Option<SandboxSetting>,
    #[serde(default)]
    network: NetworkTable,
    #[serde(default)]
    environment: EnvironmentTable,
    #[serde(default)]
    files: FilesTable,
    #[serde(default)]
    project: Vec<ProjectTable>,
    #[serde(default)]
    rules: RulesTable,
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectTable {
    path: String,
    #[serde(default)]
    writable: Vec<String>,
    #[serde(default)]
    allowed_hosts: Vec<String>,
    #[serde(default)]
    loopback: bool,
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
/// agent can write it.
pub fn read_policy(
    user_file: Option<&Path>,
    workspace: &Path,
    home: Option<&Path>,
) -> Result<Policy, PolicyError> {
    let mut policy = Policy::default();
    if let Some(path) = user_file
        && let Some(text) = read_file(path, OFlag::empty(), &mut policy.sources)?
    {
        let file: UserFile = parse(&text, path)?;
        apply_user_file(file, path, workspace, home, &mut policy)?;
    }
    let project_path = workspace.join(PROJECT_RULES_FILE);
    if user_file.is_some_and(|user_file| same_file(user_file, &project_path)) {
        return Ok(policy);
    }
    if let Some(text) = read_file(&project_path, OFlag::O_NOFOLLOW, &mut policy.sources)? {
        let file = project_file(&text, &project_path)?;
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

/// A file's text, or none when it does not exist. A file that was read is added to `sources`.
///
/// The file is opened without waiting, with `flags` added, and must be a plain file, so a pipe
/// or a device in its place is refused rather than read forever.
fn read_file(
    path: &Path,
    flags: OFlag,
    sources: &mut Vec<PolicySource>,
) -> Result<Option<String>, PolicyError> {
    let not_valid = |problem: &str| PolicyError::NotValid {
        path: path.to_owned(),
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
        return Err(not_valid("it is larger than 1 MiB"));
    }
    sources.push(PolicySource {
        path: path.to_owned(),
        sha256: sha256_hex(&bytes),
    });
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| not_valid("it is not UTF-8 text"))
}

/// Parses a policy file's text into its shape.
///
/// A message names the line and the key, and leaves out the file's longer strings: serde quotes
/// a value it refuses, and a token pasted into the wrong place would otherwise be printed.
fn parse<T: DeserializeOwned>(text: &str, path: &Path) -> Result<T, PolicyError> {
    let not_valid = |problem| PolicyError::NotValid {
        path: path.to_owned(),
        problem,
    };
    let table: toml::Table =
        toml::from_str(text).map_err(|error| not_valid(toml_problem(text, &error)))?;
    toml::from_str(text).map_err(|error| {
        let message = type_problem(&toml::Value::Table(table), &error);
        not_valid(match error.span() {
            Some(span) => {
                let line = text[..span.start].matches('\n').count() + 1;
                format!("line {line}: {message}")
            }
            None => message,
        })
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
    check_hosts(&file.network.allowed_hosts, "network.allowed_hosts")
        .map_err(|(key, problem)| bad(&key, problem))?;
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
    for (index, project) in file.project.into_iter().enumerate() {
        let key = |field: &str| format!("project[{index}].{field}");
        let folder = expand(&project.path, home).map_err(|problem| bad(&key("path"), problem))?;
        let mut writable = Vec::new();
        for (entry, folder) in project.writable.iter().enumerate() {
            let entry_key = key(&format!("writable[{entry}]"));
            let folder = expand(folder, home).map_err(|problem| bad(&entry_key, problem))?;
            writable.push(folder);
        }
        check_hosts(&project.allowed_hosts, &key("allowed_hosts"))
            .map_err(|(key, problem)| bad(&key, problem))?;
        if applies_to(&folder, workspace) {
            policy.writable.append(&mut writable);
            policy.allowed_hosts.extend(project.allowed_hosts);
            policy.loopback |= project.loopback;
        }
    }
    add_rules(file.rules, path, &mut policy.rules)
}

/// Whether a project table for `folder` applies to `workspace`: the workspace is that folder or
/// a folder under it, once links are followed.
fn applies_to(folder: &Path, workspace: &Path) -> bool {
    // A folder that does not exist, or cannot be looked at, cannot hold the workspace either, so
    // its table is left out rather than stopping every session.
    fs::canonicalize(folder).is_ok_and(|folder| workspace.starts_with(folder))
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
        Some(below) => Ok(home.join(below)),
        None if rest.is_empty() => Ok(home.to_owned()),
        // `~name` means another user's home, which Halter does not look up.
        None => Err(not_absolute()),
    }
}

/// A frozen path, which must be relative to the workspace and stay inside it.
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
fn check_hosts(hosts: &[String], list: &str) -> Result<(), (String, String)> {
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

/// Checks a rule's words: at least one, and none empty.
fn check_words(words: &[String]) -> Result<(), String> {
    if words.is_empty() || words.iter().any(String::is_empty) {
        return Err("each rule needs at least one word, and no word may be empty".to_owned());
    }
    Ok(())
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
    let singular = name.strip_suffix('S').unwrap_or(name);
    if CREDENTIAL_ENDINGS
        .iter()
        .any(|ending| singular.ends_with(ending))
        || CREDENTIAL_NAMES.contains(&name)
    {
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
    }
}
