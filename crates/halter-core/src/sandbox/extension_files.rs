//! What the program of a server or a hook sees of the machine: the system's own folders, the
//! files the user approved, and of the workspace what the policy says.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::extension_install::ExtensionInstall;
use crate::policy::ServerWorkspace;
use crate::sandbox::changeable_link::links_on_the_way;
use crate::sandbox::file_rules::{FileRules, FileRulesError, WorkspaceAccess};
use crate::sandbox::stand_in::is_left_stand_in;

/// The folders of a system that hold its programs, their libraries and their settings. Only an
/// administrator changes them, so a program may load from them what no pin covers.
#[cfg(not(target_os = "macos"))]
const SYSTEM_FOLDERS: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/etc",
    "/nix/store",
];

/// As on Linux. `/usr/local`, `/opt/homebrew` and `/Library/Frameworks` are left out: the user can
/// change them without a password, so what a program loads from there has to be pinned.
#[cfg(target_os = "macos")]
const SYSTEM_FOLDERS: &[&str] = &[
    "/System",
    "/bin",
    "/sbin",
    "/usr/bin",
    "/usr/lib",
    "/usr/libexec",
    "/usr/sbin",
    "/usr/share",
    "/private/etc",
    "/private/var/db/dyld",
    "/private/var/db/timezone",
    "/private/var/select",
    "/Library/Apple",
    COMMAND_LINE_TOOLS,
];

/// Where a Mac installs its developer tools, Git and Python among them. Only an administrator can
/// change them.
pub(crate) const COMMAND_LINE_TOOLS: &str = "/Library/Developer/CommandLineTools";

/// Folders whose files a program never sees. The sandbox fills these itself, since the real ones
/// hold other programs' memory and the sockets that lead out of any sandbox.
#[cfg(not(target_os = "macos"))]
const NEVER_SHOWN: &[&str] = &["/dev", "/proc", "/run", "/sys"];

/// As on Linux. Below `/System/Volumes`, every file of the user has a second name that no rule
/// has.
#[cfg(target_os = "macos")]
const NEVER_SHOWN: &[&str] = &["/dev", "/System/Volumes"];

/// The most files, folders and links that are shown one by one. With this many, bubblewrap takes
/// about a second to start, and it stops at 9,000 arguments, of which each place takes three.
const MOST_PLACES: usize = 1_000;

/// What a pinned path is called in an error.
const EXTENSION_FILE: &str = "the extension's file or folder";

/// The files one program sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtensionFiles {
    /// What it may read and write besides the system's folders. Nothing else is there for it.
    pub(crate) rules: FileRules,
    /// The links outside the folders it sees that lead to its files, each with the real path at
    /// its end. A program is often started by a link, and looks for its packages from there.
    pub(crate) links: BTreeMap<PathBuf, PathBuf>,
}

/// The system's folders that this machine has.
pub(crate) fn system_folders() -> impl Iterator<Item = &'static Path> {
    SYSTEM_FOLDERS
        .iter()
        .map(Path::new)
        .filter(|folder| fs::symlink_metadata(folder).is_ok())
}

