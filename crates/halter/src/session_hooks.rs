//! The hooks a session runs: those the policy sets for its project. The user has to have approved
//! each as it is now, or the session does not start.

use std::collections::BTreeMap;
use std::sync::Arc;

use halter_core::extensions::{Extensions, SetHook};
use halter_core::hook::Hook;
use halter_core::pins::Pin;
use halter_core::policy::{HookSettings, Policy};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sha256::sha256_hex;

use crate::exit::Outcome;
use crate::pins_file::read_pins;
use crate::sandboxed_hook::SandboxedHook;
use crate::text_log::shown;

/// The hooks of a session in `sandbox`, in the order of the policy, which are none without a
/// sandbox of Halter's. One that is switched off is there when the user approved it, so that they
/// can switch it on while the session is open.
///
/// Fails when one that is on is not approved as it is now or can't run: a session that went on
/// without it would lack a guard that the user counts on.
pub(crate) fn hooks_for_a_session(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
) -> Result<Vec<Hook>, Outcome> {
    let hooks = &policy.extensions.hooks;
    let Some(sandbox) = sandbox.filter(|_| !hooks.is_empty()) else {
        return Ok(Vec::new());
    };
    let pins = match read_pins() {
        Ok(pins) => pins,
        // Nothing that is on needs them.
        Err(_) if hooks.iter().all(|hook| !hook.enabled) => return Ok(Vec::new()),
        Err(why) => return Err(why),
    };
    let policy = Arc::new(policy.clone());
    let mut given = Vec::new();
    for settings in each_once(hooks) {
        let approved = pins.hooks.get(&hook_key(settings));
        let hook = approved.map(|approved| hook(settings, &approved.pin, &policy, sandbox));
        if settings.enabled {
            let hook = usable(hook).map_err(|why| does_not_start(settings, &why))?;
            given.push(hook);
        } else {
            given.extend(hook);
        }
    }
    Ok(given)
}

/// The hooks with those that say the same as one: a table for every project and one of this
/// project can name the same script, which then runs once for each call. It is on when any is, and
/// goes by the first of them that is on.
fn each_once(hooks: &[HookSettings]) -> Vec<&HookSettings> {
    let mut once: Vec<&HookSettings> = Vec::new();
    for hook in hooks {
        match once
            .iter_mut()
            .find(|other| other.pinned() == hook.pinned())
        {
            Some(other) if !other.enabled => *other = hook,
            Some(_) => {}
            None => once.push(hook),
        }
    }
    once
}

/// The hook when the user approved it and it can run now, or why it can't, in words that follow a
/// colon and end without a full stop.
fn usable(approved: Option<Hook>) -> Result<Hook, String> {
    let hook = approved.ok_or("you have not approved it")?;
    hook.runner.check()?;
    Ok(hook)
}

/// What line 0 says of a session that also has those of `hooks` that are on.
pub(crate) fn with_hooks(extensions: Option<Extensions>, hooks: &[Hook]) -> Option<Extensions> {
    let on = hooks.iter().filter(|hook| hook.is_on);
    let hooks: Vec<SetHook> = on.map(|hook| hook.set.clone()).collect();
    if hooks.is_empty() {
        return extensions;
    }
    Some(Extensions {
        hooks,
        ..extensions.unwrap_or_default()
    })
}

/// The name under which the pins keep a hook, which has none of its own: the SHA-256 of what a yes
/// to it covers of its settings. With other settings it is another hook, which needs its own yes.
pub(crate) fn hook_key(settings: &HookSettings) -> String {
    pinned_key(&settings.pinned())
}

/// The same for what a yes covers of a hook's settings.
pub(crate) fn pinned_key(pinned: &BTreeMap<String, serde_json::Value>) -> String {
    let settings = serde_json::to_vec(pinned);
    sha256_hex(&settings.expect("a map with text keys converts to JSON"))
}

/// The hook that the user approved as `pin`.
fn hook(
    settings: &HookSettings,
    pin: &Pin,
    policy: &Arc<Policy>,
    sandbox: &SessionSandbox,
) -> Hook {
    Hook {
        set: set_hook(settings, pin),
        settings_sha256: hook_key(settings),
        is_on: settings.enabled,
        limit: settings.time_limit,
        runner: Arc::new(SandboxedHook {
            settings: settings.clone(),
            approved: pin.clone(),
            policy: Arc::clone(policy),
            sandbox: sandbox.clone(),
        }),
    }
}

fn set_hook(settings: &HookSettings, pin: &Pin) -> SetHook {
    SetHook {
        when: settings.when,
        tools: settings.tools.clone(),
        command: settings.command.clone(),
        pin_sha256: pin.sha256(),
    }
}

fn does_not_start(settings: &HookSettings, why: &str) -> Outcome {
    let program = program(settings);
    Outcome::CannotRun(shown(&format!(
        "the hook {program} can't run: {why}. Look at it with `halter hooks`, or set `enabled = \
         false` in its table in the policy file to work without it"
    )))
}

/// The path of a hook's program, by which messages name the hook.
pub(crate) fn program(settings: &HookSettings) -> &str {
    settings.command.first().map_or("", String::as_str)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::hooks::tests::hook;

    #[test]
    fn tables_that_say_the_same_are_one_hook_which_goes_by_the_first_that_is_on() {
        let guard = |enabled: bool, seconds: u64| HookSettings {
            enabled,
            time_limit: Duration::from_secs(seconds),
            ..hook("/guard")
        };
        let other = hook("/other");
        for (tables, expected) in [
            (vec![guard(true, 1), guard(true, 2)], guard(true, 1)),
            (vec![guard(false, 1), guard(true, 2)], guard(true, 2)),
            (vec![guard(true, 1), guard(false, 2)], guard(true, 1)),
        ] {
            let tables = [tables, vec![other.clone()]].concat();
            assert_eq!(each_once(&tables), [&expected, &other]);
        }
        let off = [guard(false, 1), guard(false, 2)];
        let once = each_once(&off);
        assert_eq!((once.len(), once[0].enabled), (1, false));
    }
}
