//! What the settings page shows of each hook in the policy file and in the open session.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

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

/// What the record says of the one of the session's `hooks` with these settings.
pub(crate) fn set_with(hooks: &[SessionHook], settings_sha256: &str) -> Option<SetHook> {
    let mut hooks = hooks.iter();
    let hook = hooks.find(|hook| hook.settings_sha256 == settings_sha256);
    hook.map(|hook| hook.set.clone())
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
    /// The folders whose projects have it on, or where it could be turned on when it is off, with
    /// the home folder written as `~`. None are named when that is every project.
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

/// The folders of the project tables that have `hook` on for `workspace`, or none when it is on for
/// every project. When it is off, the one where turning it on would count.
fn folders_of(
    hook: &HookSettings,
    policy: &Policy,
    workspace: &Path,
    home: Option<&std::ffi::OsStr>,
) -> Vec<String> {
    let is_it = |other: &&HookSettings| other.pinned() == hook.pinned();
    let mut in_folders: Vec<(PathBuf, &Path, bool)> = Vec::new();
    for table in &policy.extensions.projects {
        let Some(folder) = fs::canonicalize(&table.folder).ok() else {
            continue;
        };
        if workspace.starts_with(&folder) {
            let same = table.hooks.iter().filter(is_it);
            in_folders.extend(same.map(|same| (folder.clone(), &*table.folder, same.enabled)));
        }
    }
    let here = policy.extensions.hooks.iter().filter(is_it);
    let on = here.filter(|same| same.enabled).count();
    let on_in_folders = in_folders.iter().filter(|(_, _, is_on)| *is_on).count();
    if on > on_in_folders {
        return Vec::new();
    }
    if on == 0 {
        let closest = in_folders
            .iter()
            .map(|(folder, _, _)| folder.components().count());
        let closest = closest.max();
        in_folders.retain(|(folder, _, _)| Some(folder.components().count()) == closest);
    } else {
        in_folders.retain(|(_, _, is_on)| *is_on);
    }
    let mut folders: Vec<String> = in_folders
        .into_iter()
        .map(|(_, folder, _)| with_home_as_tilde(folder, home.map(Path::new)))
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

#[cfg(test)]
mod tests {
    use halter_core::pins::{ApprovedPin, Pin};
    use halter_core::policy::ProjectExtensions;

    use super::*;
    use crate::hooks::tests::hook;

    /// A session's hook with these settings.
    fn in_session(settings: &HookSettings) -> SessionHook {
        SessionHook {
            settings_sha256: hook_key(settings),
            set: SetHook {
                when: settings.when,
                tools: settings.tools.clone(),
                command: settings.command.clone(),
                pin_sha256: "a".repeat(64),
            },
            is_on: true,
        }
    }

    /// A yes to each of `hooks`.
    fn yes_to(hooks: &[&HookSettings]) -> Pins {
        let yes = |settings: &&HookSettings| {
            let approved = ApprovedPin {
                approved_at: jiff::Timestamp::UNIX_EPOCH,
                pin: Pin::default(),
            };
            (hook_key(settings), approved)
        };
        let mut pins = Pins::default();
        pins.hooks = hooks.iter().map(yes).collect();
        pins
    }

    fn with(hooks: Vec<HookSettings>) -> Policy {
        let mut policy = Policy::default();
        policy.extensions.hooks = hooks;
        policy
    }

    fn listed(
        policy: &Policy,
        pins: &Result<Pins, String>,
        in_session: &[SessionHook],
    ) -> Vec<ListedHook> {
        in_policy_and_session(policy, |_| Vec::new(), pins, in_session)
    }

    #[test]
    fn a_hook_of_the_session_is_found_by_its_settings() {
        let (first, second) = (hook("/first"), hook("/second"));
        let session = [&first, &second].map(in_session);

        let found = set_with(&session, &hook_key(&second)).unwrap();

        assert_eq!(found.command, ["/second"]);
        assert_eq!(set_with(&session, &hook_key(&hook("/third"))), None);
    }

    #[test]
    fn a_hook_that_only_the_open_session_has_comes_after_those_of_the_file() {
        let (kept, gone) = (hook("/kept"), hook("/gone"));
        let session = [&gone, &kept].map(in_session);

        let listed = listed(&with(vec![kept.clone()]), &Ok(yes_to(&[&kept])), &session);

        let found: Vec<_> = listed
            .iter()
            .map(|hook| (hook.command[0].as_str(), hook.in_file.is_some()))
            .collect();
        assert_eq!(found, [("/kept", true), ("/gone", false)]);
        let of_kept = listed[0].in_file.as_ref().unwrap();
        assert_eq!(of_kept.pinned, kept.pinned());
        assert_eq!(in_the_session(&session, &of_kept.pinned), Some(&session[1]));
        assert_eq!(in_the_session(&session, &hook("/other").pinned()), None);
    }

    #[test]
    fn two_tables_that_say_the_same_are_one_hook_that_is_on_when_either_is() {
        let mut off = hook("/guard");
        off.enabled = false;
        let is_on = |hooks: &[&HookSettings]| {
            let hooks = hooks.iter().map(|&hook| hook.clone()).collect();
            let listed = listed(&with(hooks), &Ok(yes_to(&[])), &[]);
            assert_eq!(listed.len(), 1);
            listed[0].in_file.as_ref().unwrap().is_on
        };
        let on = hook("/guard");
        assert!(is_on(&[&on, &off]));
        assert!(is_on(&[&off, &on]));
        assert!(!is_on(&[&off, &off]));
    }

    #[test]
    fn a_hook_says_why_new_sessions_can_not_run_it() {
        let guard = hook("/guard");
        let mut policy = with(vec![guard.clone()]);
        let problem = |policy: &Policy, pins: &Result<Pins, String>| {
            let listed = listed(policy, pins, &[]);
            listed[0].in_file.as_ref().unwrap().problem.clone()
        };
        let mut other = guard.clone();
        other.tools.push("edit".to_owned());
        let unread = Err("the file is torn".to_owned());

        assert_eq!(problem(&policy, &Ok(yes_to(&[&guard]))), None);
        assert_eq!(
            problem(&policy, &Ok(yes_to(&[&other]))),
            Some(HookProblem::NotApproved)
        );
        assert_eq!(
            problem(&policy, &unread),
            Some(HookProblem::ApprovalsUnread("the file is torn".to_owned()))
        );
        policy.sandbox = Some(SandboxSetting::Outside);
        assert_eq!(
            problem(&policy, &Ok(yes_to(&[&guard]))),
            Some(HookProblem::Outside)
        );
    }

    #[test]
    fn the_folders_of_a_hook_are_those_whose_tables_set_it_up_here() {
        let home = std::env::temp_dir().join(format!("halter-folders-{}", std::process::id()));
        let (shop, blog) = (home.join("shop"), home.join("blog"));
        fs::create_dir_all(&shop).unwrap();
        fs::create_dir_all(&blog).unwrap();
        let home = fs::canonicalize(&home).unwrap();
        let project = |folder: &Path, hooks: &[&str]| ProjectExtensions {
            folder: folder.to_owned(),
            on: Vec::new(),
            off: Vec::new(),
            hooks: hooks.iter().map(|command| hook(command)).collect(),
            writable: Vec::new(),
        };
        // What the policy reads in the shop: its own table and the one of the folder above.
        let mut policy = with(["/all", "/some", "/both", "/all"].map(hook).to_vec());
        policy.extensions.projects = vec![
            project(&home, &["/some"]),
            project(&home.join("shop"), &["/both", "/all"]),
            project(&home.join("blog"), &["/all", "/both"]),
            project(&home.join("missing"), &["/both"]),
        ];
        let workspace = home.join("shop");
        let folders_in = |policy: &Policy, command: &str, home: Option<&Path>| {
            let home = home.map(Path::as_os_str);
            folders_of(&hook(command), policy, &workspace, home)
        };
        let folders = |command: &str, home: Option<&Path>| folders_in(&policy, command, home);

        assert_eq!(folders("/all", Some(&home)), [""; 0]);
        assert_eq!(folders("/some", Some(&home)), ["~"]);
        assert_eq!(folders("/both", Some(&home)), ["~/shop"]);
        let whole = workspace.display().to_string();
        assert_eq!(folders("/both", None), [whole]);

        // The hook of every project is off, and those of the two folders are on or off.
        let with_each = |above: bool, shop: bool| {
            let switched = |on: bool| HookSettings {
                enabled: on,
                ..hook("/guard")
            };
            let mut policy = with([false, above, shop].map(switched).to_vec());
            policy.extensions.projects = vec![
                project(&home, &["/guard"]),
                project(&workspace, &["/guard"]),
            ];
            policy.extensions.projects[0].hooks[0].enabled = above;
            policy.extensions.projects[1].hooks[0].enabled = shop;
            folders_in(&policy, "/guard", Some(&home))
        };
        assert_eq!(with_each(true, true), ["~", "~/shop"]);
        assert_eq!(with_each(true, false), ["~"]);
        assert_eq!(with_each(false, true), ["~/shop"]);
        assert_eq!(with_each(false, false), ["~/shop"]);
        fs::remove_dir_all(&home).unwrap();
    }
}