/// What a program made of `install` sees in a session whose commands have the rules `session`.
/// It may write in `temp`, which is its own, and may do with the workspace what `workspace` and
/// the session both allow. Paths that are hidden from commands are hidden from it too.
///
/// A server lives longer than a command, and the user's own Git may run meanwhile. So all of the
/// workspace's `.git` is closed to a program that may write, not only the settings and hooks in it.
///
/// Fails when a file of the install lies where a command can change it, since the program would
/// then run what a command wrote, when it lies in a place that is hidden from commands, when the
/// files lie in more places than a sandbox can show, when the program sees the workspace and its
/// Python loads modules from there.
pub(crate) fn extension_files(
    session: &FileRules,
    install: &ExtensionInstall,
    workspace: ServerWorkspace,
    temp: &Path,
) -> Result<ExtensionFiles, FileRulesError> {
    for folder in system_folders() {
        session.outside_writable("the system's folder", folder)?;
    }
    let access = workspace_access(session, workspace);
    let shown = shown_paths(session, install)?;
    refuse_links_through_writable(session, install)?;
    if access.is_some() {
        refuse_added_folders_in_reach(session, install)?;
    }
    let mut seen: Vec<&Path> = system_folders().collect();
    seen.extend(shown.iter().map(PathBuf::as_path));
    seen.push(temp);
    if access.is_some() {
        seen.push(&session.workspace);
    }
    let links = links_outside(install, &seen);
    // One that is a link leads to what is not shown, so only a folder has to be hidden.
    let left_out: Vec<PathBuf> = install
        .left_out
        .iter()
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|found| found.is_dir()))
        .cloned()
        .collect();
    refuse_too_many(shown.len() + links.len() + left_out.len())?;
    let in_shown_workspace = |path: &Path| access.is_some() && path.starts_with(&session.workspace);
    // What commands may write is no part of what the user approved, wherever it lies.
    let written_by_commands = session
        .all_writable()
        .chain([session.workspace.as_path()])
        .filter(|path| !in_shown_workspace(path))
        .map(Path::to_owned);
    let hidden = session
        .hidden
        .iter()
        .cloned()
        .chain(written_by_commands)
        .chain(left_out)
        .filter(|path| is_inside(path, &seen))
        .collect();
    let protected = match access {
        Some(WorkspaceAccess::Writable) => closed_in_workspace(session),
        Some(WorkspaceAccess::ReadOnly) | None => Vec::new(),
    };
    let rules = FileRules {
        workspace: access.map_or(temp, |_| &session.workspace).to_owned(),
        workspace_access: access.unwrap_or(WorkspaceAccess::Writable),
        temp: temp.to_owned(),
        writable: Vec::new(),
        apple_folders: Vec::new(),
        readable: shown,
        protected,
        hidden,
    };
    Ok(ExtensionFiles { rules, links })
}

/// Fails when a server with these `rules` may write a workspace whose `.git` Git would pass over.
/// Git then asks whether the workspace itself is a repository, which the server could make it look
/// like at any time while it runs. A program that runs once needs no such check: what it left is
/// looked at before the next command or program starts, as it is after a command.
pub(crate) fn refuse_without_repository(rules: &FileRules) -> Result<(), FileRulesError> {
    let may_write = rules.protected.contains(&rules.workspace.join(".git"));
    if may_write && !has_repository(&rules.workspace) {
        return Err(FileRulesError::NoRepository {
            workspace: rules.workspace.clone(),
        });
    }
    Ok(())
}

/// Whether `workspace` has a repository of its own, so that Git run there looks no further.
pub(crate) fn has_repository(workspace: &Path) -> bool {
    let git = workspace.join(".git");
    // A linked worktree has a file there, which Git never passes over.
    let is_worktree = git.is_file() && !is_left_stand_in(workspace, &git);
    is_worktree || is_repository(&git)
}

/// Whether Git takes the folder `git` for a repository. It asks for these three and passes over
/// a folder that lacks one.
fn is_repository(git: &Path) -> bool {
    let head = fs::read_to_string(git.join("HEAD")).unwrap_or_default();
    let head = head.trim_end();
    let names_a_branch = head
        .strip_prefix("ref:")
        .is_some_and(|name| name.trim_start().starts_with("refs/"));
    let names_a_commit =
        matches!(head.len(), 40 | 64) && head.bytes().all(|byte| byte.is_ascii_hexdigit());
    (names_a_branch || names_a_commit)
        && ["objects", "refs"]
            .iter()
            .all(|folder| git.join(folder).is_dir())
}

fn refuse_too_many(places: usize) -> Result<(), FileRulesError> {
    if places > MOST_PLACES {
        return Err(FileRulesError::TooManyPlaces { most: MOST_PLACES });
    }
    Ok(())
}

/// What a program may do with the workspace, or none when it does not see it.
fn workspace_access(session: &FileRules, workspace: ServerWorkspace) -> Option<WorkspaceAccess> {
    match workspace {
        ServerWorkspace::None => None,
        ServerWorkspace::Read => Some(WorkspaceAccess::ReadOnly),
        // A session that was started read-only stays so.
        ServerWorkspace::Write => Some(session.workspace_access),
    }
}

