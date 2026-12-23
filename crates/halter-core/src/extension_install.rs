//! The files the program of a server or a hook is made of: those its pin covers, which are the
//! ones its sandbox shows.

use std::ffi::OsStr;
use std::path::PathBuf;

use crate::install_files::install_files;
use crate::pinned_files::{PinError, PinnedFiles, pin_install};

/// The files of one program, read a moment ago.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionInstall {
    /// The files and folders the pin starts from, as the policy file and the program name them.
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) pinned: PinnedFiles,
}

impl ExtensionInstall {
    /// Reads the install of the program that `command` starts, whose first word is an absolute
    /// path, and all that lies under each path in `read`. `search_path` is the `PATH` the
    /// program will run with.
    ///
    /// Fails when `pin_install` does.
    pub fn read(
        command: &[String],
        read: &[PathBuf],
        search_path: &OsStr,
    ) -> Result<ExtensionInstall, PinError> {
        let mut roots = install_files(command, search_path);
        roots.extend_from_slice(read);
        let pinned = pin_install(&roots)?;
        Ok(ExtensionInstall { roots, pinned })
    }

    /// What each file held, to compare with what the user approved.
    pub fn pinned(&self) -> &PinnedFiles {
        &self.pinned
    }
}
