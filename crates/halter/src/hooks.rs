//! `halter hooks`: lists the hooks of the policy file, shows the user each one that needs a yes,
//! and writes down the yes.
//!
//! The yes covers what was shown and nothing else: the script on the page is the one whose hash is
//! approved.

use std::fs;
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::extension_install::ExtensionInstall;
use halter_core::pinned_files::PinnedEntry;
use halter_core::pins::{ApprovedPin, Pin};
use halter_core::policy::{ExtensionSettings, HookSettings};
use halter_core::sha256::sha256_hex;
use jiff::tz::TimeZone;

use crate::exit::Outcome;
use crate::hook_page::{HookPage, Script, ScriptText, projects_words, when_words};
use crate::install_facts::InstallFacts;
use crate::listed_hooks::PinnedSettings;
use crate::own_runtime::wait_here;
use crate::page_command::{Ending, can_ask, unless_stopped, width};
use crate::page_lines::{groups_text, keys, or_none};
use crate::pins_file::{read_pins, write_pins};
use crate::policy_file::policy_file;
use crate::review_place::ReviewPlace;
use crate::session_hooks::{hook_key, pinned_key, program};
use crate::standing::{Standing, day};
use crate::typed_answer::{ask, is_yes, print};

/// The most bytes of a script that a page shows. A guard is a few lines, and nobody reads more
/// than this on a terminal.
const MOST_SCRIPT_BYTES: u64 = 32 * 1024;

/// Lists the hooks, and asks about each that needs a yes when someone can answer.
pub(crate) fn hooks() -> Outcome {
    unless_stopped(list_and_ask(width()), "stopped")
}

/// A hook of the policy file, with the folders of the projects it is for. Without one it is for
/// every project.
struct Listed {
    settings: HookSettings,
    projects: Vec<String>,
}

/// Where a hook stands.
enum State {
    /// The user approved it on this day, and it is still the same.
    Ready(String),
    /// It needs a yes, which its page asks for.
    Waiting(Box<HookPage>, Pin),
    /// It can't be approved, for this reason.
    Broken(String),
}

/// A hook as it was read for a review, which is what a yes to it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadHook {
    /// Its table in the policy file.
    pub(crate) settings: HookSettings,
    /// The settings and the files that were read.
    pub(crate) pin: Pin,
}

impl ReadHook {
    /// Reads the hook of the policy file with these `settings` for the project in `workspace`, with
    /// all that there is to show of it in rows of at most `width` columns. Says why where there is
    /// nothing to approve.
    pub(crate) fn read(
        settings: &PinnedSettings,
        workspace: &Path,
        width: usize,
    ) -> Result<(ReadHook, String), String> {
        let read = wait_here(read_hook(&pinned_key(settings), workspace, width))?;
        read.map_err(|outcome| outcome.status_and_last_line().1)
    }

    /// Keeps the user's yes to it for the project in `workspace`, given at the time of `clock`.
    /// Fails with the reason when it can't be kept, also when the hook is no longer as it was
    /// shown.
    pub(crate) fn approve(&self, workspace: &Path, clock: &impl Clock) -> Result<(), String> {
        let (now, _) = ReadHook::read(&self.settings.pinned(), workspace, 80)?;
        if now.pin != self.pin {
            return Err("it has changed since you were shown it".to_owned());
        }
        let kept = approve(&self.settings, self.pin.clone(), clock);
        kept.map_err(|outcome| outcome.status_and_last_line().1)
    }
}

async fn read_hook(
    key: &str,
    workspace: &Path,
    width: usize,
) -> Result<(ReadHook, String), Outcome> {
    let place = ReviewPlace::new()?;
    let hooks = listed(&place.policy.extensions);
    let cannot = |why: &str| Outcome::CannotRun(why.to_owned());
    let hook = hooks.iter().find(|hook| hook_key(&hook.settings) == key);
    let hook = hook.ok_or_else(|| cannot("policy.toml doesn't have it any more"))?;
    let pins = read_pins()?;
    let install = place
        .hook_install(&place.sandbox()?, &hook.settings, Some(workspace))
        .await;
    match state(hook, pins.hooks.get(key), install) {
        State::Waiting(page, pin) => {
            let settings = hook.settings.clone();
            Ok((ReadHook { settings, pin }, page.text(width)))
        }
        State::Ready(day) => Err(cannot(&format!("you approved it already, on {day}"))),
        State::Broken(why) => Err(Outcome::CannotRun(why)),
    }
}

