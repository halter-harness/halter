//! The hooks a session runs: those the policy sets for its project. The user has to have approved
//! each as it is now, or the session does not start.

use std::sync::Arc;

use halter_core::extensions::{Extensions, HookTime, SetHook};
use halter_core::hook::Hook;
use halter_core::pins::{ApprovedPin, Pin};
use halter_core::policy::{HookSettings, Policy};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sha256::sha256_hex;

use crate::exit::Outcome;
use crate::pins_file::read_pins;
use crate::sandboxed_hook::SandboxedHook;
use crate::text_log::shown;

/// The hooks of a session in `sandbox`, in the order of the policy, which are none without a
/// sandbox of Halter's. One that is switched off is left out.
///
/// Fails when one is not approved as it is now or can't run: a session that went on without it
/// would lack a guard that the user counts on.
pub(crate) fn hooks_for_a_session(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
) -> Result<Vec<Hook>, Outcome> {
    let mut switched_on = policy.extensions.hooks.iter().filter(|hook| hook.enabled);
    let Some(sandbox) = sandbox else {
        return Ok(Vec::new());
    };
    let Some(first) = switched_on.next() else {
        return Ok(Vec::new());
    };
    let pins = read_pins()?;
    let policy = Arc::new(policy.clone());
    std::iter::once(first)
        .chain(switched_on)
        .map(|settings| {
            let approved = pins.hooks.get(&hook_key(settings));
            usable(settings, approved, &policy, sandbox)
                .map_err(|why| does_not_start(settings, &why))
        })
        .collect()
}

/// What line 0 says of a session that also has `hooks`.
pub(crate) fn with_hooks(extensions: Option<Extensions>, hooks: &[Hook]) -> Option<Extensions> {
    if hooks.is_empty() {
        return extensions;
    }
    Some(Extensions {
        hooks: hooks.iter().map(|hook| hook.set.clone()).collect(),
        ..extensions.unwrap_or_default()
    })
}

/// The name under which the pins keep a hook, which has none of its own: the SHA-256 of what a yes
/// to it covers of its settings. With other settings it is another hook, which needs its own yes.
pub(crate) fn hook_key(settings: &HookSettings) -> String {
    let settings = serde_json::to_vec(&settings.pinned());
    sha256_hex(&settings.expect("a map with text keys converts to JSON"))
}

/// The hook when it can run now, or why it can't, in words that follow a colon and end without a
/// full stop.
fn usable(
    settings: &HookSettings,
    approved: Option<&ApprovedPin>,
    policy: &Arc<Policy>,
    sandbox: &SessionSandbox,
) -> Result<Hook, String> {
    not_in_this_version(settings)?;
    let ApprovedPin { pin, .. } = approved.ok_or("you have not approved it")?;
    let runner = SandboxedHook {
        settings: settings.clone(),
        approved: pin.clone(),
        policy: Arc::clone(policy),
        sandbox: sandbox.clone(),
    };
    runner.ready()?;
    Ok(Hook {
        set: set_hook(settings, pin),
        limit: settings.time_limit,
        runner: Arc::new(runner),
    })
}

/// Fails for a hook that this version of Halter can't run.
pub(crate) fn not_in_this_version(settings: &HookSettings) -> Result<(), String> {
    match settings.when {
        HookTime::BeforeCall => Ok(()),
        HookTime::AfterCall => {
            Err("this version of Halter does not run hooks after a call yet".to_owned())
        }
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
