//! The `--sandbox` flag, and which sandbox a new session runs its commands in.

use clap::ValueEnum;
use halter_core::policy::Policy;
use halter_core::sandbox_setting::SandboxSetting;

use crate::exit::Outcome;

/// The sandboxes `--sandbox` can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum SandboxChoice {
    /// A container or a virtual machine around Halter holds the commands, so Halter adds no
    /// sandbox of its own.
    Outside,
<<<<<<< HEAD
    /// The operating system's sandbox: bubblewrap on Linux, Seatbelt on macOS.
    Os,
=======
>>>>>>> origin/main
}

/// The sandbox a new session uses: the flag's, else the policy's, else `outside`. Fails with a
/// message when the choice is one this system cannot provide.
pub(crate) fn sandbox_setting(
    flag: Option<SandboxChoice>,
    policy: &Policy,
) -> Result<SandboxSetting, Outcome> {
    let setting = match flag {
        Some(SandboxChoice::Outside) => SandboxSetting::Outside,
<<<<<<< HEAD
        Some(SandboxChoice::Os) => SandboxSetting::Os,
=======
>>>>>>> origin/main
        None => policy.sandbox.unwrap_or(SandboxSetting::Outside),
    };
    match setting {
        SandboxSetting::Outside => Ok(setting),
<<<<<<< HEAD
        SandboxSetting::Os if cfg!(any(target_os = "linux", target_os = "macos")) => Ok(setting),
        SandboxSetting::Os => Err(Outcome::CannotRun(
            "the os setting needs a sandbox, and this system has none Halter can use; set sandbox = \"outside\" when a container or a virtual machine holds Halter, \
=======
        SandboxSetting::Os => Err(Outcome::CannotRun(
            "the policy file sets sandbox = \"os\", and this system has no sandbox Halter can \
             use; set sandbox = \"outside\" when a container or a virtual machine holds Halter, \
>>>>>>> origin/main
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
            ("rules", !policy.rules.is_empty()),
        ]
        .into_iter()
        .filter_map(|(name, set)| set.then_some(name))
        .collect(),
    }
}

/// Says on standard error which of the policy's settings the session runs without, so a policy
/// that is ignored is never ignored quietly.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_of_unapplied_settings(setting: SandboxSetting, policy: &Policy) {
    let unapplied = unapplied_settings(setting, policy);
    if !unapplied.is_empty() {
        eprintln!(
            "halter: the sandbox is outside, so Halter does not apply the policy's {}",
            unapplied.join(", ")
        );
    }
}
