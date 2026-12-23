//! An empty workspace with a sandbox, for looking at an MCP server outside any session.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use halter_core::extension_install::ExtensionInstall;
use halter_core::policy::{LocalServer, Policy};
use halter_core::sandbox::file_rules::WorkspaceAccess;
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

/// A place outside any project to look at the servers of the user's policy file from. Dropping it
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

    /// A sandbox for the server `name`, not checked yet. It keeps the server off all that commands
    /// may write in some session that has the server, so what starts here starts there too.
    pub(crate) fn sandbox_for(&self, name: &str) -> Result<SessionSandbox, Outcome> {
        let places = SandboxPlaces {
            workspace: &self.workspace,
            sessions_dir: &self.folders.sessions,
            session_id: &self.folders.id,
            profile: &self.profile,
            workspace_access: WorkspaceAccess::Writable,
        };
        let mut policy = Policy::clone(&self.policy);
        let written = self.written_beside(name)?;
        policy.writable.extend(written);
        session_sandbox(&places, &policy, &[])
    }

    /// Reads the files of the server `name` as a session does before it starts the server. Fails
    /// with a reason that ends without a full stop, also when a session's commands could change
    /// one of the files.
    pub(crate) async fn install(
        &self,
        name: &str,
        server: &LocalServer,
    ) -> Result<ExtensionInstall, String> {
        let reason = |problem: Outcome| problem.status_and_last_line().1;
        let sandbox = self.sandbox_for(name).map_err(reason)?;
        let search_path = std::env::var_os("PATH").unwrap_or_default();
        let search_path = sandbox.server_search_path(&search_path);
        let (command, read) = (server.command.clone(), server.read.clone());
        // An install can hold up to 1 GiB.
        let reading = aside(move || ExtensionInstall::read(&command, &read, &search_path));
        let install = reading.await?.map_err(|error| error.to_string())?;
        let written = self.written_beside(name).map_err(reason)?;
        changeable(&install, &written).map_or(Ok(()), Err)?;
        Ok(install)
    }

    /// The real paths of the folders that commands may write in some session that has the server
    /// `name`.
    fn written_beside(&self, name: &str) -> Result<Vec<PathBuf>, Outcome> {
        let halter_home = halter_home().map_err(Outcome::CannotRun)?;
        let halter_home = halter_home.canonicalize().unwrap_or(halter_home);
        let folders = self.policy.extensions.written_beside(name).into_iter();
        // One that is not there holds nothing.
        let real = folders.filter_map(|folder| folder.canonicalize().ok());
        // No session opens in a folder that holds Halter's own, such as the home folder. Its table
        // is there for the projects below it.
        Ok(real
            .filter(|folder| !halter_home.starts_with(folder))
            .collect())
    }
}

/// Why an install can't be used when a file of it lies in one of the folders `written` by commands,
/// or nothing when none does.
fn changeable(install: &ExtensionInstall, written: &[PathBuf]) -> Option<String> {
    install.pinned().paths().find_map(|path| {
        let folder = written.iter().find(|folder| path.starts_with(folder))?;
        Some(format!(
            "{} lies in {}, where the commands of a session could change it. Install the server \
             outside your projects and change its command",
            path.display(),
            folder.display()
        ))
    })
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
