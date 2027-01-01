//! Tells which folders outside the project the user may be asked about, and why others are never
//! offered: the computer runs or trusts what is in them.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::sandbox::file_rules::{FileRules, Ways, WorkspaceAccess, resolved};

/// The folders right below the home folder that the system or its programs trust, beside every one
/// whose name starts with a dot.
const TRUSTED_IN_HOME: [&str; 2] = ["Library", "Applications"];

/// Where the disks lie that the user plugged in or connected. Outside the home folder nothing else
/// is offered, since the rest of a disk is the system's.
const OTHER_DISKS: [&str; 4] = ["/Volumes", "/media", "/run/media", "/mnt"];

/// Why a folder is never offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NeverOffered {
    /// It is the home folder or holds it.
    #[error("it holds the whole home folder")]
    HoldsHome,
    /// A folder on the way to it has a name with a dot in front, such as `.config` or `.git`.
    #[error("it lies in a folder whose name starts with a dot, where programs keep their settings")]
    Settings,
    /// It is one that the system or its programs trust.
    #[error("the computer trusts what is in it")]
    Trusted,
    /// Programs are started from it by their name.
    #[error("programs are started from it")]
    Programs,
    /// The session's rules keep commands from reading it.
    #[error("it is hidden from commands")]
    Hidden,
    /// The user's policy keeps it as it is.
    #[error("the user's policy keeps it read-only")]
    KeptReadOnly,
    /// It lies neither in the home folder nor on another disk.
    #[error("it is one of the system's folders")]
    System,
}

/// What the answer depends on beside the session's rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UserFolders {
    /// The user's home folder, with links followed.
    pub(crate) home: PathBuf,
    /// The folders that programs are found in by their name, and those of programs that Halter starts
    /// outside the sandbox, with links followed.
    pub(crate) programs: Vec<PathBuf>,
    /// The folders in the `PATH` of commands, as they were named.
    named_programs: Vec<PathBuf>,
    /// The files and folders that Halter itself runs or goes by outside the sandbox, as they were
    /// named.
    pub(crate) relied_on: Vec<PathBuf>,
}

impl UserFolders {
    /// The folders of the user whose home is `home` and whose commands get `path` as their `PATH`,
    /// when Halter itself runs or goes by the files `relied_on`.
    pub(crate) fn new(home: &Path, path: Option<&OsStr>, relied_on: &[PathBuf]) -> UserFolders {
        let named_programs: Vec<PathBuf> = std::env::split_paths(path.unwrap_or_default())
            .filter(|folder| folder.is_absolute())
            .collect();
        UserFolders {
            home: resolved(home),
            programs: named_programs
                .iter()
                .map(|folder| resolved(folder))
                .collect(),
            named_programs,
            relied_on: relied_on.to_vec(),
        }
    }

    /// Why the user is never asked about `folder`, whose links are followed, in a session with these
    /// `rules`, or none when they may be.
    pub(crate) fn never_offers(&self, folder: &Path, rules: &FileRules) -> Option<NeverOffered> {
        if rules.hides(folder) {
            return Some(NeverOffered::Hidden);
        }
        if self.home.starts_with(folder) {
            return Some(NeverOffered::HoldsHome);
        }
        if self.programs.iter().any(|place| folder.starts_with(place)) {
            return Some(NeverOffered::Programs);
        }
        if rules.protected.iter().any(|kept| folder.starts_with(kept)) {
            return Some(NeverOffered::KeptReadOnly);
        }
        let below = match folder.strip_prefix(&self.home) {
            Ok(below) if TRUSTED_IN_HOME.iter().any(|name| below.starts_with(name)) => {
                return Some(NeverOffered::Trusted);
            }
            Ok(below) => below,
            Err(_) => match OTHER_DISKS
                .iter()
                .find_map(|disks| folder.strip_prefix(disks).ok())
            {
                Some(disk) if disk != Path::new("") => disk,
                Some(_) | None => return Some(NeverOffered::System),
            },
        };
        let is_settings =
            |part: std::path::Component<'_>| part.as_os_str().as_encoded_bytes().starts_with(b".");
        below
            .components()
            .any(is_settings)
            .then_some(NeverOffered::Settings)
    }

    /// Those of `folders`, whose links are followed, that the user may be asked to open to every
    /// command of a session with these `rules`. It looks at the disk, at the links that the computer
    /// goes by once for all of them.
    pub(crate) fn that_can_open(
        &self,
        mut folders: Vec<PathBuf>,
        rules: &FileRules,
    ) -> Vec<PathBuf> {
        folders.retain(|folder| self.rules_let_open(folder, rules));
        if !folders.is_empty() {
            let trusted = self.trusted_ways(rules);
            folders.retain(|folder| {
                let (mut ends, mut turns) = (trusted.ends.iter(), trusted.turns.iter());
                !ends.any(|end| end.starts_with(folder) || folder.starts_with(end))
                    && !turns.any(|turn| turn.starts_with(folder))
            });
        }
        folders
    }

