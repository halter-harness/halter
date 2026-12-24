//! Settles whether a session takes checkpoints of its workspace, and opens their store.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use halter_core::checkpoint_store::StoreError;
use halter_core::checkpoint_store::git_program::find_git;
use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::store_folder::{check_place, make_store_folder};
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::checkpoints::CheckpointsOff;
use halter_core::clock::SystemClock;
use halter_core::policy::{CheckpointSettings, Policy};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use uuid::Uuid;

use crate::halter_home::{halter_home, home_folder};
use crate::os_sandbox::project_name;
use crate::own_runtime::wait_here;

/// The stores that the program's sessions have opened. A session that opens one again, as after a
/// change of the model, goes on with its copy of the workspace.
static OPENED: Mutex<Vec<CheckpointStore>> = Mutex::new(Vec::new());

/// Whether the session takes checkpoints of `workspace`, and into which store: none when the
/// user switched them off, with `flag`, which is `--no-checkpoints`, or in their policy. Git runs
/// in a sandbox when the session has one.
///
/// A store that cannot be used never stops a session. It then takes no checkpoints, and the
/// second value is a warning for the user that says why, a sentence with no `halter:` in front.
pub(crate) fn checkpoint_setup(
    flag: bool,
    policy: &Policy,
    workspace: &Path,
    sandbox: Option<&SessionSandbox>,
) -> (CheckpointSetup, Option<String>) {
    if flag {
        return (CheckpointSetup::Off(CheckpointsOff::Flag), None);
    }
    if !policy.checkpoints.enabled {
        return (CheckpointSetup::Off(CheckpointsOff::Policy), None);
    }
    match open_store(&policy.checkpoints, workspace, sandbox) {
        Ok(store) => (CheckpointSetup::On(Box::new(store)), None),
        Err(error) => {
            let warning = format!(
                "No checkpoints are taken, so changes in the workspace can't be undone: {error}."
            );
            (CheckpointSetup::Off(error.into()), Some(warning))
        }
    }
}

/// Says on standard error why the session takes no checkpoints, when it is not the user's choice.
#[expect(
    clippy::print_stderr,
    reason = "the warning goes to the terminal before the session starts"
)]
pub(crate) fn warn_of_no_checkpoints(warning: Option<String>) {
    if let Some(warning) = warning {
        eprintln!("halter: {warning}");
    }
}

fn open_store(
    settings: &CheckpointSettings,
    workspace: &Path,
    sandbox: Option<&SessionSandbox>,
) -> Result<CheckpointStore, StoreError> {
    let failed = |problem: String| StoreError::Failed { problem };
    let git = find_git()?;
    let halter_home = halter_home().map_err(failed)?;
    let home = home_folder().ok_or_else(|| failed("HOME is not set".to_owned()))?;
    let name = project_name(workspace);
    let store = halter_home.join("checkpoints").join(&name);
    let store = check_place(workspace, &store, &home)?;
    make_store_folder(&store)
        .map_err(|error| failed(format!("cannot make {}: {error}", store.display())))?;
    let jobs = match sandbox {
        Some(sandbox) => sandbox
            .store_jobs(&git, &store)
            .map_err(|error| failed(error.to_string()))?,
        None => outside_jobs(StorePaths {
            git,
            store,
            workspace: workspace.to_owned(),
        })
        .map_err(failed)?,
    };
    let program = Uuid::new_v4().to_string();
    let opened = CheckpointStore::open(jobs, name, program, settings, &SystemClock);
    let mut store = wait_here(opened).map_err(failed)??;
    let mut earlier = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    if !earlier
        .iter()
        .any(|earlier| store.share_the_copy_of(earlier))
    {
        earlier.push(store.clone());
    }
    Ok(store)
}

/// The jobs on the store in `paths` for a session whose commands run without a sandbox too.
fn outside_jobs(paths: StorePaths) -> Result<StoreJobs, String> {
    let entry = std::env::current_exe()
        .map_err(|error| format!("cannot find the halter binary: {error}"))?;
    Ok(StoreJobs::new(StorePlace::Outside(entry), paths))
}
