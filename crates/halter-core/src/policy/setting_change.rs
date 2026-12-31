//! Changes one setting in the user's policy file and leaves the rest of the file as it was.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::clock::Clock;
use crate::file_lock::FileLock;
use crate::file_swap::{FileSwap, SwapError};
use crate::policy::changed_text::{ProjectFolder, changed_text};
use crate::policy::extension_settings::GITHUB_SERVER;
use crate::policy::{
    AdvisorSettings, LARGEST_FILE, Policy, PolicyError, ServerPlace, policy_with, read_file,
    too_large,
};
use crate::sandbox::changeable_link::follow_unchangeable;
use crate::tool_word::ToolWord;
use crate::when_asked::WhenAsked;

/// The file beside the policy file that carries the lock.
const LOCK_FILE: &str = "policy.lock";

/// How long a change waits for another Halter's before it gives up.
const LOCK_WAIT: Duration = Duration::from_secs(2);

/// One setting, and the value it gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyChange {
    /// Who answers a call that needs a decision.
    WhenAsked(WhenAsked),
    /// Whether checkpoints are taken.
    Checkpoints(bool),
    /// How many days checkpoints are kept.
    CheckpointDays(u32),
    /// How many minutes a new session waits for a model that can't be reached.
    WaitForModel(u32),
    /// Whether the model is offered the web search.
    Search(bool),
    /// Whether the model may propose notes about the project.
    NoteProposals(bool),
    /// Whether the model may ask explorers about the code.
    Explorers(bool),
    /// Whether the model may ask the advisor that the user's file names. The change fails where it
    /// names none.
    Advisor(bool),
    /// The advisor's profile file, and whether the model may ask that advisor.
    NamedAdvisor(AdvisorSettings),
    /// Whether the user's file allows only models that run on this machine.
    OnlyLocal(bool),
    /// A new server under a name that the file doesn't use yet. No project has it on and none of its
    /// tools is named, so it does nothing until more is said of it.
    NewServer {
        /// The server's name.
        name: String,
        /// Where it runs. The change fails for a program that gets a part of the workspace or more
        /// files to read.
        place: ServerPlace,
    },
    /// The sign-in that Halter's own GitHub server uses. The words on its tools stay, and the user's
    /// yes to it doesn't cover another sign-in. The change fails where the file has no such server.
    GitHubConnection(String),
    /// All the tools of a server that are off. Those that the file doesn't name yet are added, and
    /// the tools with another word keep it.
    ToolsOff {
        /// The server's name.
        server: String,
        /// The tools, by the server's own names for them.
        tools: BTreeSet<String>,
    },
    /// Whether a server is on in this workspace. Other projects keep what they have.
    Server {
        /// The server's name.
        name: String,
        /// Whether it is on.
        on: bool,
    },
    /// Whether the skills of a name are on in this workspace, where the user approved them. Other
    /// projects keep what they have.
    Skill {
        /// The skill's name.
        name: String,
        /// Whether they are on.
        on: bool,
    },
    /// The word on a server's tool.
    Tool {
        /// The server's name.
        server: String,
        /// The tool, by the server's own name for it.
        tool: String,
        /// The word it gets.
        word: ToolWord,
    },
    /// Whether a hook runs, wherever else its table counts.
    Hook {
        /// The hook, by [what the user approves of its settings](crate::policy::HookSettings::pinned).
        hook: BTreeMap<String, serde_json::Value>,
        /// Whether it runs.
        on: bool,
    },
    /// Whether commands in this workspace may reach a host, as an entry of `public_hosts`. Other
    /// projects keep what they have.
    Host {
        /// The host, written as the file has it or will have it.
        host: String,
        /// Whether the entry is there.
        allowed: bool,
    },
    /// Files in this workspace that no command can read from now on.
    HideFiles {
        /// Each file's path relative to the workspace.
        files: Vec<String>,
    },
    /// Files with credentials in this workspace that the user lets commands read, so nothing asks
    /// or warns about them.
    LeaveReadable {
        /// Each file's path relative to the workspace.
        files: Vec<String>,
    },
}