    /// Whether `folder` may be opened as far as the rules and what Halter relies on go. More is closed
    /// here than for one copied file: a folder with anything in it that the rules treat in another way
    /// stays shut, since a command could move what lies around that. So does one that Halter's own
    /// program or a profile is reached through, since a command could put another in its place.
    fn rules_let_open(&self, folder: &Path, rules: &FileRules) -> bool {
        let kept = rules
            .all_writable()
            .chain([rules.workspace.as_path()])
            .chain(rules.readable.iter().map(PathBuf::as_path))
            .chain(rules.protected.iter().map(PathBuf::as_path))
            .chain(rules.hidden.iter().map(PathBuf::as_path))
            .chain(self.programs.iter().map(PathBuf::as_path));
        // A session that only reads changes nothing of the user's, wherever it lies.
        rules.workspace_access == WorkspaceAccess::Writable
            && !rules.is_written_by_commands(folder)
            && self.never_offers(folder, rules).is_none()
            && !kept.into_iter().any(|path| path.starts_with(folder))
            && self.stays_reliable(folder, rules)
    }

    /// Whether nothing that Halter relies on, a file or all that a folder holds, could be changed or
    /// led elsewhere with `folder` open.
    fn stays_reliable(&self, folder: &Path, rules: &FileRules) -> bool {
        let opened = rules.opening(folder);
        let mut relied_on = self.relied_on.iter();
        relied_on.all(|file| {
            opened.keeps_place_of("a file Halter relies on", file)
                && !folder.starts_with(resolved(file))
        })
    }

    /// Where the computer is led by each link with a dot in front of its name in the home folder, in
    /// `.config` there, or in a folder that programs are started from, and by the name of each such
    /// folder. Many people keep the settings of their shell or their own programs in another folder
    /// that way, and what a command put there, or in the place of a link on the way, would run outside
    /// the sandbox later.
    fn trusted_ways(&self, rules: &FileRules) -> Ways {
        let has_dot = |path: &PathBuf| {
            let name = path.file_name().unwrap_or_default();
            name.as_encoded_bytes().starts_with(b".")
        };
        let config = self.home.join(".config");
        let links = links_in(&self.home)
            .filter(has_dot)
            .chain(links_in(&config))
            .chain(self.programs.iter().flat_map(|place| links_in(place)));
        rules.ways_outside_hidden(links.chain(self.named_programs.iter().cloned()))
    }

    /// The folder to ask the user about after a command named `file`, which it could not write: the
    /// nearest one that is there around what the name leads to. None when that one is never opened. It
    /// looks at the disk.
    pub(crate) fn to_open_for(&self, file: &Path, rules: &FileRules) -> Option<PathBuf> {
        self.to_open_for_all(&[file.to_owned()], rules).pop()
    }

    /// The folders to ask the user about for `files`, each once, as [`UserFolders::to_open_for`] gives
    /// them.
    pub(crate) fn to_open_for_all(&self, files: &[PathBuf], rules: &FileRules) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = Vec::new();
        for folder in files.iter().filter_map(|file| folder_around(file, rules)) {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        self.that_can_open(folders, rules)
    }
}

/// The nearest folder that is there around what `file` leads to. None when its name leads into a
/// hidden folder or can't be written as text.
fn folder_around(file: &Path, rules: &FileRules) -> Option<PathBuf> {
    // What a hidden folder holds is not looked at.
    if !file.is_absolute() || rules.hides_by_name(file) {
        return None;
    }
    let real = rules.real_outside_hidden(file);
    let around = real.ancestors().skip(1).find(|folder| folder.is_dir())?;
    let folder = around.canonicalize().ok()?;
    // The record and the question hold it as text.
    folder.to_str().is_some().then_some(folder)
}

