//! An empty workspace with a sandbox, for looking at an MCP server or a hook outside any session.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use halter_core::extension_install::ExtensionInstall;
use halter_core::policy::{
    ExtensionSettings, HookSettings, LocalServer, Policy, ProjectExtensions, ServerWorkspace,
};
use halter_core::sandbox::file_rules::{FileRulesError, WorkspaceAccess};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox::stand_in::StandInLock;
use uuid::Uuid;

use crate::credentials::Credentials;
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
    /// Makes the workspace and reads the policy file. What is looked at from here has to be safe
    /// also in a session in the project `open_in`, when there is one, as if the policy file had
    /// every server on there. Fails when the policy file can't be used.
    pub(crate) fn new(open_in: Option<&Path>) -> Result<ReviewPlace, Outcome> {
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
        let mut policy = check_policy(&workspace)?;
        if let Some(project) = open_in {
            let writable = check_policy(project)?.writable;
            has_every_server_on(&mut policy.extensions, project, writable);
        }
        Ok(ReviewPlace {
            policy: Arc::new(policy),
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
            may_have_pages: false,
            // A review shows nothing of what a command answers, so nothing is hidden for it.
            credentials: &Credentials::default(),
        };
        session_sandbox(&places, &self.policy, &[])
    }

    /// Reads the files of the server `name` as a session does before it starts the server. Fails
    /// with a reason that ends without a full stop, also when the commands of some session that
    /// has the server could change one of the files.
    pub(crate) async fn install(
        &self,
        sandbox: &SessionSandbox,
        name: &str,
        server: &LocalServer,
    ) -> Result<ExtensionInstall, String> {
        let search_path = std::env::var_os("PATH").unwrap_or_default();
        let search_path = sandbox.server_search_path(&search_path, &self.policy, name);
        let written = sandbox.written_beside(&self.policy, name);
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
    ) -> Result<ExtensionInstall, String> {
        can_be_started(hook)?;
        let search_path = std::env::var_os("PATH").unwrap_or_default();
        let search_path = sandbox.hook_search_path(&search_path, &self.policy);
        let written = sandbox.written_beside_hooks(&self.policy);
        let install = read_install(&hook.command, &hook.read, search_path, &written).await?;
        loads_from(&install, &written).map_or(Ok(()), Err)?;
        // A session makes the same sandbox, which some files can't be part of.
        sandbox
            .for_hook(hook, &install, &self.policy, std::env::vars_os())
            .map_err(|error| error.to_string())?;
        Ok(install)
    }
}

/// Gives `extensions` a table for `project` that has every server on, and whose commands may write
/// the folders `writable`.
fn has_every_server_on(extensions: &mut ExtensionSettings, project: &Path, writable: Vec<PathBuf>) {
    let real = |folder: &Path| folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
    // Where the tables of one folder differ, off wins.
    for table in &mut extensions.projects {
        if real(&table.folder) == real(project) {
            table.off.clear();
        }
    }
    extensions.projects.push(ProjectExtensions {
        folder: project.to_owned(),
        on: extensions.servers.keys().cloned().collect(),
        off: Vec::new(),
        hooks: Vec::new(),
        writable,
    });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn table(folder: &Path, on: &[&str], off: &[&str]) -> ProjectExtensions {
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        ProjectExtensions {
            folder: folder.to_owned(),
            on: names(on),
            off: names(off),
            hooks: Vec::new(),
            writable: Vec::new(),
        }
    }

    #[test]
    fn a_server_that_is_off_in_the_open_project_is_read_as_if_it_were_on_there() {
        let folder = std::env::temp_dir().join(format!("halter-place-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let real = folder.canonicalize().unwrap();
        let [project, shared, other] = ["project", "shared", "other"].map(|name| real.join(name));
        for folder in [&project, &shared, &other] {
            fs::create_dir(folder).unwrap();
        }
        let policy = format!(
            "[mcp.tracker]\ncommand = [\"/opt/tracker/serve\"]\ntools = {{ look = \"ask\" }}\n\n\
             [[project]]\npath = {other:?}\nmcp_off = [\"tracker\"]\n"
        );
        let file = real.join("policy.toml");
        fs::write(&file, policy).unwrap();
        let policy = halter_core::policy::read_policy(Some(&file), &project, None).unwrap();
        let mut extensions = policy.extensions;
        extensions.projects.push(table(&project, &[], &["tracker"]));
        assert_eq!(extensions.written_beside("tracker"), Vec::<PathBuf>::new());
        has_every_server_on(&mut extensions, &project, vec![shared.clone()]);
        assert_eq!(extensions.written_beside("tracker"), [project, shared]);
        fs::remove_dir_all(folder).unwrap();
    }
}
