//! Tells which files of a workspace changed by their sizes and times, for when no snapshot can.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::workspace_path::WorkspacePath;

/// The files of a workspace at one moment, without those in a git folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileStamps(BTreeMap<WorkspacePath, Stamp>);

/// What shows that a file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    /// When its contents last changed, in seconds and nanoseconds.
    changed: (i64, i64),
    mode: u32,
}

impl FileStamps {
    /// The files of `workspace` as they are now. No link is followed, and a folder that can't be
    /// read counts as empty.
    pub(crate) fn of(workspace: &Path) -> FileStamps {
        let mut files = BTreeMap::new();
        // The workspace itself is none.
        let mut folders: Vec<Option<WorkspacePath>> = vec![None];
        while let Some(folder) = folders.pop() {
            let there = folder.as_ref().map_or_else(
                || workspace.to_owned(),
                |folder| workspace.join(folder.as_path()),
            );
            for entry in fs::read_dir(there).into_iter().flatten().flatten() {
                let Ok(found) = entry.metadata() else {
                    continue;
                };
                let name = entry.file_name();
                let path = WorkspacePath::below(folder.as_ref(), &name);
                if !found.is_dir() {
                    let stamp = Stamp {
                        size: found.size(),
                        changed: (found.mtime(), found.mtime_nsec()),
                        mode: found.mode(),
                    };
                    files.insert(path, stamp);
                } else if name != ".git" {
                    folders.push(Some(path));
                }
            }
        }
        FileStamps(files)
    }

    /// The files that are new, gone or changed in `now`, in the order of their names.
    pub(crate) fn changed_in(&self, now: &FileStamps) -> Vec<WorkspacePath> {
        let gone_or_changed = self
            .0
            .iter()
            .filter(|(path, stamp)| now.0.get(path) != Some(stamp));
        let new = now.0.iter().filter(|(path, _)| !self.0.contains_key(path));
        let mut changed: Vec<WorkspacePath> = gone_or_changed
            .chain(new)
            .map(|(path, _)| path.clone())
            .collect();
        changed.sort();
        changed
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn every_file_that_is_new_gone_or_changed_is_named_and_none_of_git_s() {
        let folder = std::env::temp_dir().join(format!("halter-stamps-{}", std::process::id()));
        fs::create_dir_all(folder.join("src/.git")).unwrap();
        for name in ["same", "gone", "longer", "src/mode", "src/.git/HEAD"] {
            fs::write(folder.join(name), "as it was").unwrap();
        }
        // It leads back to the workspace, and following it would never end.
        symlink(&folder, folder.join("src/link")).unwrap();
        let before = FileStamps::of(&folder);
        let nothing = before.changed_in(&FileStamps::of(&folder));

        fs::remove_file(folder.join("gone")).unwrap();
        fs::write(folder.join("longer"), "longer than it was").unwrap();
        fs::write(folder.join("src/new"), "").unwrap();
        fs::write(folder.join("src/.git/HEAD"), "moved on").unwrap();
        let mode = fs::Permissions::from_mode(0o700);
        fs::set_permissions(folder.join("src/mode"), mode).unwrap();
        let changed = before.changed_in(&FileStamps::of(&folder));

        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(nothing, []);
        let changed: Vec<String> = changed.iter().map(ToString::to_string).collect();
        assert_eq!(changed, ["gone", "longer", "src/mode", "src/new"]);
    }

    #[test]
    fn a_file_with_another_time_counts_as_changed() {
        let stamp = Stamp {
            size: 3,
            changed: (100, 5),
            mode: 0o644,
        };
        let path = WorkspacePath::new("a").unwrap();
        let at = |stamp| FileStamps(BTreeMap::from([(path.clone(), stamp)]));
        let later = Stamp {
            changed: (100, 6),
            ..stamp
        };
        assert_eq!(at(stamp).changed_in(&at(stamp)), []);
        assert_eq!(at(stamp).changed_in(&at(later)), [path]);
    }
}
