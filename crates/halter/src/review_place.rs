//! An empty workspace with a sandbox, for looking at an MCP server or a hook outside any session.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use halter_core::extension_install::ExtensionInstall;
use halter_core::policy::{HookSettings, LocalServer, Policy, ServerWorkspace};
use halter_core::sandbox::file_rules::{FileRulesError, WorkspaceAccess};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox::stand_in::StandInLock;
use uuid::Uuid;

use crate::exit::Outcome;
use crate::halter_home::{halter_home, profile_path, sessions_dir};
use crate::os_sandbox::{
    SandboxPlaces, cache_folder, private_folder, remove_session_temp, session_sandbox,
};
use crate::own_runtime::aside;
use crate::policy_file::check_policy;
use crate::sandboxed_hook::can_be_started;

/// A place outside any project to look at the servers and hooks of the user's policy file from. Dropping it
/// removes its folders.
pub(crate) struct ReviewPlace {
    /// The policy as it holds outside every project.
    pub(crate) policy: Arc<Policy>,
    /// The empty workspace, by its real path.
    workspace: PathBuf,
    profile: PathBuf,
    folders: Folders,
}

/// The folders that exist only for one review.
struct Folders {
    workspace: PathBuf,
    sessions: PathBuf,
    /// What names the temporary folder, as a session's id does.
    id: String,
}

impl ReviewPlace {
    /// Makes the workspace and reads the policy file. Fails when it can't be used.
    pub(crate) fn new() -> Result<ReviewPlace, Outcome> {
        let id = format!("review-{}", Uuid::new_v4());
        let sessions = sessions_dir(None).map_err(Outcome::CannotRun)?;
        let profile = profile_path(None).map_err(Outcome::CannotRun)?;
        let folders = Folders {
            workspace: std::env::temp_dir().join(format!("halter-{id}")),
            sessions,
            id,
        };
        let cannot = |error| {
            let folder = folders.workspace.display();
            Outcome::CannotRun(format!("cannot make the folder {folder}: {error}"))
        };
        private_folder(&folders.workspace).map_err(cannot)?;
        // A Mac's temporary folder is reached through a link.
        let workspace = folders.workspace.canonicalize().map_err(cannot)?;
        Ok(ReviewPlace {
            policy: Arc::new(check_policy(&workspace)?),
            workspace,
            profile,
            folders,
        })
    }

    /// The sandbox, with nothing granted and not checked yet.
    pub(crate) fn sandbox(&self) -> Result<SessionSandbox, Outcome> {
        let places = SandboxPlaces {
            workspace: &self.workspace,
            sessions_dir: &self.folders.sessions,
            session_id: &self.folders.id,
            profile: &self.profile,
            workspace_access: WorkspaceAccess::Writable,
            may_have_skills: false,
        };
        session_sandbox(&places, &self.policy, &[])
    }

    /// Reads the files of the server `name` as a session does before it starts the server. Fails
    /// with a reason that ends without a full stop, also when the commands of some session that
    /// has the server could change one of the files. A session in the project `open_in` counts too
    /// when there is one, which the policy file need not give the server.
    pub(crate) async fn install(
        &self,
        sandbox: &SessionSandbox,
        name: &str,
        server: &LocalServer,
        open_in: Option<&Path>,
    ) -> Result<ExtensionInstall, String> {
        let search_path = std::env::var_os("PATH").unwrap_or_default();
        let search_path = sandbox.server_search_path(&search_path, &self.policy, name);
        let mut written = sandbox.written_beside(&self.policy, name);
        written.extend(open_in.map(Path::to_path_buf));
        let install = read_install(&server.command, &server.read, search_path, &written).await?;
        if server.workspace != ServerWorkspace::None {
            loads_from(&install, &written).map_or(Ok(()), Err)?;
        }
        Ok(install)
    }

    /// Reads the files of a hook in the same way.
    pub(crate) async fn hook_install(
        &self,
        sandbox: &SessionSandbox,
        hook: &HookSettings,
        open_in: Option<&Path>,
    ) -> Result<ExtensionInstall, String> {
        can_be_started(hook)?;
        let search_path = std::env::var_os("PATH").unwrap_or_default();
        let search_path = sandbox.hook_search_path(&search_path, &self.policy);
        let mut written = sandbox.written_beside_hooks(&self.policy);
        written.extend(open_in.map(Path::to_path_buf));
        let install = read_install(&hook.command, &hook.read, search_path, &written).await?;
        loads_from(&install, &written).map_or(Ok(()), Err)?;
        // A session makes the same sandbox, which some files can't be part of.
        sandbox
            .for_hook(hook, &install, &self.policy, std::env::vars_os())
            .map_err(|error| error.to_string())?;
        Ok(install)
    }
}

async fn read_install(
    command: &[String],
    read: &[PathBuf],
    search_path: OsString,
    written: &[PathBuf],
) -> Result<ExtensionInstall, String> {
    let (command, read) = (command.to_owned(), read.to_owned());
    // An install can hold up to 1 GiB.
    let reading = aside(move || ExtensionInstall::read(&command, &read, &search_path));
    let install = reading.await?.map_err(|error| error.to_string())?;
    changeable(&install, written).map_or(Ok(()), Err)?;
    Ok(install)
}

/// Why an install can't be used when a file of it lies in one of the folders `written` by commands,
/// or nothing when none does.
fn changeable(install: &ExtensionInstall, written: &[PathBuf]) -> Option<String> {
    install.pinned().paths().find_map(|path| {
        let folder = written.iter().find(|folder| path.starts_with(folder))?;
        Some(format!(
            "{} lies in {}, where the commands of a session could change it. Move it outside your \
             projects and change the command in the policy file",
            path.display(),
            folder.display()
        ))
    })
}

/// Why an install can't be used when its Python loads modules from one of the folders `written` by
/// commands, or nothing when it does not. A program that sees no workspace does without them.
fn loads_from(install: &ExtensionInstall, written: &[PathBuf]) -> Option<String> {
    let mut added = install.added_folders().iter();
    let (folder, named_by) = added.find(|(folder, _)| {
        let real = folder.canonicalize();
        let real = real.as_ref().unwrap_or(folder);
        written.iter().any(|written| real.starts_with(written))
    })?;
    let why = FileRulesError::PythonLoadsFromWritable {
        folder: folder.clone(),
        named_by: named_by.clone(),
    };
    Some(why.to_string())
}

impl Drop for Folders {
    fn drop(&mut self) {
        remove_session_temp(&self.sessions, &self.id);
        // A drop can't report an error, and an empty folder left behind harms nothing.
        if let Ok(workspace) = self.workspace.canonicalize()
            && let Ok(halter_home) = halter_home()
        {
            let _ = fs::remove_dir_all(cache_folder(&halter_home, &workspace));
            let _ = StandInLock::new(&halter_home, &workspace).remove();
        }
        let _ = fs::remove_dir_all(&self.workspace);
    }
}
