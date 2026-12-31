//! Puts the user's home folder together without its hidden files, for a sandbox that runs for
//! hours.
//!
//! bubblewrap hides a file by covering it. A program outside that saves by putting a new file in
//! its place, as a shell does with its history, uncovers the name. So a sandbox that lasts gets a
//! home folder made of the other entries alone, where a hidden name is missing and stays missing.

use std::ffi::OsString;
use std::fs::{self, DirEntry};
use std::path::{Path, PathBuf};

use crate::sandbox::file_rules::FileRules;

/// The most entries a home folder is put together from. bubblewrap needs about a second for these,
/// and four for twice as many.
const MOST_ENTRIES: usize = 1_000;

/// The folders that every sandbox makes anew, which a home folder may not cover.
const MADE_ANEW: [&str; 4] = ["/proc", "/dev", "/run", "/tmp"];

/// The arguments that put a home folder together, and what is not in it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct HomeFolder {
    /// The arguments, a folder before what lies in it.
    pub(super) arguments: Vec<OsString>,
    /// The folders that were made, to close to writes once every mount is in place.
    pub(super) made: Vec<PathBuf>,
    /// The hidden paths that are not in it, also those that are missing now.
    pub(super) left_out: Vec<PathBuf>,
}

/// The folder `home` without what `rules` hide in it. A folder on the way to a hidden path is put
/// together in the same way, and a link stays a link. Entries that are made later don't show.
///
/// A hidden path inside a folder that a rule shows, such as the workspace, is not left out: that
/// folder comes in whole. There is none at all, and nothing is left out, when such a folder is the
/// home folder or lies around it, when the home folder is hidden itself or missing, when it is `/`
/// as in some containers, and when it has too many entries.
///
/// A folder that can't be listed comes out empty. An entry that can't be looked at, such as a
/// network disk that has gone away, is left out.
pub(super) fn without_hidden(home: &Path, rules: &FileRules) -> Option<HomeFolder> {
    let shown: Vec<&Path> = rules
        .all_writable()
        .chain([rules.workspace.as_path()])
        .chain(rules.readable.iter().map(PathBuf::as_path))
        .collect();
    let covers_another = MADE_ANEW
        .iter()
        .any(|made| Path::new(made).starts_with(home));
    let is_hidden = rules.hidden.iter().any(|path| home.starts_with(path));
    let is_shown = shown.iter().any(|folder| home.starts_with(folder));
    if covers_another || is_hidden || is_shown || !home.is_dir() {
        return None;
    }
    let mut folder = HomeFolder {
        left_out: rules
            .hidden
            .iter()
            .filter(|path| path.starts_with(home))
            .filter(|path| !shown.iter().any(|folder| path.starts_with(folder)))
            .cloned()
            .collect(),
        ..HomeFolder::default()
    };
    let mut entries = MOST_ENTRIES;
    folder.put_together(home, &mut entries)?;
    Some(folder)
}

impl HomeFolder {
    /// Makes `folder` with its entries, or gives none when there are more than `entries_left`.
    fn put_together(&mut self, folder: &Path, entries_left: &mut usize) -> Option<()> {
        self.arguments
            .extend(["--tmpfs".into(), folder.to_owned().into()]);
        self.made.push(folder.to_owned());
        let listed = fs::read_dir(folder).into_iter().flatten().flatten();
        for entry in listed {
            *entries_left = entries_left.checked_sub(1)?;
            let path = entry.path();
            if self.left_out.contains(&path) {
                continue;
            }
            let leads_to_hidden = |hidden: &PathBuf| hidden.starts_with(&path);
            if is_folder(&entry) && self.left_out.iter().any(leads_to_hidden) {
                self.put_together(&path, entries_left)?;
                continue;
            }
            if let Ok(target) = fs::read_link(&path) {
                self.arguments
                    .extend(["--symlink".into(), target.into(), path.into()]);
            } else if fs::metadata(&path).is_ok() {
                // One that goes away before the sandbox starts is no reason not to start. One that
                // is there and can't be looked at would be.
                let entry = path.into_os_string();
                self.arguments
                    .extend(["--ro-bind-try".into(), entry.clone(), entry]);
            }
        }
        Some(())
    }
}

