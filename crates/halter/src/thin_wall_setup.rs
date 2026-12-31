//! Puts the wall round what Halter keeps for itself and goes by, for the programs that a session starts
//! outside the sandbox.

use std::path::{Path, PathBuf};

use halter_core::policy::USER_POLICY_FILE;
use halter_core::sandbox::missing_places::MissingPlaces;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox::thin_wall::ThinWall;

use crate::halter_home::halter_home;
#[cfg(target_os = "linux")]
use crate::os_sandbox::installed_bubblewrap;

/// What no program outside the sandbox may change.
pub(crate) struct BehindTheWall {
    /// Halter's folders, which it may not read either.
    pub(crate) closed: Vec<PathBuf>,
    /// The files that Halter runs or goes by, and what the user froze in the project.
    pub(crate) kept: Vec<PathBuf>,
    /// Where the project's rules and what the user froze would be.
    pub(crate) missing: MissingPlaces,
}

impl BehindTheWall {
    /// It for a session in `sandbox` whose record is in `sessions_dir`, or none when Halter's home can't
    /// be told.
    pub(crate) fn of(sandbox: &SessionSandbox, sessions_dir: &Path) -> Option<BehindTheWall> {
        let halter_home = halter_home().ok()?;
        // It may be a link to a file elsewhere.
        let policy = halter_home.join(USER_POLICY_FILE);
        let kept = sandbox.relied_on().iter().cloned().chain([policy]);
        let (in_the_workspace, missing) = sandbox.kept_in_the_workspace();
        let kept = kept.chain(in_the_workspace);
        Some(BehindTheWall {
            kept: kept.filter(|file| file.exists()).collect(),
            missing,
            closed: vec![halter_home, sessions_dir.to_owned()],
        })
    }

    /// The wall, or why it can't be built here.
    #[cfg(target_os = "macos")]
    pub(crate) fn wall(&self) -> Result<ThinWall, String> {
        ThinWall::of_seatbelt(&self.closed, &self.kept, &self.missing)
            .map_err(|error| error.to_string())
    }

    /// The wall, or why it can't be built here.
    #[cfg(target_os = "linux")]
    pub(crate) fn wall(&self) -> Result<ThinWall, String> {
        let bubblewrap = installed_bubblewrap()?;
        ThinWall::of_bubblewrap(&bubblewrap, &self.closed, &self.kept, &self.missing)
            .map_err(|error| error.to_string())
    }

    /// Why there is none: no other system has a sandbox that Halter can use.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn wall(&self) -> Result<ThinWall, String> {
        Err("this system has no sandbox that Halter can use".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use halter_core::policy::Policy;
    use halter_core::sandbox::file_rules::{SessionPaths, WorkspaceAccess};
    use halter_core::sandbox::session_sandbox::SandboxProgram;

    use super::*;

    #[test]
    fn what_halter_runs_or_goes_by_is_kept_as_it_is() {
        let name = format!("halter-kept-{}", std::process::id());
        // A Mac's temporary folder is behind a link.
        let home = std::env::temp_dir().canonicalize().unwrap().join(name);
        let folder = |name: &str| {
            let folder = home.join(name);
            fs::create_dir_all(&folder).unwrap();
            folder
        };
        let paths = SessionPaths {
            workspace: folder("project"),
            temp: folder("temp"),
            cache: folder("cache"),
            home: home.clone(),
            halter_home: folder(".halter"),
            pages: None,
            sessions: folder("sessions"),
            outputs: folder("sessions/made-up/outputs"),
            skills: None,
            profile: home.join("profile.toml"),
        };
        fs::write(&paths.profile, "").unwrap();
        let rules = folder("project/.halter");
        // An empty one can be another session's, which goes again.
        fs::write(rules.join("policy.toml"), "").unwrap();
        folder("project/.git/hooks");
        let entry = std::env::current_exe().unwrap();
        let program = SandboxProgram::Seatbelt {
            entry: entry.clone(),
        };
        let (policy, access) = (Policy::default(), WorkspaceAccess::Writable);
        let sandbox = SessionSandbox::new(program, &paths, &policy, &[], [], access).unwrap();
        let behind = BehindTheWall::of(&sandbox, &paths.sessions).unwrap();
        fs::remove_dir_all(&home).unwrap();
        assert!(behind.kept.contains(&entry), "{:?}", behind.kept);
        assert!(behind.kept.contains(&paths.profile), "{:?}", behind.kept);
        assert!(behind.kept.contains(&rules), "{:?}", behind.kept);
        let is_of_git = |kept: &PathBuf| kept.starts_with(paths.workspace.join(".git"));
        assert!(!behind.kept.iter().any(is_of_git), "{:?}", behind.kept);
        assert!(behind.closed.contains(&paths.sessions));
    }
}