async fn list_and_ask(width: usize) -> Result<Ending, Outcome> {
    let place = ReviewPlace::new()?;
    let hooks = listed(&place.policy.extensions);
    if hooks.is_empty() {
        let line = format!("no hook is set up in {}", policy_file());
        return Ok((String::new(), Outcome::Shown(line)));
    }
    let sandbox = place.sandbox()?;
    let pins = read_pins()?;
    let mut groups = Vec::new();
    let mut waiting = Vec::new();
    let mut can_run = 0;
    for hook in &hooks {
        let approved = pins.hooks.get(&hook_key(&hook.settings));
        let install = place.hook_install(&sandbox, &hook.settings, None).await;
        let state = (hook.settings.enabled).then(|| state(hook, approved, install));
        groups.push((
            program(&hook.settings).to_owned(),
            facts(hook, state.as_ref()),
        ));
        match state {
            Some(State::Ready(_)) => can_run += 1,
            Some(State::Waiting(page, pin)) => waiting.push((page, pin)),
            Some(State::Broken(_)) | None => {}
        }
    }
    let list = groups_text(&format!("The hooks in {}", policy_file()), &groups, width);
    if waiting.is_empty() || !can_ask() {
        let on = hooks.iter().filter(|hook| hook.settings.enabled).count();
        let line = format!("{can_run} of {on} can run");
        if can_run == on {
            return Ok((list, Outcome::Shown(line)));
        }
        let line = format!("{line}, and no session starts while one of its hooks can't");
        return Ok((list, Outcome::Shown(line)));
    }
    print(&format!("{list}\n"))?;
    ask_about(&waiting, width).await
}

/// Shows each page and writes down each yes as soon as it is given.
async fn ask_about(waiting: &[(Box<HookPage>, Pin)], width: usize) -> Result<Ending, Outcome> {
    let keys = keys(
        &[
            ("y", "approve this hook"),
            ("n", "leave it, as Enter alone does"),
        ],
        width,
    );
    let mut approved = 0;
    for (page, pin) in waiting {
        if is_yes(&ask(&(page.text(width) + &keys)).await?) {
            approve(&page.settings, pin.clone(), &SystemClock)?;
            approved += 1;
        }
    }
    let line = format!("approved {approved} of {} hooks", waiting.len());
    Ok((String::new(), Outcome::Shown(line)))
}

/// Every hook of the policy file once, those for all projects first. Two tables that say the same
/// share one yes.
fn listed(extensions: &ExtensionSettings) -> Vec<Listed> {
    let everywhere = extensions.hooks.iter().map(|hook| (hook, None));
    let in_projects = extensions.projects.iter().flat_map(|project| {
        let folder = project.folder.display().to_string();
        let hooks = project.hooks.iter();
        hooks.map(move |hook| (hook, Some(folder.clone())))
    });
    let mut listed: Vec<Listed> = Vec::new();
    for (hook, folder) in everywhere.chain(in_projects) {
        match listed.iter_mut().find(|other| other.settings == *hook) {
            // One for every project is for this one too.
            Some(same) if same.projects.is_empty() => {}
            Some(same) => same.projects.extend(folder),
            None => listed.push(Listed {
                settings: hook.clone(),
                projects: folder.into_iter().collect(),
            }),
        }
    }
    listed
}

fn state(
    hook: &Listed,
    approved: Option<&ApprovedPin>,
    install: Result<ExtensionInstall, String>,
) -> State {
    let install = match (install, approved) {
        (Ok(install), Some(yes)) => install.with_approved_caches(&yes.pin.files),
        (Ok(install), None) => install,
        (Err(why), _) => return State::Broken(why),
    };
    let scripts = match scripts(&hook.settings, &install) {
        Ok(scripts) => scripts,
        Err(why) => return State::Broken(why),
    };
    let pin = Pin {
        settings: hook.settings.pinned(),
        files: install.pinned().clone(),
        ..Pin::default()
    };
    let standing = match approved {
        None => Standing::New,
        Some(yes) if yes.pin == pin => {
            return State::Ready(day(yes.approved_at, &TimeZone::system()));
        }
        Some(yes) => Standing::since(yes.approved_at, &yes.pin, &pin),
    };
    let page = HookPage {
        standing,
        settings: hook.settings.clone(),
        projects: hook.projects.clone(),
        files: InstallFacts::of(&install),
        scripts,
    };
    State::Waiting(Box::new(page), pin)
}

fn facts(hook: &Listed, state: Option<&State>) -> Vec<(&'static str, String)> {
    let state = match state {
        None => "switched off in the policy file".to_owned(),
        Some(State::Ready(day)) => format!("approved on {day}"),
        Some(State::Waiting(page, _)) => match &page.standing {
            Standing::New => "not approved".to_owned(),
            Standing::Approved { day, changes } => {
                format!(
                    "changed since you approved it on {day}: {}",
                    changes.join(", ")
                )
            }
        },
        Some(State::Broken(why)) => format!("can't run: {why}."),
    };
    vec![
        ("State", state),
        ("When", when_words(hook.settings.when).to_owned()),
        ("Tools", or_none(&hook.settings.tools)),
        ("Projects", projects_words(&hook.projects)),
    ]
}