fn is_folder(entry: &DirEntry) -> bool {
    entry.file_type().is_ok_and(|kind| kind.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::file_rules::WorkspaceAccess;
    use std::os::unix::fs::symlink;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir()
                .join(format!("halter-home-folder-{}-{name}", std::process::id()));
            fs::create_dir_all(&path).expect("the temporary folder is writable");
            Scratch(path)
        }

        /// Rules that hide `hidden` in this folder and let commands write its folder `work`.
        fn hiding(&self, hidden: &[&str]) -> FileRules {
            FileRules {
                workspace: self.0.join("work"),
                workspace_access: WorkspaceAccess::Writable,
                temp: self.0.join(".halter/temp"),
                writable: Vec::new(),
                readable: vec![self.0.join(".halter/outputs")],
                protected: Vec::new(),
                hidden: hidden.iter().map(|path| self.0.join(path)).collect(),
                apple_folders: Vec::new(),
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A folder left in the temporary folder is harmless.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The arguments, with the home folder's own path left out and in a fixed order.
    fn mounts(home: &Path, folder: &HomeFolder) -> Vec<String> {
        let text: Vec<String> = folder
            .arguments
            .iter()
            .map(|argument| {
                argument
                    .to_string_lossy()
                    .replace(&format!("{}", home.display()), "~")
            })
            .collect();
        let mut mounts: Vec<String> = Vec::new();
        for word in text {
            match mounts.last_mut() {
                Some(mount) if !word.starts_with("--") => *mount = format!("{mount} {word}"),
                _ => mounts.push(word),
            }
        }
        mounts.sort();
        mounts
    }

    #[test]
    fn a_hidden_path_is_missing_and_a_folder_on_the_way_to_one_is_put_together() {
        let home = Scratch::new("together");
        for folder in ["work", ".ssh", ".cargo/registry", ".config"] {
            fs::create_dir_all(home.0.join(folder)).unwrap();
        }
        for file in [".netrc", ".cargo/credentials", "diary.txt", ".config/theme"] {
            fs::write(home.0.join(file), "text").unwrap();
        }
        symlink(".netrc", home.0.join("notes")).unwrap();
        let rules = home.hiding(&[".ssh", ".netrc", ".cargo/credentials", ".config/gh"]);

        let folder = without_hidden(&home.0, &rules).unwrap();

        assert_eq!(
            mounts(&home.0, &folder),
            [
                "--ro-bind-try ~/.cargo/registry ~/.cargo/registry",
                "--ro-bind-try ~/.config/theme ~/.config/theme",
                "--ro-bind-try ~/diary.txt ~/diary.txt",
                "--ro-bind-try ~/work ~/work",
                "--symlink .netrc ~/notes",
                "--tmpfs ~",
                "--tmpfs ~/.cargo",
                "--tmpfs ~/.config",
            ]
        );
        assert_eq!(folder.left_out, rules.hidden);
        assert_eq!(folder.made.len(), 3);
        assert_eq!(folder.made[0], home.0);
    }

    #[test]
    fn a_link_on_the_way_to_a_hidden_path_stays_a_link() {
        let home = Scratch::new("link");
        fs::create_dir_all(home.0.join("dotfiles/config/gh")).unwrap();
        symlink("dotfiles/config", home.0.join(".config")).unwrap();
        let rules = home.hiding(&[".config/gh", "dotfiles/config/gh"]);

        let folder = without_hidden(&home.0, &rules).unwrap();

        assert_eq!(
            mounts(&home.0, &folder),
            [
                "--symlink dotfiles/config ~/.config",
                "--tmpfs ~",
                "--tmpfs ~/dotfiles",
                "--tmpfs ~/dotfiles/config",
            ]
        );
    }

    #[test]
    fn what_is_hidden_in_a_folder_that_is_shown_is_not_left_out() {
        let home = Scratch::new("shown");
        let rules = home.hiding(&["work/.env", ".halter/outputs/key", ".halter", "/etc/key"]);
        let folder = without_hidden(&home.0, &rules).unwrap();
        assert_eq!(folder.left_out, [home.0.join(".halter")]);
    }

    #[test]
    fn a_home_folder_that_a_rule_shows_or_that_holds_the_sandbox_s_own_is_kept_whole() {
        let home = Scratch::new("whole");
        let mut rules = home.hiding(&[".ssh"]);
        assert!(without_hidden(&home.0.join("work/below"), &rules).is_none());
        assert_eq!(without_hidden(Path::new("/"), &rules), None);
        assert_eq!(without_hidden(Path::new("/tmp"), &rules), None);
        rules.workspace.clone_from(&home.0);
        rules.workspace_access = WorkspaceAccess::ReadOnly;
        assert_eq!(without_hidden(&home.0, &rules), None);
    }

    #[test]
    fn a_home_folder_with_too_many_entries_is_kept_whole() {
        let home = Scratch::new("many");
        let rules = home.hiding(&[".cargo/credentials"]);
        fs::create_dir(home.0.join(".cargo")).unwrap();
        for number in 1..MOST_ENTRIES {
            fs::write(home.0.join(".cargo").join(number.to_string()), "").unwrap();
        }
        assert!(without_hidden(&home.0, &rules).is_some());
        fs::write(home.0.join("one-more"), "").unwrap();
        assert_eq!(without_hidden(&home.0, &rules), None);
    }

    #[test]
    fn a_home_folder_that_is_hidden_or_missing_is_left_to_the_other_mounts() {
        let home = Scratch::new("hidden");
        fs::create_dir(home.0.join("me")).unwrap();
        for hidden in ["me", ""] {
            let rules = home.hiding(&["me/.ssh", hidden]);
            assert_eq!(without_hidden(&home.0.join("me"), &rules), None);
        }
        let rules = home.hiding(&["me/.ssh"]);
        assert!(without_hidden(&home.0.join("me"), &rules).is_some());
        assert_eq!(without_hidden(&home.0.join("nobody"), &rules), None);
    }
}
