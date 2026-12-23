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
use nix::errno::Errno;
use nix::unistd::{AccessFlags, access};

use crate::own_runtime::aside;
use crate::page_lines::quoted;
use crate::sandboxed_server::first_changed_file;
use crate::session_hooks::program;

/// How long Halter may take to read a hook's files before a call, which is no part of the script's
/// own time. An install of the largest size takes seconds, and longer from a slow disk.
const MOST_READING: Duration = Duration::from_secs(60);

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
            let hook = self.clone();
            let ready = tokio::select! {
                biased;
                ready = aside(move || hook.ready()) => ready.flatten(),
                () = &mut stop => return ended(HookEnding::Cancelled),
                () = SystemClock.sleep(MOST_READING) => {
                    let seconds = MOST_READING.as_secs();
                    let reason = format!("reading its files took longer than {seconds} s");
                    return ended(HookEnding::NotStarted { reason });
                }
            };
            match ready {
                Ok(sandbox) => sandbox.run_once(input, limit, stop, &SystemClock).await,
                Err(reason) => ended(HookEnding::NotStarted { reason }),
            }
        })
    }
}

impl SandboxedHook {
    /// The hook's sandbox, when its files, read just now, are still those the user approved. Fails
    /// with a reason that ends without a full stop.
    pub(crate) fn ready(&self) -> Result<ProgramSandbox, String> {
        can_be_started(&self.settings)?;
        let all = std::env::var_os("PATH").unwrap_or_default();
        let search_path = self.sandbox.hook_search_path(&all, &self.policy);
        let HookSettings { command, read, .. } = &self.settings;
        let install = ExtensionInstall::read(command, read, &search_path)
            .map_err(|error| error.to_string())?
            .with_approved_caches(&self.approved.files);
        if let Some(change) = first_changed_file(&install, &self.approved) {
            let here = self.sandbox.hidden_from_hooks_here(&all, &self.policy);
            let why = here.map(|folder| {
                format!(
                    ". Hooks here don't use {}, which is in your PATH, since commands can write \
                     there. If the hook needs a program from it, name another one by its whole path",
                    folder.display()
                )
            });
            let why = why.unwrap_or_default();
            return Err(format!("{change} since you approved it{why}"));
        }
        self.sandbox
            .for_hook(&self.settings, &install, &self.policy, std::env::vars_os())
            .map_err(|error| error.to_string())
    }
}

/// Fails with the command that cures it when the user may not start the hook's program, as with a
/// script that was just written.
pub(crate) fn can_be_started(settings: &HookSettings) -> Result<(), String> {
    let program = program(settings);
    // One that is not there is told of when its files are read.
    if access(program, AccessFlags::X_OK) == Err(Errno::EACCES) {
        return Err(format!(
            "{program} may not be started. Run `chmod +x {}`",
            quoted(program)
        ));
    }
    Ok(())
}

/// A run that ended before the hook wrote anything.
fn ended(ending: HookEnding) -> HookRun {
    HookRun {
        ending,
        errors: String::new(),
    }
}