/// The files that the hook's command names, with their text. Fails when one is not what `install`
/// holds, since the page must show what the yes covers.
fn scripts(settings: &HookSettings, install: &ExtensionInstall) -> Result<Vec<Script>, String> {
    let mut scripts: Vec<Script> = Vec::new();
    for word in &settings.command {
        let Ok(path) = Path::new(word).canonicalize() else {
            continue;
        };
        let path = path.display().to_string();
        let Some(PinnedEntry::File(sha256)) = install.pinned().entries().get(&path) else {
            continue;
        };
        if scripts.iter().any(|script| script.path == path) {
            continue;
        }
        let text = script_text(&path, sha256)?;
        scripts.push(Script { path, text });
    }
    Ok(scripts)
}

fn script_text(path: &str, sha256: &str) -> Result<ScriptText, String> {
    let bytes = fs::read(path).map_err(|error| format!("cannot read {path}: {error}"))?;
    if sha256_hex(&bytes) != sha256 {
        return Err(format!("{path} changed while Halter read it. Try again"));
    }
    let length = bytes.len() as u64;
    match String::from_utf8(bytes) {
        Ok(text) if text.contains('\0') => Ok(ScriptText::NotText),
        Ok(text) if length <= MOST_SCRIPT_BYTES => Ok(ScriptText::Whole(text)),
        Ok(_) => Ok(ScriptText::TooLong(length)),
        Err(_) => Ok(ScriptText::NotText),
    }
}

fn approve(settings: &HookSettings, pin: Pin, clock: &impl Clock) -> Result<(), Outcome> {
    // Read again, since the user may have approved something else while this waited.
    let mut pins = read_pins()?;
    let approved = ApprovedPin {
        approved_at: clock.now(),
        pin,
    };
    pins.hooks.insert(hook_key(settings), approved);
    write_pins(&pins)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::time::Duration;

    use halter_core::extensions::HookTime;
    use halter_core::policy::ProjectExtensions;

    use super::*;

    /// A hook that runs `command` before each command, for ten seconds at most, and is on.
    pub(crate) fn hook(command: &str) -> HookSettings {
        HookSettings {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec![command.to_owned()],
            read: Vec::new(),
            time_limit: Duration::from_secs(10),
            enabled: true,
        }
    }

    #[test]
    fn a_hook_of_two_projects_is_listed_once_and_one_for_all_names_none() {
        let project = |folder: &str, commands: &[&str]| ProjectExtensions {
            folder: folder.into(),
            hooks: commands.iter().map(|command| hook(command)).collect(),
            on: Vec::new(),
            off: Vec::new(),
            writable: Vec::new(),
        };
        let extensions = ExtensionSettings {
            hooks: vec![hook("/all")],
            projects: vec![
                project("/shop", &["/some", "/all"]),
                project("/blog", &["/other", "/some"]),
            ],
            ..ExtensionSettings::default()
        };
        let listed = listed(&extensions);
        let listed: Vec<(&str, String)> = listed
            .iter()
            .map(|hook| (program(&hook.settings), hook.projects.join(" ")))
            .collect();
        let expected = [("/all", ""), ("/some", "/shop /blog"), ("/other", "/blog")];
        assert_eq!(
            listed,
            expected.map(|(name, projects)| (name, projects.to_owned()))
        );
    }

    #[test]
    fn other_settings_make_another_hook_and_another_time_limit_does_not() {
        let key = |change: fn(&mut HookSettings)| {
            let mut settings = hook("/opt/guard.sh");
            change(&mut settings);
            hook_key(&settings)
        };
        let approved = key(|_| {});
        assert_eq!(
            key(|hook| hook.time_limit = Duration::from_secs(60)),
            approved
        );
        assert_eq!(key(|hook| hook.enabled = false), approved);
        assert_ne!(key(|hook| hook.when = HookTime::AfterCall), approved);
        assert_ne!(key(|hook| hook.tools.push("edit".to_owned())), approved);
        assert_ne!(key(|hook| hook.command.push("-v".to_owned())), approved);
        assert_ne!(key(|hook| hook.read.push("/opt/tools".into())), approved);
    }

    #[test]
    fn a_script_is_shown_whole_up_to_32_kib_and_only_when_it_is_text() {
        let path = std::env::temp_dir().join(format!("halter-hook-text-{}", std::process::id()));
        let shown = |bytes: &[u8]| {
            fs::write(&path, bytes).unwrap();
            script_text(path.to_str().unwrap(), &sha256_hex(bytes))
        };
        let most = "x".repeat(32 * 1024);
        assert_eq!(shown(most.as_bytes()), Ok(ScriptText::Whole(most.clone())));
        let longer = most + "x";
        assert_eq!(
            shown(longer.as_bytes()),
            Ok(ScriptText::TooLong(32 * 1024 + 1))
        );
        assert_eq!(shown(b"echo \0"), Ok(ScriptText::NotText));
        assert_eq!(shown(b"\xff\xfe"), Ok(ScriptText::NotText));
        let changed = script_text(path.to_str().unwrap(), "77aa");
        assert!(
            changed
                .unwrap_err()
                .contains("changed while Halter read it")
        );
        fs::remove_file(&path).unwrap();
    }
}