impl PolicyChange {
    /// This setting with the value it has in `policy` for `workspace`, or none where the policy
    /// leaves it unset. A change to files has those of them that the policy already names.
    fn as_in(&self, policy: &Policy, workspace: &Path) -> Option<PolicyChange> {
        let extensions = &policy.extensions;
        match self {
            PolicyChange::WhenAsked(_) => policy.when_asked.map(PolicyChange::WhenAsked),
            PolicyChange::Checkpoints(_) => {
                Some(PolicyChange::Checkpoints(policy.checkpoints.enabled))
            }
            PolicyChange::CheckpointDays(_) => {
                Some(PolicyChange::CheckpointDays(policy.checkpoints.keep_days))
            }
            PolicyChange::WaitForModel(_) => {
                Some(PolicyChange::WaitForModel(policy.wait_for_model()))
            }
            PolicyChange::Search(_) => extensions
                .search
                .as_ref()
                .map(|search| PolicyChange::Search(search.enabled)),
            PolicyChange::NoteProposals(_) => {
                Some(PolicyChange::NoteProposals(extensions.notes.propose))
            }
            PolicyChange::Explorers(_) => Some(PolicyChange::Explorers(policy.explore)),
            PolicyChange::Advisor(_) => {
                let advisor = policy.advisor.as_ref()?;
                Some(PolicyChange::Advisor(advisor.enabled))
            }
            PolicyChange::NamedAdvisor(_) => policy.advisor.clone().map(PolicyChange::NamedAdvisor),
            PolicyChange::OnlyLocal(_) => Some(PolicyChange::OnlyLocal(policy.only_local.by_user)),
            PolicyChange::NewServer { name, .. } => {
                let server = extensions.servers.get(name)?;
                Some(PolicyChange::NewServer {
                    name: name.clone(),
                    place: server.place.clone(),
                })
            }
            PolicyChange::GitHubConnection(_) => {
                let server = extensions.servers.get(GITHUB_SERVER)?;
                let ServerPlace::GitHub { connection } = &server.place else {
                    return None;
                };
                Some(PolicyChange::GitHubConnection(connection.clone()))
            }
            PolicyChange::ToolsOff { server, .. } => {
                let tools = &extensions.servers.get(server)?.tools;
                let off = tools.iter().filter(|(_, word)| **word == ToolWord::Off);
                (!tools.is_empty()).then(|| PolicyChange::ToolsOff {
                    server: server.clone(),
                    tools: off.map(|(name, _)| name.clone()).collect(),
                })
            }
            PolicyChange::Server { name, .. } => Some(PolicyChange::Server {
                name: name.clone(),
                on: extensions.project_servers.contains(name),
            }),
            PolicyChange::Skill { name, .. } => Some(PolicyChange::Skill {
                name: name.clone(),
                on: !extensions.skills_off.contains(name),
            }),
            PolicyChange::Tool { server, tool, .. } => {
                let word = *extensions.servers.get(server)?.tools.get(tool)?;
                Some(PolicyChange::Tool {
                    server: server.clone(),
                    tool: tool.clone(),
                    word,
                })
            }
            PolicyChange::Hook { hook, .. } => {
                let set = extensions.hooks.iter().filter(|set| set.pinned() == *hook);
                let on = set
                    .map(|set| set.enabled)
                    .reduce(|one, other| one || other)?;
                Some(PolicyChange::Hook {
                    hook: hook.clone(),
                    on,
                })
            }
            PolicyChange::Host { host, .. } => Some(PolicyChange::Host {
                host: host.clone(),
                allowed: policy.own_public_hosts.contains(host),
            }),
            PolicyChange::HideFiles { files } => Some(PolicyChange::HideFiles {
                files: named_in(&policy.hidden, files, workspace),
            }),
            PolicyChange::LeaveReadable { files } => Some(PolicyChange::LeaveReadable {
                files: named_in(&policy.left_readable, files, workspace),
            }),
        }
    }
}

/// Those of `files`, relative to `workspace`, that `paths` names.
fn named_in(paths: &[PathBuf], files: &[String], workspace: &Path) -> Vec<String> {
    let is_named = |file: &&String| paths.contains(&workspace.join(file));
    files.iter().filter(is_named).cloned().collect()
}

/// What a change came to. Each holds the policy as the file now gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeOutcome {
    /// The setting was written.
    Written(Policy),
    /// Nothing was written: the setting in the file is no longer the one that was shown, or it
    /// has the wanted value already.
    NotWritten(Policy),
}