/// The real paths of the install's files and folders outside the system's folders, without those
/// that lie in another one of them.
fn shown_paths(
    session: &FileRules,
    install: &ExtensionInstall,
) -> Result<Vec<PathBuf>, FileRulesError> {
    let system: Vec<&Path> = system_folders().collect();
    let mut shown = Vec::new();
    for root in &install.roots {
        shown.push(checked(session, root)?);
    }
    for (_, target) in install.links() {
        // One that leads nowhere has nothing to show.
        if is_inside(target, &shown) || !target.exists() {
            continue;
        }
        let real = checked(session, target)?;
        if !is_inside(&real, &system) {
            shown.push(real);
            refuse_too_many(shown.len())?;
        }
    }
    let all = shown.clone();
    shown.retain(|path| {
        let in_another = all
            .iter()
            .any(|other| other != path && path.starts_with(other));
        !in_another && !is_inside(path, &system)
    });
    shown.sort();
    shown.dedup();
    Ok(shown)
}

/// Fails when a link of the install leads through a folder that commands can write, wherever it
/// ends now. A command could turn it to a file of its own while the program runs. A link that
/// itself lies in such a folder is not shown to the program as one of its files.
fn refuse_links_through_writable(
    session: &FileRules,
    install: &ExtensionInstall,
) -> Result<(), FileRulesError> {
    let in_their_reach = |link: &Path| {
        link.parent()
            .is_some_and(|folder| session.is_written_by_commands(folder))
    };
    let links = install.links().map(|(link, _)| link);
    let links = links.filter(|link| !in_their_reach(link));
    for path in install.roots.iter().map(PathBuf::as_path).chain(links) {
        if let Some(place) = session.place_commands_reach(path) {
            return Err(FileRulesError::InstallLeadsThroughWritable {
                path: path.to_owned(),
                place,
            });
        }
    }
    Ok(())
}

/// Fails when the Python of the install loads modules from a folder that commands can write. One
/// that sees no workspace sees no such folder either, and goes on without it.
fn refuse_added_folders_in_reach(
    session: &FileRules,
    install: &ExtensionInstall,
) -> Result<(), FileRulesError> {
    let mut added = install.added_folders.iter();
    match added.find(|(folder, _)| session.place_commands_reach(folder).is_some()) {
        Some((folder, named_by)) => Err(FileRulesError::PythonLoadsFromWritable {
            folder: folder.clone(),
            named_by: named_by.clone(),
        }),
        None => Ok(()),
    }
}

/// The real path of `path`, one of the install's. Fails when commands may write there, or when
/// the place is hidden from them.
fn checked(session: &FileRules, path: &Path) -> Result<PathBuf, FileRulesError> {
    let real = session.outside_writable(EXTENSION_FILE, path)?;
    let lies_in = |folder: &Path| path.starts_with(folder) || real.starts_with(folder);
    // Another session may write a workspace that is read-only in this one.
    if lies_in(&session.workspace) {
        return Err(FileRulesError::InsideWritable {
            what: EXTENSION_FILE,
            path: path.to_owned(),
            writable: session.workspace.clone(),
        });
    }
    let hidden = session.hidden.iter().find(|hidden| lies_in(hidden));
    let filled = NEVER_SHOWN
        .iter()
        .map(Path::new)
        .find(|folder| real.starts_with(folder) || folder.starts_with(&real));
    match hidden.map(PathBuf::as_path).or(filled) {
        Some(hidden) => Err(FileRulesError::InHiddenPath {
            what: EXTENSION_FILE,
            path: path.to_owned(),
            hidden: hidden.to_owned(),
        }),
        None => Ok(real),
    }
}

/// The links on the way to the install's files that lie outside the folders in `seen`.
fn links_outside(install: &ExtensionInstall, seen: &[&Path]) -> BTreeMap<PathBuf, PathBuf> {
    let mut links = BTreeMap::new();
    for path in install
        .roots
        .iter()
        .map(PathBuf::as_path)
        .chain(install.links().map(|(link, _)| link))
    {
        for link in links_on_the_way(path) {
            if is_inside(&link, seen) || links.contains_key(&link) {
                continue;
            }
            // One that leads nowhere would lead nowhere in the sandbox too.
            if let Ok(target) = link.canonicalize() {
                links.insert(link, target);
            }
        }
    }
    links
}

/// What a program that may write the workspace can't write there.
fn closed_in_workspace(session: &FileRules) -> Vec<PathBuf> {
    let git = session.workspace.join(".git");
    let mut closed = session.protected.clone();
    closed.retain(|path| !path.starts_with(&git));
    closed.push(git);
    closed
}

