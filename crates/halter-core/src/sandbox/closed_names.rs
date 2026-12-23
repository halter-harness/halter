//! Tells whether the paths that a running Seatbelt sandbox closes still lead where they led when
//! its profile was made.
//!
//! Seatbelt closes a path by its real name, so a new file under the same name stays closed. A
//! path that becomes a link leads to a file with another name, and a folder that is renamed
//! takes what lies in it to a name that no rule has.

use std::path::{Path, PathBuf};

/// The paths one sandbox closes, each with the real one it led to, if it was there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ClosedNames(Vec<(PathBuf, Option<PathBuf>)>);

impl ClosedNames {
    /// `paths` with where each leads now.
    pub(crate) fn of<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> ClosedNames {
        let leads_to = |path: &PathBuf| (path.clone(), path.canonicalize().ok());
        ClosedNames(paths.into_iter().map(leads_to).collect())
    }

    /// The first path whose file may be open under another name.
    pub(crate) fn first_opened(&self) -> Option<&Path> {
        self.0
            .iter()
            .find(|(path, then)| match (then, path.canonicalize().ok()) {
                // Whatever it was may have moved.
                (Some(_), None) => true,
                (Some(then), Some(now)) => *then != now,
                (None, Some(now)) => now != *path,
                (None, None) => false,
            })
            .map(|(path, _)| path.as_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_path_is_open_once_its_file_has_another_name() {
        let scratch = std::env::temp_dir().join(format!("halter-names-{}", std::process::id()));
        fs::create_dir_all(scratch.join("config")).unwrap();
        // A Mac's temporary folder is reached through a link.
        let scratch = scratch.canonicalize().unwrap();
        let [secret, later] = ["config/secret", "later"].map(|name| scratch.join(name));
        fs::write(&secret, "one").unwrap();
        let closed = ClosedNames::of([&secret, &later]);
        assert_eq!(closed.first_opened(), None);

        // Saved as many editors do, and made later: the same names.
        fs::write(scratch.join("new"), "two").unwrap();
        fs::rename(scratch.join("new"), &secret).unwrap();
        fs::write(&later, "three").unwrap();
        assert_eq!(closed.first_opened(), None);

        fs::remove_file(&later).unwrap();
        symlink("config/secret", &later).unwrap();
        assert_eq!(closed.first_opened(), Some(later.as_path()));
        fs::remove_file(&later).unwrap();
        assert_eq!(closed.first_opened(), None);

        fs::rename(scratch.join("config"), scratch.join("moved")).unwrap();
        assert_eq!(closed.first_opened(), Some(secret.as_path()));
        symlink("moved", scratch.join("config")).unwrap();
        assert_eq!(closed.first_opened(), Some(secret.as_path()));
        fs::remove_dir_all(scratch).unwrap();
    }
}
