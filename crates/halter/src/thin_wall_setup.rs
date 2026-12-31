//! Puts the wall round what Halter keeps for itself and goes by, for the programs that a session starts
//! outside the sandbox. There is one on Linux alone.

use std::path::{Path, PathBuf};

use halter_core::policy::USER_POLICY_FILE;
use halter_core::sandbox::session_sandbox::SessionSandbox;
#[cfg(target_os = "linux")]
use halter_core::sandbox::thin_wall::ThinWall;

use crate::halter_home::halter_home;
#[cfg(target_os = "linux")]
use crate::os_sandbox::installed_bubblewrap;

/// What no program outside the sandbox may change.
pub(crate) struct BehindTheWall {
    /// Halter's folders, which it may not read either.
    pub(crate) closed: Vec<PathBuf>,
    /// The files that Halter runs or goes by.
    pub(crate) kept: Vec<PathBuf>,
}

impl BehindTheWall {
    /// It for a session in `sandbox` whose record is in `sessions_dir`, or none when Halter's home can't
    /// be told.
    pub(crate) fn of(sandbox: &SessionSandbox, sessions_dir: &Path) -> Option<BehindTheWall> {
        let halter_home = halter_home().ok()?;
        // It may be a link to a file elsewhere.
        let policy = halter_home.join(USER_POLICY_FILE);
        let kept = sandbox.relied_on().iter().cloned().chain([policy]);
        Some(BehindTheWall {
            kept: kept.filter(|file| file.exists()).collect(),
            closed: vec![halter_home, sessions_dir.to_owned()],
        })
    }

    /// The wall, or none when it can't be built here.
    #[cfg(target_os = "linux")]
    pub(crate) fn wall(&self) -> Option<ThinWall> {
        ThinWall::new(&installed_bubblewrap().ok()?, &self.closed, &self.kept).ok()
    }
}