fn is_inside(path: &Path, folders: &[impl AsRef<Path>]) -> bool {
    folders.iter().any(|folder| path.starts_with(folder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A home folder with a workspace, an install and Halter's own folder in it, removed when
    /// dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!(
                "halter-extension-files-{}-{name}",
                std::process::id()
            ));
            for folder in [
                "work/tools",
                "work/.git/objects",
                "work/.git/refs",
                "install",
                "cache",
                ".ssh",
                ".halter/temp/s1",
            ] {
                fs::create_dir_all(path.join(folder)).expect("the temporary folder is writable");
            }
            for file in [
                "work/tools/serve",
                "install/serve",
                "cache/serve",
                ".ssh/id",
            ] {
                fs::write(path.join(file), file).expect("the folder was just made");
            }
            fs::write(path.join("work/.git/HEAD"), "ref: refs/heads/main\n")
                .expect("the folder was just made");
            // A Mac's temporary folder is reached through a link.
            Scratch(path.canonicalize().expect("the folder was just made"))
        }

        fn path(&self, inside: &str) -> PathBuf {
            self.0.join(inside)
        }

        fn rules(&self) -> FileRules {
            FileRules {
                workspace: self.path("work"),
                workspace_access: WorkspaceAccess::Writable,
                temp: self.path(".halter/temp/s1"),
                writable: vec![self.path("cache")],
                readable: vec![self.path(".halter/outputs")],
                protected: vec![
                    self.path("work/.git/hooks"),
                    self.path("work/.halter"),
                    self.path("work/lock.json"),
                ],
                hidden: vec![self.path(".ssh"), self.path(".halter")],
                apple_folders: Vec::new(),
            }
        }

        /// What a program at `command` sees with `read` besides.
        fn files(
            &self,
            command: &str,
            read: &[&str],
            workspace: ServerWorkspace,
        ) -> Result<ExtensionFiles, FileRulesError> {
            self.files_under(&self.rules(), command, read, workspace)
        }

        fn files_under(
            &self,
            rules: &FileRules,
            command: &str,
            read: &[&str],
            workspace: ServerWorkspace,
        ) -> Result<ExtensionFiles, FileRulesError> {
            let command = [self.path(command).display().to_string()];
            let read: Vec<PathBuf> = read.iter().map(|path| self.path(path)).collect();
            let install = ExtensionInstall::read(&command, &read, OsStr::new(""))
                .expect("the install can be read");
            extension_files(rules, &install, workspace, &self.temp())
        }

        fn temp(&self) -> PathBuf {
            self.path(".halter/temp/s1.mcp-example")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A folder left in the temporary folder is harmless.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_program_with_no_workspace_sees_its_install_and_writes_its_own_folder_alone() {
        let scratch = Scratch::new("none");
        let files = scratch
            .files("install/serve", &[], ServerWorkspace::None)
            .unwrap();
        assert_eq!(files.links, BTreeMap::new());
        assert_eq!(files.rules.readable, [scratch.path("install/serve")]);
        assert_eq!(files.rules.workspace, scratch.temp());
        assert_eq!(files.rules.protected, [] as [PathBuf; 0]);
        assert!(
            files
                .rules
                .all_writable()
                .all(|path| path == scratch.temp())
        );
    }

    #[test]
    fn a_folder_the_program_may_read_shows_nothing_hidden_or_written_by_commands() {
        let scratch = Scratch::new("around");
        let files = scratch
            .files("install/serve", &[""], ServerWorkspace::None)
            .unwrap();
        assert_eq!(files.rules.readable, [scratch.path("")]);
        for hidden in [".ssh", ".halter", "work", "cache", ".halter/temp/s1"] {
            let hidden = scratch.path(hidden);
            assert!(files.rules.hidden.contains(&hidden), "{hidden:?}");
        }
        // One that may use the workspace sees it, and its other folders stay out of sight.
        let files = scratch
            .files("install/serve", &[""], ServerWorkspace::Read)
            .unwrap();
        assert!(!files.rules.hidden.contains(&scratch.path("work")));
        assert!(files.rules.hidden.contains(&scratch.path("cache")));
    }

    #[test]
    fn a_writable_workspace_closes_all_of_git_and_what_the_session_protects() {
        let scratch = Scratch::new("write");
        let files = scratch
            .files("install/serve", &[], ServerWorkspace::Write)
            .unwrap();
        assert_eq!(files.rules.workspace, scratch.path("work"));
        assert_eq!(files.rules.workspace_access, WorkspaceAccess::Writable);
        assert_eq!(
            files.rules.protected,
            ["work/.halter", "work/lock.json", "work/.git"].map(|path| scratch.path(path))
        );
        let read_only = FileRules {
            workspace_access: WorkspaceAccess::ReadOnly,
            ..scratch.rules()
        };
        let files = scratch
            .files_under(&read_only, "install/serve", &[], ServerWorkspace::Write)
            .unwrap();
        assert_eq!(files.rules.workspace_access, WorkspaceAccess::ReadOnly);
    }

    #[test]
    fn a_program_commands_could_change_is_refused() {
        let scratch = Scratch::new("changed");
        // The real program lies in the workspace, however it is named.
        symlink("work/tools/serve", scratch.path("link")).unwrap();
        fs::create_dir(scratch.path("linked")).unwrap();
        symlink("../cache/serve", scratch.path("linked/serve")).unwrap();
        for (command, read) in [
            ("work/tools/serve", ""),
            ("cache/serve", ""),
            ("link", ""),
            ("install/serve", "work/tools"),
            ("install/serve", "linked"),
        ] {
            let read = Some(read).filter(|read| !read.is_empty());
            for access in [WorkspaceAccess::Writable, WorkspaceAccess::ReadOnly] {
                let rules = FileRules {
                    workspace_access: access,
                    ..scratch.rules()
                };
                let refused =
                    scratch.files_under(&rules, command, read.as_slice(), ServerWorkspace::Write);
                assert!(
                    matches!(refused, Err(FileRulesError::InsideWritable { .. })),
                    "{command} {read:?}: {refused:?}"
                );
            }
        }
    }

    #[test]
    fn a_file_in_a_hidden_place_is_refused_and_a_link_to_one_too() {
        let scratch = Scratch::new("hidden");
        fs::create_dir(scratch.path("package")).unwrap();
        symlink("../.ssh", scratch.path("package/keys")).unwrap();
        for read in [".ssh/id", ".ssh", "package"] {
            let refused = scratch.files("install/serve", &[read], ServerWorkspace::None);
            assert!(
                matches!(refused, Err(FileRulesError::InHiddenPath { .. })),
                "{read}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_link_that_leads_through_a_folder_commands_may_write_is_refused() {
        let scratch = Scratch::new("through");
        fs::create_dir(scratch.path("package")).unwrap();
        // It ends out of their reach now, and a command can turn it.
        symlink("../install", scratch.path("work/turned")).unwrap();
        for target in ["../work/turned", "../work/not-there-yet"] {
            let link = scratch.path("package/lib");
            symlink(target, &link).unwrap();
            for workspace in [ServerWorkspace::None, ServerWorkspace::Read] {
                let refused = scratch.files("install/serve", &["package"], workspace);
                assert!(
                    matches!(
                        refused,
                        Err(FileRulesError::InstallLeadsThroughWritable { .. })
                    ),
                    "{target}: {refused:?}"
                );
            }
            fs::remove_file(link).unwrap();
        }
        // One that leads to itself is no way for a command.
        symlink("loop", scratch.path("package/loop")).unwrap();
        let shown = scratch.files("install/serve", &["package"], ServerWorkspace::Read);
        assert!(shown.is_ok(), "{shown:?}");
        let through = scratch.files("work/turned/serve", &[], ServerWorkspace::None);
        assert!(through.is_err(), "{through:?}");
    }

    #[test]
    fn a_python_that_sees_the_workspace_may_load_no_modules_from_there() {
        let scratch = Scratch::new("added");
        for folder in ["python/bin", "python/lib/python3.13/site-packages"] {
            fs::create_dir_all(scratch.path(folder)).unwrap();
        }
        for file in ["python/bin/python3.13", "python/lib/python3.13/os.py"] {
            fs::write(scratch.path(file), "").unwrap();
        }
        let file = scratch.path("python/lib/python3.13/site-packages/shop.pth");
        let files = |folder: &str, workspace| {
            fs::write(&file, scratch.path(folder).display().to_string()).unwrap();
            scratch.files("python/bin/python3.13", &[], workspace)
        };
        // Nothing is there yet, and a command can make it.
        for (folder, workspace) in [
            ("work/src", ServerWorkspace::Read),
            ("work", ServerWorkspace::Write),
        ] {
            let refused = files(folder, workspace);
            let expected = FileRulesError::PythonLoadsFromWritable {
                folder: scratch.path(folder),
                named_by: file.clone(),
            };
            let why = refused.unwrap_err().to_string();
            assert_eq!(why, expected.to_string());
        }
        assert!(files("work/src", ServerWorkspace::None).is_ok());
        assert!(files("other/src", ServerWorkspace::Read).is_ok());
    }

    #[test]
    fn a_device_or_a_folder_that_holds_them_is_refused() {
        let scratch = Scratch::new("devices");
        for root in ["/"].iter().chain(NEVER_SHOWN) {
            let install = ExtensionInstall {
                roots: vec![(*root).into()],
                left_out: Vec::new(),
                libraries: Vec::new(),
                added_folders: BTreeMap::new(),
                pinned: crate::pinned_files::PinnedFiles::default(),
                certificate_check: crate::extension_install::CertificateCheck::Program,
            };
            let refused = extension_files(
                &scratch.rules(),
                &install,
                ServerWorkspace::None,
                &scratch.temp(),
            );
            assert!(
                matches!(refused, Err(FileRulesError::InHiddenPath { .. })),
                "{root}: {refused:?}"
            );
        }
    }

    #[test]
    fn links_outside_the_shown_folders_are_kept_with_where_they_end() {
        let scratch = Scratch::new("links");
        fs::create_dir_all(scratch.path("versions/2/lib")).unwrap();
        fs::create_dir_all(scratch.path("elsewhere")).unwrap();
        fs::write(scratch.path("versions/2/serve"), "").unwrap();
        fs::write(scratch.path("elsewhere/real"), "").unwrap();
        symlink("2", scratch.path("versions/current")).unwrap();
        symlink("versions/current/serve", scratch.path("serve")).unwrap();
        // A link inside a shown folder leads out of it by way of another link.
        symlink("real", scratch.path("elsewhere/next")).unwrap();
        symlink(
            "../../../elsewhere/next",
            scratch.path("versions/2/lib/out"),
        )
        .unwrap();
        symlink("nowhere", scratch.path("versions/2/lib/broken")).unwrap();

        let files = scratch
            .files("serve", &["versions/2/lib"], ServerWorkspace::None)
            .unwrap();

        let expected = [
            ("elsewhere/next", "elsewhere/real"),
            ("serve", "versions/2/serve"),
            ("versions/current", "versions/2"),
        ];
        assert_eq!(
            files.links,
            expected
                .map(|(link, target)| (scratch.path(link), scratch.path(target)))
                .into()
        );
        let shown = ["elsewhere/real", "versions/2/lib", "versions/2/serve"];
        assert_eq!(files.rules.readable, shown.map(|path| scratch.path(path)));
    }

    #[test]
    fn files_in_more_places_than_a_sandbox_can_show_are_refused() {
        let scratch = Scratch::new("places");
        fs::create_dir_all(scratch.path("packages")).unwrap();
        for number in 0..MOST_PLACES {
            let file = scratch.path(&format!("packages/{number}"));
            fs::write(&file, "").unwrap();
            symlink(&file, scratch.path(&format!("install/{number}"))).unwrap();
            // A link into the system's folders takes no place of its own.
            symlink("/bin/sh", scratch.path(&format!("install/sh{number}"))).unwrap();
        }
        let shown = |read: &[&str]| scratch.files("install/serve", read, ServerWorkspace::None);
        let refused = shown(&["install"]);
        assert!(
            matches!(refused, Err(FileRulesError::TooManyPlaces { .. })),
            "{refused:?}"
        );
        // The way out that the refusal names.
        assert!(shown(&["install", "packages"]).is_ok());
        fs::remove_file(scratch.path("install/0")).unwrap();
        fs::remove_file(scratch.path("install/1")).unwrap();
        assert!(shown(&["install"]).is_ok());
    }

    #[test]
    fn links_that_lie_outside_the_shown_files_count_as_places_too() {
        let scratch = Scratch::new("many-links");
        fs::create_dir_all(scratch.path("links")).unwrap();
        // All lead to the one file that is shown.
        let links: Vec<String> = (0..MOST_PLACES)
            .map(|number| format!("links/{number}"))
            .collect();
        let links: Vec<&str> = links.iter().map(String::as_str).collect();
        for link in &links {
            symlink(scratch.path("install/serve"), scratch.path(link)).unwrap();
        }
        let shown = |read: &[&str]| scratch.files("install/serve", read, ServerWorkspace::None);
        assert!(shown(&links[1..]).is_ok());
        let refused = shown(&links);
        assert!(
            matches!(refused, Err(FileRulesError::TooManyPlaces { .. })),
            "{refused:?}"
        );
    }

    #[test]
    fn a_folder_that_git_passes_over_is_no_repository() {
        let scratch = Scratch::new("repository");
        let git = scratch.path("work/.git");
        let rules = FileRules {
            protected: vec![git.clone()],
            ..scratch.rules()
        };
        let is_refused = || refuse_without_repository(&rules).is_err();
        assert!(!is_refused());
        for (head, refused) in [
            ("0123456789abcdef0123456789abcdef01234567\n", false),
            ("0123456789abcdef0123456789abcdef0123456\n", true),
            ("not a commit, though of the same length.\n", true),
            ("ref: elsewhere\n", true),
            ("ref: refs/heads/main\n", false),
        ] {
            fs::write(git.join("HEAD"), head).unwrap();
            assert_eq!(is_refused(), refused, "{head}");
        }
        for folder in ["objects", "refs"] {
            fs::remove_dir(git.join(folder)).unwrap();
            assert!(is_refused(), "without {folder}");
            fs::create_dir(git.join(folder)).unwrap();
        }
        fs::remove_dir_all(&git).unwrap();
        assert!(is_refused(), "without any");
        fs::write(&git, "gitdir: /made-up\n").unwrap();
        assert!(!is_refused(), "a linked worktree");
        // What a running command's sandbox leaves at a missing path.
        fs::write(&git, "").unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(is_refused(), "an empty file that will go");
    }

    #[test]
    fn packages_a_virtual_environment_passes_over_are_hidden_from_it() {
        let scratch = Scratch::new("shared");
        let library = scratch.path("python/lib/python3.13");
        for folder in ["site-packages", "json"] {
            fs::create_dir_all(library.join(folder)).unwrap();
        }
        fs::create_dir_all(scratch.path("python/bin")).unwrap();
        fs::create_dir_all(scratch.path("own/bin")).unwrap();
        fs::write(library.join("os.py"), "").unwrap();
        fs::write(scratch.path("python/bin/python3.13"), "").unwrap();
        let settings = "home = elsewhere\ninclude-system-site-packages = false\n";
        fs::write(scratch.path("own/pyvenv.cfg"), settings).unwrap();
        let python = scratch.path("own/bin/python");
        symlink("../../python/bin/python3.13", python).unwrap();
        let shared = library.join("site-packages");
        let files = || scratch.files("own/bin/python", &[], ServerWorkspace::None);
        let found = files().unwrap();
        assert!(found.rules.readable.contains(&library));
        assert!(found.rules.hidden.contains(&shared));
        // Homebrew's leads out of the library, to a folder that nothing shows.
        fs::remove_dir(&shared).unwrap();
        symlink("../../../cache", &shared).unwrap();
        assert!(!files().unwrap().rules.hidden.contains(&shared));
    }

    #[test]
    fn a_program_of_the_system_needs_nothing_more_to_be_shown() {
        let scratch = Scratch::new("system");
        let install = ExtensionInstall::read(&["/bin/sh".to_owned()], &[], OsStr::new("")).unwrap();
        let files = extension_files(
            &scratch.rules(),
            &install,
            ServerWorkspace::None,
            &scratch.temp(),
        )
        .unwrap();
        assert_eq!(files.rules.readable, [] as [PathBuf; 0]);
        assert_eq!(files.links, BTreeMap::new());
    }

    #[test]
    fn a_system_folder_that_commands_may_write_is_refused() {
        let scratch = Scratch::new("system-writable");
        let rules = FileRules {
            writable: vec!["/usr".into()],
            ..scratch.rules()
        };
        let refused = scratch.files_under(&rules, "install/serve", &[], ServerWorkspace::None);
        assert!(
            matches!(refused, Err(FileRulesError::InsideWritable { .. })),
            "{refused:?}"
        );
        // One inside it only disappears from the program's view.
        let rules = FileRules {
            writable: vec!["/usr/lib/made-up".into()],
            ..scratch.rules()
        };
        let files = scratch
            .files_under(&rules, "install/serve", &[], ServerWorkspace::None)
            .unwrap();
        assert!(
            files
                .rules
                .hidden
                .contains(&PathBuf::from("/usr/lib/made-up"))
        );
    }
}
