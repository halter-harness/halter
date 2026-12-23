//! What the settings page shows of each hook in the policy file and in the open session.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use halter_core::extensions::{HookTime, SetHook};
use halter_core::hook::Hook;
use halter_core::pins::Pins;
use halter_core::policy::{HookSettings, Policy};
use halter_core::sandbox_setting::SandboxSetting;

use crate::halter_home::pins_path;
use crate::session_hooks::{hook_key, pinned_key};
use crate::ui::with_home_as_tilde;

/// What the user approves of a hook's settings, by the keys of its table.
pub(crate) type PinnedSettings = BTreeMap<String, serde_json::Value>;

/// A hook that the open session was set up with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionHook {
    /// The SHA-256 of its settings, by which it is found in the policy file.
    pub(crate) settings_sha256: String,
    /// What the record says of it.
    pub(crate) set: SetHook,
    /// Whether it runs now.
    pub(crate) is_on: bool,
}

/// The hooks a session is given, as the page knows them.
pub(crate) fn session_hooks(hooks: &[Hook]) -> Vec<SessionHook> {
    let hooks = hooks.iter().map(|hook| SessionHook {
        settings_sha256: hook.settings_sha256.clone(),
        set: hook.set.clone(),
        is_on: hook.is_on,
    });
    hooks.collect()
}

/// A hook of the policy file or of the open session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedHook {
    /// The SHA-256 of its settings.
    pub(crate) settings_sha256: String,
    /// When it runs.
    pub(crate) when: HookTime,
    /// The tools whose calls it runs for.
    pub(crate) tools: Vec<String>,
    /// The program and its arguments.
    pub(crate) command: Vec<String>,
    /// What the policy file says of it, or none when only the open session has it.
    pub(crate) in_file: Option<HookInFile>,
}

/// What the policy file says of a hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HookInFile {
    /// What names it there.
    pub(crate) pinned: PinnedSettings,
    /// The folders whose projects it is for, with the home folder written as `~`. None are named
    /// when it is for every project.
    pub(crate) folders: Vec<String>,
    /// Whether it is on.
    pub(crate) is_on: bool,
    /// Why new sessions can't run it, where they can't.
    pub(crate) problem: Option<HookProblem>,
}

/// Why new sessions can't run a hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HookProblem {
    /// The user has not approved it with these settings.
    NotApproved,
    /// Halter can't read what the user approved, for this reason.
    ApprovalsUnread(String),
    /// The policy file has new sessions run without Halter's sandbox.
    Outside,
}

/// The hooks that count in `workspace`, in the order of the policy file, and then those of
/// `in_session` that the file no longer has. Two tables that say the same are one hook, which is on
/// when either is. Their scripts are not looked at.
pub(crate) fn listed_hooks(
    policy: &Policy,
    workspace: &Path,
    in_session: &[SessionHook],
) -> Vec<ListedHook> {
    let pins = pins_path().and_then(|path| Pins::read(&path).map_err(|error| error.to_string()));
    let home = std::env::var_os("HOME");
    let folders = |hook: &HookSettings| folders_of(hook, policy, workspace, home.as_deref());
    in_policy_and_session(policy, folders, &pins, in_session)
}

fn in_policy_and_session(
    policy: &Policy,
    folders: impl Fn(&HookSettings) -> Vec<String>,
    pins: &Result<Pins, String>,
    in_session: &[SessionHook],
) -> Vec<ListedHook> {
    let mut listed: Vec<ListedHook> = Vec::new();
    for hook in &policy.extensions.hooks {
        let key = hook_key(hook);
        let same = listed
            .iter_mut()
            .find(|listed| listed.settings_sha256 == key);
        if let Some(in_file) = same.and_then(|same| same.in_file.as_mut()) {
            in_file.is_on |= hook.enabled;
            continue;
        }
        let problem = match pins {
            _ if policy.sandbox == Some(SandboxSetting::Outside) => Some(HookProblem::Outside),
            Ok(pins) if pins.hooks.contains_key(&key) => None,
            Ok(_) => Some(HookProblem::NotApproved),
            Err(why) => Some(HookProblem::ApprovalsUnread(why.clone())),
        };
        listed.push(ListedHook {
            settings_sha256: key,
            when: hook.when,
            tools: hook.tools.clone(),
            command: hook.command.clone(),
            in_file: Some(HookInFile {
                pinned: hook.pinned(),
                folders: folders(hook),
                is_on: hook.enabled,
                problem,
            }),
        });
    }
    for hook in in_session {
        let key = &hook.settings_sha256;
        if listed.iter().all(|listed| listed.settings_sha256 != *key) {
            listed.push(ListedHook {
                settings_sha256: key.clone(),
                when: hook.set.when,
                tools: hook.set.tools.clone(),
                command: hook.set.command.clone(),
                in_file: None,
            });
        }
    }
    listed
}

/// The folders of the project tables that set `hook` up for `workspace`, or none when it is set up
/// for every project.
fn folders_of(
    hook: &HookSettings,
    policy: &Policy,
    workspace: &Path,
    home: Option<&std::ffi::OsStr>,
) -> Vec<String> {
    let is_it = |other: &&HookSettings| other.pinned() == hook.pinned();
    let tables = policy.extensions.projects.iter().filter(|table| {
        let folder = fs::canonicalize(&table.folder);
        folder.is_ok_and(|folder| workspace.starts_with(folder))
    });
    let tables: Vec<_> = tables
        .flat_map(|table| table.hooks.iter().filter(is_it).map(|_| &table.folder))
        .collect();
    if policy.extensions.hooks.iter().filter(is_it).count() > tables.len() {
        return Vec::new();
    }
    let mut folders: Vec<String> = tables
        .into_iter()
        .map(|folder| with_home_as_tilde(folder, home.map(Path::new)))
        .collect();
    folders.dedup();
    folders
}

/// The hook of the open session that has these settings.
pub(crate) fn in_the_session<'a>(
    hooks: &'a [SessionHook],
    settings: &PinnedSettings,
) -> Option<&'a SessionHook> {
    let key = pinned_key(settings);
    hooks.iter().find(|hook| hook.settings_sha256 == key)
}
