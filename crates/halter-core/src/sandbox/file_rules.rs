//! What a sandboxed command may read and write, worked out once when a session starts.

use std::path::{Path, PathBuf};

/// The paths a session's sandbox treats differently from the rest of the machine, which a
/// command may read and not write.
///
/// Every path is absolute. The rules hold for every command of a session and for every edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRules {
    /// Where the work happens. Writable, apart from the protected paths in it.
    pub workspace: PathBuf,
    /// The session's temporary folder. Writable. On Linux it is also what commands see at
    /// `/tmp`.
    pub temp: PathBuf,
    /// Other writable folders, such as the project's cache folder and the policy's extras.
    pub writable: Vec<PathBuf>,
    /// Folders a command may read inside a hidden folder, such as the session's saved
    /// outputs inside Halter's home.
    pub readable: Vec<PathBuf>,
    /// Paths inside the workspace that stay read-only, such as `.git/hooks`. One that does not
    /// exist cannot be made.
    pub protected: Vec<PathBuf>,
    /// Paths a command can neither read nor write. A folder shows as empty and a file as an
    /// empty file. One that does not exist when the session starts is left alone.
    pub hidden: Vec<PathBuf>,
}

impl FileRules {
    /// The folders between the workspace and `path`, without either end, from the outermost
    /// in. Empty when `path` is not inside the workspace.
    pub(crate) fn folders_between(&self, path: &Path) -> Vec<PathBuf> {
        let Ok(inside) = path.strip_prefix(&self.workspace) else {
            return Vec::new();
        };
        let mut folders = Vec::new();
        let mut folder = self.workspace.clone();
        let mut parts = inside.components().peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            folder.push(part);
            folders.push(folder.clone());
        }
        folders
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> FileRules {
        FileRules {
            workspace: PathBuf::from("/work/shop"),
            temp: PathBuf::from("/tmp/session"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
        }
    }

    #[test]
    fn the_folders_between_run_from_the_outermost_in() {
        let between = rules().folders_between(Path::new("/work/shop/.git/hooks"));
        assert_eq!(between, [PathBuf::from("/work/shop/.git")]);
        let between = rules().folders_between(Path::new("/work/shop/a/b/c"));
        assert_eq!(
            between,
            [
                PathBuf::from("/work/shop/a"),
                PathBuf::from("/work/shop/a/b")
            ]
        );
    }

    #[test]
    fn a_path_directly_in_the_workspace_has_no_folders_between() {
        assert_eq!(
            rules().folders_between(Path::new("/work/shop/.halter")),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn a_path_outside_the_workspace_has_no_folders_between() {
        assert_eq!(
            rules().folders_between(Path::new("/elsewhere/x/y")),
            Vec::<PathBuf>::new()
        );
    }
}