/// Why a setting was not changed. The file is then as it was.
#[derive(Debug, thiserror::Error)]
pub enum ChangeError {
    /// Another Halter held the lock for the whole wait.
    #[error("another Halter is saving the policy file, so nothing was changed")]
    Busy,
    /// The file, as it is or with the change, would stop a new session.
    #[error(transparent)]
    Policy(#[from] PolicyError),
    /// The file holds the setting in a layout that Halter does not edit.
    #[error("Halter can't change this setting the way {} is laid out, so change it there by hand", .path.display())]
    Layout {
        /// The file.
        path: PathBuf,
    },
    /// Another program wrote the file while the change was being made.
    #[error("another program changed {} just now, so nothing was written", .path.display())]
    FileChanged {
        /// The file.
        path: PathBuf,
    },
    /// The file could not be written.
    #[error("cannot write the policy file {}: {error}", .path.display())]
    NotWritten {
        /// The file.
        path: PathBuf,
        /// What the operating system said.
        error: io::Error,
    },
}

/// An approval of a managed sign-in can't change or switch on a replacement with the same name.
fn same_github_connection(change: &PolicyChange, shown: &Policy, current: &Policy) -> bool {
    let (PolicyChange::Tool { server: name, .. } | PolicyChange::Server { name, .. }) = change
    else {
        return true;
    };
    let place = |policy: &Policy| {
        let server = policy.extensions.servers.get(name);
        server.map(|server| server.place.clone())
    };
    let (before, after) = (place(shown), place(current));
    let is_managed =
        |place: &Option<ServerPlace>| matches!(place, Some(ServerPlace::GitHub { .. }));
    !(is_managed(&before) || is_managed(&after)) || before == after
}

/// Changes one setting in the policy file at `user_file`, and gives the policy a new session in
/// `workspace` would read. A missing file is made, readable by the user alone.
///
/// `workspace` and `home` are as [`read_policy`](crate::policy::read_policy) takes them, and
/// `shown` is the policy the user saw when they chose the change. When the setting in the file
/// is no longer the shown one, nothing is written, and neither is a yes to a reviewer other than
/// the shown one.
///
/// - Every other setting, comment and blank line stays as it was, and the result has passed the
///   checks a new session makes. A server is switched, a host allowed and a file hidden or left
///   readable in the table of this exact workspace, which is added when missing. A hook is switched in each table that sets it
///   up for this workspace, which may be one for every project.
/// - One Halter at a time changes the file. This waits up to 2 seconds on `clock` for another.
/// - The file is replaced whole, so after a failure, a kill or a full disk it is the old one or
///   the new one. Where `user_file` is a link, the file it leads to is replaced and the link
///   stays. A file that is read-only or another user's is left alone.
/// - Once this returns `Written`, the change is on the disk, as far as the disk can say. Dropping
///   the future before then changes nothing.
/// - On Linux, a sandboxed command that runs meanwhile can read a policy file outside Halter's
///   home from then on, since replacing a file undoes what hid it there. It still can't change it.
pub async fn change_policy(
    user_file: &Path,
    workspace: &Path,
    home: Option<&Path>,
    shown: &Policy,
    change: &PolicyChange,
    clock: &impl Clock,
) -> Result<ChangeOutcome, ChangeError> {
    let not_written = |error| ChangeError::NotWritten {
        path: user_file.to_owned(),
        error,
    };
    let folder = user_file.parent().unwrap_or(user_file);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .map_err(not_written)?;
    let _lock = FileLock::take(&folder.join(LOCK_FILE), LOCK_WAIT, clock)
        .await
        .map_err(not_written)?
        .ok_or(ChangeError::Busy)?;

    let old = read_file(user_file, nix::fcntl::OFlag::empty())?;
    let policy_of =
        |text: Option<&str>| policy_with(text.map(|text| (user_file, text)), workspace, home);
    let current = policy_of(old.as_deref())?;
    let value = change.as_in(&current, workspace);
    let same_reviewer =
        *change != PolicyChange::WhenAsked(WhenAsked::Review) || current.review == shown.review;
    let profile = |policy: &Policy| {
        policy
            .advisor
            .as_ref()
            .map(|advisor| advisor.profile.clone())
    };
    let same_advisor =
        *change != PolicyChange::Advisor(true) || profile(&current) == profile(shown);
    if value != change.as_in(shown, workspace)
        || value.as_ref() == Some(change)
        || !(same_reviewer && same_advisor)
        || !same_github_connection(change, shown, &current)
    {
        return Ok(ChangeOutcome::NotWritten(current));
    }
    let is_made =
        |text: &str| Ok(change.as_in(&policy_of(Some(text))?, workspace).as_ref() == Some(change));
    let project = ProjectFolder { workspace, home };
    let layout = || ChangeError::Layout {
        path: user_file.to_owned(),
    };
    let new = changed_text(old.as_deref().unwrap_or_default(), change, project, is_made)?
        .ok_or_else(layout)?;
    if new.len() as u64 > LARGEST_FILE {
        return Err(too_large(user_file).into());
    }
    let policy = policy_of(Some(&new))?;
    if change.as_in(&policy, workspace).as_ref() != Some(change) {
        return Err(layout());
    }
    // The place can't be led elsewhere here: a session starts only when no command can reach a
    // link on the way.
    let target = std::path::absolute(user_file)
        .map(|path| follow_unchangeable(&path, |_| false))
        .map_err(not_written)?
        .map_err(|_| not_written(io::ErrorKind::PermissionDenied.into()))?;
    FileSwap::prepare(&target, &new)
        .map_err(not_written)?
        .put_in_place(old.as_deref())
        .map_err(|error| match error {
            SwapError::FileChanged => ChangeError::FileChanged {
                path: user_file.to_owned(),
            },
            SwapError::Io(error) => not_written(error),
        })?;
    Ok(ChangeOutcome::Written(policy))
}