/// The links in `folder`, or nothing when it can't be read.
fn links_in(folder: &Path) -> impl Iterator<Item = PathBuf> {
    let found = std::fs::read_dir(folder).into_iter().flatten().flatten();
    found
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_symlink()))
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_anything_in_it_that_the_rules_name_is_not_opened() {
        let rules = FileRules {
            workspace: PathBuf::from("/no-such/sam/code/shop"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/no-such/sam/short/temp"),
            writable: vec![PathBuf::from("/no-such/sam/build/cache")],
            readable: vec![PathBuf::from("/no-such/sam/skills/dates")],
            protected: vec![PathBuf::from("/no-such/sam/plans/2027")],
            hidden: vec![PathBuf::from("/no-such/sam/private/keys")],
            pages: None,
        };
        let programs = Some(OsStr::new("/no-such/sam/tools/bin"));
        let folders = UserFolders::new(Path::new("/no-such/sam"), programs, &[]);
        let opens = |folder: &str, rules: &FileRules| {
            let folder = PathBuf::from(folder);
            folders.that_can_open(vec![folder.clone()], rules) == [folder]
        };
        assert!(opens("/no-such/sam/Desktop", &rules));
        assert!(opens("/no-such/sam/plans/2026", &rules));
        for closed in [
            "code",
            "short",
            "build",
            "skills",
            "plans",
            "private",
            "tools",
            // Commands write there already.
            "code/shop/src",
            "build/cache/a",
            "Library",
            ".config",
            "",
        ] {
            assert!(
                !opens(&format!("/no-such/sam/{closed}"), &rules),
                "{closed}"
            );
        }
        let only_reads = FileRules {
            workspace_access: WorkspaceAccess::ReadOnly,
            ..rules
        };
        assert!(!opens("/no-such/sam/Desktop", &only_reads));
    }

    #[test]
    fn a_folder_that_halter_itself_runs_or_reads_a_file_through_is_not_opened() {
        let scratch = std::env::temp_dir().join(format!("halter-relied-on-{}", std::process::id()));
        for folder in ["builds/halter", "links", "Desktop"] {
            std::fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        let home = scratch.canonicalize().unwrap();
        std::os::unix::fs::symlink(home.join("Desktop"), home.join("links/out")).unwrap();
        let rules = FileRules {
            workspace: home.join("work"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/no-such/temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
            pages: None,
        };
        let opened = |file: &str| {
            let folders = UserFolders::new(&home, None, &[home.join(file)]);
            let names = ["builds", "builds/halter", "links", "Desktop"];
            let all = names.iter().map(|name| home.join(name)).collect();
            let opened = folders.that_can_open(all, &rules);
            let below = opened
                .iter()
                .map(|folder| folder.strip_prefix(&home).unwrap());
            below
                .map(|folder| folder.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(opened("builds/halter/halter"), ["links", "Desktop"]);
        // A command could change the link on the way as well as the file.
        assert_eq!(opened("links/out/p.toml"), ["builds", "builds/halter"]);
        let folders = UserFolders::new(&home, None, &[]);
        let desktop = Some(home.join("Desktop"));
        assert_eq!(
            folders.to_open_for(&home.join("Desktop/note"), &rules),
            desktop
        );
        // Nothing says which folder a name with no folder in front of it was meant from.
        let here = std::env::current_dir().unwrap();
        let folders = UserFolders::new(here.parent().unwrap(), None, &[]);
        let source = Some(here.join("src"));
        assert_eq!(folders.to_open_for(&here.join("src/note"), &rules), source);
        assert_eq!(folders.to_open_for(Path::new("src/note"), &rules), None);
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_folder_that_a_link_trusts_is_not_opened_and_a_linked_file_names_its_real_one() {
        use std::os::unix::fs::symlink;
        let name = format!("halter-linked-settings-{}", std::process::id());
        let scratch = std::env::temp_dir().join(name);
        for folder in [
            "dotfiles/editor",
            "tools",
            "Desktop",
            "Documents",
            "mine/build",
            "bin",
            ".config",
        ] {
            std::fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        let home = scratch.canonicalize().unwrap();
        let rules = FileRules {
            workspace: home.join("work"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/no-such/temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
            pages: None,
        };
        let programs = home.join("bin");
        let folders = UserFolders::new(&home, Some(programs.as_os_str()), &[]);
        let opened = || {
            let names = ["dotfiles", "dotfiles/editor", "tools", "mine", "Desktop"];
            let all = names.iter().map(|name| home.join(name)).collect();
            let opened = folders.that_can_open(all, &rules);
            let below = opened
                .iter()
                .map(|folder| folder.strip_prefix(&home).unwrap());
            below
                .map(|folder| folder.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(opened().len(), 5);
        // A link with a plain name leads to nothing that a program goes by.
        symlink(home.join("Desktop"), home.join("desk")).unwrap();
        // The file is not there yet.
        symlink(home.join("dotfiles/zshrc"), home.join(".zshrc")).unwrap();
        assert_eq!(opened(), ["dotfiles/editor", "tools", "mine", "Desktop"]);
        symlink(home.join("dotfiles/editor"), home.join(".config/editor")).unwrap();
        symlink(home.join("tools"), home.join(".tools")).unwrap();
        assert_eq!(opened(), ["mine", "Desktop"]);
        symlink(home.join("mine/build/count"), home.join("bin/count")).unwrap();
        assert_eq!(opened(), ["Desktop"]);

        std::fs::write(home.join("Documents/plan"), "").unwrap();
        symlink(home.join("Documents/plan"), home.join("Desktop/plan")).unwrap();
        assert_eq!(
            folders.to_open_for(&home.join("Desktop/plan"), &rules),
            Some(home.join("Documents"))
        );
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_folder_with_a_link_on_the_way_to_what_the_computer_trusts_is_not_opened() {
        use std::os::unix::fs::symlink;
        let name = format!("halter-trusted-ways-{}", std::process::id());
        let scratch = std::env::temp_dir().join(name);
        for folder in [
            "real/bin",
            "shell",
            "tools",
            "out/in",
            "out/beside",
            "Desktop",
        ] {
            std::fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        let home = scratch.canonicalize().unwrap();
        let rules = FileRules {
            workspace: home.join("work"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/no-such/temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
            pages: None,
        };
        // `tools/bin` is a link in the `PATH`, and the folder it leads to holds the programs.
        symlink(home.join("real/bin"), home.join("tools/bin")).unwrap();
        let path = home.join("tools/bin");
        let folders = UserFolders::new(&home, Some(path.as_os_str()), &[]);
        let opens = |name: &str| {
            let folder = home.join(name);
            folders.that_can_open(vec![folder.clone()], &rules) == [folder]
        };
        assert!(!opens("tools"));
        assert!(!opens("real"));
        // The shell's settings are reached through a second link, which goes out of a folder again.
        symlink(home.join("shell/zshrc"), home.join(".zshrc")).unwrap();
        assert!(!opens("shell"));
        assert!(opens("out/in"));
        symlink("../out/in/../zshrc", home.join("shell/zshrc")).unwrap();
        assert!(!opens("shell"));
        assert!(!opens("out/in"));
        assert!(opens("out/beside"));
        assert!(opens("Desktop"));
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_folder_that_the_computer_runs_or_trusts_things_from_is_never_offered() {
        let rules = FileRules {
            workspace: PathBuf::from("/no-such/sam/code/shop"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/no-such/temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: vec![PathBuf::from("/no-such/sam/plans")],
            hidden: vec![
                PathBuf::from("/no-such/sam/.ssh"),
                PathBuf::from("/no-such/sam/halter"),
            ],
            pages: None,
        };
        let folders = UserFolders::new(
            Path::new("/no-such/sam"),
            Some(OsStr::new("/no-such/sam/tools/bin:relative:/usr/bin")),
            &[],
        );
        for (folder, why) in [
            ("/no-such/sam/Desktop", None),
            ("/no-such/sam/Documents/2027/may", None),
            ("/no-such/sam/tools", None),
            ("/no-such/sam/Library books", None),
            ("/Volumes/USB/photos", None),
            ("/mnt/share", None),
            ("/no-such/sam", Some(NeverOffered::HoldsHome)),
            ("/no-such", Some(NeverOffered::HoldsHome)),
            ("/", Some(NeverOffered::HoldsHome)),
            ("/no-such/sam/.config", Some(NeverOffered::Settings)),
            ("/no-such/sam/.local/bin", Some(NeverOffered::Settings)),
            (
                "/no-such/sam/code/x/.git/hooks",
                Some(NeverOffered::Settings),
            ),
            ("/Volumes/USB/.Trashes", Some(NeverOffered::Settings)),
            ("/no-such/sam/Library", Some(NeverOffered::Trusted)),
            (
                "/no-such/sam/Library/LaunchAgents",
                Some(NeverOffered::Trusted),
            ),
            ("/no-such/sam/Applications", Some(NeverOffered::Trusted)),
            ("/no-such/sam/tools/bin", Some(NeverOffered::Programs)),
            ("/no-such/sam/.ssh", Some(NeverOffered::Hidden)),
            ("/no-such/sam/halter/temp", Some(NeverOffered::Hidden)),
            ("/no-such/sam/plans/may", Some(NeverOffered::KeptReadOnly)),
            ("/etc", Some(NeverOffered::System)),
            ("/Volumes", Some(NeverOffered::System)),
            ("/no-such/kim/Desktop", Some(NeverOffered::System)),
        ] {
            assert_eq!(
                folders.never_offers(Path::new(folder), &rules),
                why,
                "{folder}"
            );
        }
    }
}
