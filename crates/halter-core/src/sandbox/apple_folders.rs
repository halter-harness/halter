//! A session's own folders inside the two where Apple's programs keep their files on macOS.

use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::{io, process::Command, process::ExitStatus, sync::OnceLock, sync::PoisonError};

use crate::sandbox::file_rules::resolved;
#[cfg(target_os = "macos")]
use crate::tool::shell::STARTING;

/// The variable that has macOS name a folder inside a user's temporary folder, and one inside the
/// cache folder, wherever a program asks for the two.
pub(crate) const FOLDER_NAME_VARIABLE: &str = "DIRHELPER_USER_DIR_SUFFIX";

/// The folders of one session inside the two that macOS keeps for each user.
///
/// Apple's compilers write their temporary files and their caches there. They ask the system for
/// the place and pay no attention to `TMPDIR`. The user's own two folders stay closed, since other
/// programs keep files there that they trust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppleFolders {
    name: String,
    temporary: PathBuf,
    cache: PathBuf,
}

/// Why macOS did not say where it keeps a user's files for Apple's programs.
#[cfg(target_os = "macos")]
#[derive(Debug, thiserror::Error)]
pub enum UserFolderError {
    /// The program that tells could not run.
    #[error("cannot run {GETCONF}: {0}")]
    CannotAsk(io::Error),
    /// What it said is no folder.
    #[error("{GETCONF} {name} ended with {status} and named no folder: {printed:?}")]
    NoFolder {
        /// The system's name for the folder.
        name: &'static str,
        /// How the program ended.
        status: ExitStatus,
        /// What it printed.
        printed: String,
    },
}

/// The system's own program that says where a user's folders are.
#[cfg(target_os = "macos")]
const GETCONF: &str = "/usr/bin/getconf";

impl AppleFolders {
    /// Those of the session `session_id` for the user who runs Halter. It makes neither.
    ///
    /// # Errors
    ///
    /// Fails when macOS does not say where the user's own two folders are.
    #[cfg(target_os = "macos")]
    pub fn of_session(session_id: &str) -> Result<AppleFolders, UserFolderError> {
        // They stay the same for as long as Halter runs, and starting a program can take a busy Mac
        // most of a second.
        static OF_THE_USER: OnceLock<[PathBuf; 2]> = OnceLock::new();
        let [temporary, cache] = if let Some(known) = OF_THE_USER.get() {
            known
        } else {
            let temporary = user_folder("DARWIN_USER_TEMP_DIR")?;
            let cache = user_folder("DARWIN_USER_CACHE_DIR")?;
            OF_THE_USER.get_or_init(|| [temporary, cache])
        };
        Ok(AppleFolders::new(session_id, temporary, cache))
    }

    /// Those of the session `session_id` for a user whose temporary folder is `temporary` and
    /// whose cache folder is `cache`. It makes neither.
    #[must_use]
    pub fn new(session_id: &str, temporary: &Path, cache: &Path) -> AppleFolders {
        let name = folder_name(session_id);
        AppleFolders {
            temporary: temporary.join(&name),
            cache: cache.join(&name),
            name,
        }
    }

    /// Both folders.
    pub fn both(&self) -> [&Path; 2] {
        [&self.temporary, &self.cache]
    }

    /// The name both folders have, for [`FOLDER_NAME_VARIABLE`].
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// These folders with links followed: `/var` is one on macOS.
    pub(crate) fn resolved(&self) -> AppleFolders {
        AppleFolders {
            name: self.name.clone(),
            temporary: resolved(&self.temporary),
            cache: resolved(&self.cache),
        }
    }
}

/// The user's folder that macOS has under `name`, which the system makes when it is missing.
#[cfg(target_os = "macos")]
fn user_folder(name: &'static str) -> Result<PathBuf, UserFolderError> {
    let asked = {
        // Another process that starts meanwhile could keep the pipe for the answer open. The lock
        // guards no data, so one a panicking thread left poisoned is still sound.
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        let mut getconf = Command::new(GETCONF);
        // A variable of Halter's own could have it name a folder inside the user's.
        getconf.arg(name).env_clear().output()
    };
    let asked = asked.map_err(UserFolderError::CannotAsk)?;
    let printed = String::from_utf8_lossy(&asked.stdout).into_owned();
    let folder = PathBuf::from(printed.trim_end());
    if asked.status.success() && folder.is_absolute() {
        Ok(folder)
    } else {
        Err(UserFolderError::NoFolder {
            name,
            status: asked.status,
            printed,
        })
    }
}

/// Whether `folder` is one that the session `session_id` had for itself this way.
pub(crate) fn is_apple_folder_of(folder: &Path, session_id: &str) -> bool {
    folder
        .file_name()
        .is_some_and(|name| name == folder_name(session_id).as_str())
}

/// Not `halter-` and the id alone: the made-up workspace of a review has that name, in the same
/// temporary folder.
fn folder_name(session_id: &str) -> String {
    format!("halter-session-{session_id}")
}
