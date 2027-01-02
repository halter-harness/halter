//! The `--sandbox` flag, and which sandbox a new session runs its commands in.

use clap::ValueEnum;
use halter_core::policy::{Policy, PolicyRule};
use halter_core::sandbox::session_sandbox::SessionSandbox;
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

/// The setting of a session that runs its commands in `sandbox`, or in none of Halter's own.
pub(crate) fn setting_of(sandbox: Option<&SessionSandbox>) -> SandboxSetting {
    if sandbox.is_some() {
        SandboxSetting::Os
    } else {
        SandboxSetting::Outside
    }
}

/// The names of the policy's settings that `setting` leaves unapplied, empty when it applies
/// them all.
pub(crate) fn unapplied_settings(setting: SandboxSetting, policy: &Policy) -> Vec<&'static str> {
    match setting {
        // A granted credential goes to the command itself, which can send it to any server it reaches.
        SandboxSetting::Os => Vec::from_iter((!policy.keys.is_empty()).then_some("keys")),
        SandboxSetting::Outside => [
            ("network.allowed_hosts", !policy.allowed_hosts.is_empty()),
            ("project.public_hosts", !policy.public_hosts.is_empty()),
            ("environment.pass", !policy.pass.is_empty()),
            ("keys", !policy.keys.is_empty()),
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
        (
            "search",
            extensions
                .search
                .as_ref()
                .is_some_and(|search| search.enabled),
        ),
        ("hooks", extensions.hooks.iter().any(|hook| hook.enabled)),
    ]
    .into_iter()
    .filter_map(|(name, set)| set.then_some(name))
}

/// What a session says when it runs without some of the policy's settings, so a policy that is
/// ignored is never ignored quietly.
pub(crate) fn unapplied_settings_warning(
    setting: SandboxSetting,
    policy: &Policy,
) -> Option<String> {
    let unapplied = unapplied_settings(setting, policy);
    let why = match setting {
        SandboxSetting::Os => "a command gets a granted credential itself",
        SandboxSetting::Outside => "the sandbox is outside",
    };
    (!unapplied.is_empty()).then(|| {
        format!(
            "{why}, so Halter does not apply the policy's {}",
            unapplied.join(", ")
        )
    })
}

/// Says the `unapplied_settings_warning` on standard error.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_of_unapplied_settings(setting: SandboxSetting, policy: &Policy) {
    if let Some(warning) = unapplied_settings_warning(setting, policy) {
        eprintln!("halter: {warning}");
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use halter_core::policy::read_policy;

    use super::*;

    /// What the user's file says when it holds `text`.
    fn policy_of(name: &str, text: &str) -> Policy {
        let folder =
            std::env::temp_dir().join(format!("halter-choice-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let folder = folder.canonicalize().unwrap();
        let file = folder.join("user.toml");
        std::fs::write(&file, text.replace("HERE", folder.to_str().unwrap())).unwrap();
        let policy = read_policy(Some(&file), &folder, None::<&Path>);
        std::fs::remove_dir_all(&folder).unwrap();
        policy.unwrap()
    }

    /// The names left unapplied outside the sandbox when the user's file holds `text`.
    fn unapplied(name: &str, text: &str) -> Vec<&'static str> {
        unapplied_settings(SandboxSetting::Outside, &policy_of(name, text))
    }

    const TABLES: &str = r#"
[mcp.docs]
command = ["/opt/docs"]
[search]
enabled = true
[[hooks]]
when = "after_call"
tools = ["edit"]
command = ["/opt/format"]
enabled = true
[[project]]
path = "HERE"
mcp = ["docs"]
public_hosts = ["docs.example"]
"#;

    #[test]
    fn what_is_switched_off_is_not_named_as_left_out() {
        let on = unapplied("on", TABLES);
        assert_eq!(on, ["project.public_hosts", "mcp", "search", "hooks"]);

        let switched_off = TABLES
            .replace("enabled = true", "enabled = false")
            .replace("public_hosts = [\"docs.example\"]", "mcp_off = [\"docs\"]");
        assert_eq!(unapplied("off", &switched_off), [] as [&str; 0]);
    }

    #[test]
    fn the_servers_of_a_key_are_named_as_not_applied_in_every_sandbox() {
        let policy = policy_of("keys", "[keys.SHOP_KEY]\nhosts = [\"api.shop.example\"]\n");
        for (setting, why) in [
            (
                SandboxSetting::Os,
                "a command gets a granted credential itself",
            ),
            (SandboxSetting::Outside, "the sandbox is outside"),
        ] {
            assert_eq!(
                unapplied_settings_warning(setting, &policy),
                Some(format!("{why}, so Halter does not apply the policy's keys"))
            );
            let without = policy_of("no-keys", "");
            assert_eq!(unapplied_settings_warning(setting, &without), None);
        }
    }
}
