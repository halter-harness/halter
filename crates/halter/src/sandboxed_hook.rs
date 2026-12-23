//! Runs an approved hook in its sandbox, once for each call it is set for.

use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::StopCall;
use halter_core::clock::{Clock, SystemClock};
use halter_core::extension_install::ExtensionInstall;
use halter_core::extensions::HookEnding;
use halter_core::hook::{HookRun, RunHook, RunningHook};
use halter_core::pins::Pin;
use halter_core::policy::{HookSettings, Policy};
use halter_core::sandbox::running_program::ProgramSandbox;
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::own_runtime::aside;
use crate::sandboxed_server::first_changed_file;

/// A hook the user approved, with all it takes to run it.
#[derive(Debug, Clone)]
pub(crate) struct SandboxedHook {
    /// Its settings, which equal those of the approval.
    pub(crate) settings: HookSettings,
    /// What the user approved.
    pub(crate) approved: Pin,
    /// The session's policy, which says where commands of other projects can write.
    pub(crate) policy: Arc<Policy>,
    /// The session's sandbox, from which the hook's is made.
    pub(crate) sandbox: SessionSandbox,
}

impl RunHook for SandboxedHook {
    fn run<'a>(
        &'a self,
        input: &'a str,
        limit: Duration,
        mut stop: StopCall<'a>,
    ) -> RunningHook<'a> {
        Box::pin(async move {
            let began = SystemClock.now();
            let hook = self.clone();
            let ready = tokio::select! {
                biased;
                ready = aside(move || hook.ready()) => ready.flatten(),
                () = &mut stop => return ended(HookEnding::Cancelled),
                () = SystemClock.sleep(limit) => return ended(HookEnding::TimedOut),
            };
            match ready {
                Ok(sandbox) => {
                    let took = SystemClock.now().duration_since(began).unsigned_abs();
                    let left = limit.saturating_sub(took);
                    sandbox.run_once(input, left, stop, &SystemClock).await
                }
                Err(reason) => ended(HookEnding::NotStarted { reason }),
            }
        })
    }
}

impl SandboxedHook {
    /// The hook's sandbox, when its files, read just now, are still those the user approved. Fails
    /// with a reason that ends without a full stop.
    pub(crate) fn ready(&self) -> Result<ProgramSandbox, String> {
        let search_path = std::env::var_os("PATH").unwrap_or_default();
        let search_path = self.sandbox.hook_search_path(&search_path, &self.policy);
        let HookSettings { command, read, .. } = &self.settings;
        let install = ExtensionInstall::read(command, read, &search_path)
            .map_err(|error| error.to_string())?
            .with_approved_caches(&self.approved.files);
        if let Some(change) = first_changed_file(&install, &self.approved) {
            return Err(format!("{change} since you approved it"));
        }
        self.sandbox
            .for_hook(&self.settings, &install, &self.policy, std::env::vars_os())
            .map_err(|error| error.to_string())
    }
}

/// A run that ended before the hook wrote anything.
fn ended(ending: HookEnding) -> HookRun {
    HookRun {
        ending,
        errors: String::new(),
    }
}
