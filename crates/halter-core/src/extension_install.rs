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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn the_program_and_all_it_may_read_are_pinned() {
        let folder =
            std::env::temp_dir().join(format!("halter-extension-install-{}", std::process::id()));
        fs::create_dir_all(folder.join("data")).unwrap();
        // A Mac's temporary folder is reached through a link.
        let folder = folder.canonicalize().unwrap();
        for file in ["serve", "data/words"] {
            fs::write(folder.join(file), file).unwrap();
        }
        let command = [folder.join("serve").display().to_string()];
        let install = ExtensionInstall::read(&command, &[folder.join("data")], OsStr::new(""));
        let pinned = pin_install(&[folder.join("serve"), folder.join("data")]);
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(install.unwrap().pinned(), &pinned.unwrap());
    }
}
