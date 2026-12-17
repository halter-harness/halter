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
}

/// The sandbox a new session uses: the flag's, else the policy's, else `outside`. Fails with a
/// message when the choice is one this system cannot provide.
pub(crate) fn sandbox_setting(
    flag: Option<SandboxChoice>,
    policy: &Policy,
) -> Result<SandboxSetting, Outcome> {
    let setting = match flag {
        Some(SandboxChoice::Outside) => SandboxSetting::Outside,
        None => policy.sandbox.unwrap_or(SandboxSetting::Outside),
    };
    match setting {
        SandboxSetting::Outside => Ok(setting),
        SandboxSetting::Os => Err(Outcome::CannotRun(
            "the policy file sets sandbox = \"os\", and this system has no sandbox Halter can \
             use; set sandbox = \"outside\" when a container or a virtual machine holds Halter, \
             or pass --sandbox outside"
                .to_owned(),
        )),
    }
}
