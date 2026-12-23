//! The `--sandbox` flag, and which sandbox a new session runs its commands in.

use clap::ValueEnum;
use halter_core::policy::{Policy, PolicyRule};
use halter_core::sandbox_setting::SandboxSetting;

use crate::exit::Outcome;

/// The sandboxes `--sandbox` can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum SandboxChoice {
    /// A container or a virtual machine around Halter holds the commands, so Halter adds no
    /// sandbox of its own.
    Outside,
    /// The operating system's sandbox: bubblewrap on Linux, Seatbelt on macOS.
    Os,
}

/// The sandbox a new session uses: the flag's, else the policy's, else `os`. Fails with a
/// message when the choice is one this system cannot provide, so a session never runs without
/// a sandbox it was not told to go without.
pub(crate) fn sandbox_setting(
    flag: Option<SandboxChoice>,
    policy: &Policy,
) -> Result<SandboxSetting, Outcome> {
    let setting = match flag {
        Some(SandboxChoice::Outside) => SandboxSetting::Outside,
        Some(SandboxChoice::Os) => SandboxSetting::Os,
        None => policy.sandbox.unwrap_or(SandboxSetting::Os),
    };
    match setting {
        SandboxSetting::Outside => Ok(setting),
        SandboxSetting::Os if cfg!(any(target_os = "linux", target_os = "macos")) => Ok(setting),
        SandboxSetting::Os => Err(Outcome::CannotRun(
            "the os setting needs a sandbox, and this system has none Halter can use; set sandbox = \"outside\" when a container or a virtual machine holds Halter, \
             or pass --sandbox outside"
                .to_owned(),
        )),
    }
}

/// The names of the policy's settings that `setting` leaves unapplied, empty when it applies
/// them all.
pub(crate) fn unapplied_settings(setting: SandboxSetting, policy: &Policy) -> Vec<&'static str> {
    match setting {
        SandboxSetting::Os => Vec::new(),
        SandboxSetting::Outside => [
            ("network.allowed_hosts", !policy.allowed_hosts.is_empty()),
            ("environment.pass", !policy.pass.is_empty()),
            ("files.hidden", !policy.hidden.is_empty()),
            ("project.writable", !policy.writable.is_empty()),
            ("project.loopback", policy.loopback),
            (
                "rules.frozen",
                policy
                    .rules
                    .iter()
                    .any(|sourced| matches!(sourced.rule, PolicyRule::Frozen(_))),
            ),
            (
                "rules.refused_hosts",
                policy
                    .rules
                    .iter()
                    .any(|sourced| matches!(sourced.rule, PolicyRule::RefusedHost(_))),
            ),
        ]
        .into_iter()
        .filter_map(|(name, set)| set.then_some(name))
        // A command there can reach Halter's home and so the approvals, and a server's key.
        .chain(extension_tables(policy))
        .collect(),
    }
}

/// The names of the policy's tables that set up something for this workspace to run or ask.
fn extension_tables(policy: &Policy) -> impl Iterator<Item = &'static str> {
    let extensions = &policy.extensions;
    [
        ("mcp", !extensions.project_servers.is_empty()),
        ("search", extensions.search.is_some()),
        ("hooks", !extensions.hooks.is_empty()),
    ]
    .into_iter()
    .filter_map(|(name, set)| set.then_some(name))
}

/// A line for each reason the session runs without some of the policy's settings, so a policy
/// that is ignored is never ignored quietly.
pub(crate) fn unapplied_settings_warnings(setting: SandboxSetting, policy: &Policy) -> Vec<String> {
    let mut lines = Vec::new();
    let unapplied = unapplied_settings(setting, policy);
    if !unapplied.is_empty() {
        lines.push(format!(
            "the sandbox is outside, so Halter does not apply the policy's {}",
            unapplied.join(", ")
        ));
    }
    // TODO: each name goes once sessions use its table.
    let unused: Vec<_> = extension_tables(policy)
        .filter(|table| *table != "mcp")
        .collect();
    if setting == SandboxSetting::Os && !unused.is_empty() {
        lines.push(format!(
            "this version of Halter reads the policy's {} and does not use them yet",
            unused.join(", ")
        ));
    }
    lines
}

/// Says the `unapplied_settings_warnings` on standard error.
#[expect(
    clippy::print_stderr,
    reason = "the warnings go to the terminal before the session starts"
)]
pub(crate) fn warn_of_unapplied_settings(setting: SandboxSetting, policy: &Policy) {
    for line in unapplied_settings_warnings(setting, policy) {
        eprintln!("halter: {line}");
    }
}
