//! The arguments that start bubblewrap with a session's file rules, for one command at a time.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::sandbox::file_rules::FileRules;

/// Where the halter binary is bound inside the sandbox. `/run` is an empty folder there, so the
/// binary is reachable even when it is installed under a hidden folder.
pub const ENTRY_INSIDE: &str = "/run/halter";

/// The user and group a command runs as when Halter runs as root. Any number but 0 works: what
/// matters is that the command is not root inside the sandbox.
const UNPRIVILEGED_ID: &str = "1000";

/// The flags every sandbox gets, whatever its rules.
///
/// Each command gets its own user, network, process and shared-memory namespaces. It runs in a
/// new terminal session, so it cannot reach the terminal Halter runs in. bubblewrap ends when
/// the thread that started it ends, and a command cannot make a user namespace of its own.
const ISOLATION: [&str; 8] = [
    "--unshare-user",
    "--unshare-net",
    "--unshare-pid",
    "--unshare-ipc",
    "--new-session",
    "--die-with-parent",
    "--disable-userns",
    "--cap-drop",
];

/// One mount in the sandbox's view of the files.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mount {
    /// A folder the command may write.
    Writable(PathBuf),
    /// A folder or file the command may only read, bound over whatever hides it.
    Readable(PathBuf),
    /// A folder bound onto itself so that it cannot be renamed or replaced, writable as before.
    Pinned(PathBuf),
    /// A path that exists and stays read-only.
    Protected(PathBuf),
    /// A protected path that does not exist yet. An empty read-only file is bound there, so
    /// nothing can be made at that name.
    Blocked(PathBuf),
    /// A folder shown as an empty, read-only folder. A mount may lie inside it, such as the
    /// session's saved outputs inside Halter's home.
    HiddenFolder(PathBuf),
    /// A file shown as an empty file.
    HiddenFile(PathBuf),
}

impl Mount {
    fn path(&self) -> &Path {
        match self {
            Mount::Writable(path)
            | Mount::Readable(path)
            | Mount::Pinned(path)
            | Mount::Protected(path)
            | Mount::Blocked(path)
            | Mount::HiddenFolder(path)
            | Mount::HiddenFile(path) => path,
        }
    }

    fn arguments(&self) -> Vec<OsString> {
        let path = self.path().as_os_str();
        let pair = |flag: &str, source: &std::ffi::OsStr| -> Vec<OsString> {
            vec![flag.into(), source.to_owned(), path.to_owned()]
        };
        match self {
            Mount::Writable(_) | Mount::Pinned(_) => pair("--bind", path),
            // The session's outputs folder is made with the first long output, so until then
            // there is nothing to show.
            Mount::Readable(_) => pair("--ro-bind-try", path),
            Mount::Protected(_) => pair("--ro-bind", path),
            Mount::Blocked(_) | Mount::HiddenFile(_) => pair("--ro-bind", "/dev/null".as_ref()),
            // Made read-only only once every mount is in place, since a mount inside it needs
            // a folder made in it first.
            Mount::HiddenFolder(_) => vec!["--tmpfs".into(), path.to_owned()],
        }
    }
}

/// How to start bubblewrap for a session.
///
/// bubblewrap makes an empty file on the real disk where it binds over a path that does not
/// exist. A blocked protected path leaves such a file in the workspace, so the shell removes
/// the ones still empty after each command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bubblewrap {
    program: PathBuf,
    entry: PathBuf,
    layout: Vec<OsString>,
    leftovers: Vec<PathBuf>,
}

impl Bubblewrap {
    /// The sandbox for `rules`, started by the bubblewrap at `program`, running the halter
    /// binary at `entry` inside.
    ///
    /// Paths are looked at once, now: a hidden path that does not exist is skipped, and a
    /// protected path that does not exist is blocked at its first missing part.
    pub fn new(program: PathBuf, entry: PathBuf, rules: &FileRules) -> Bubblewrap {
        let mounts = mounts(rules);
        let leftovers = mounts
            .iter()
            .filter_map(|mount| match mount {
                Mount::Blocked(path) => Some(path.clone()),
                _ => None,
            })
            .collect();
        Bubblewrap {
            program,
            entry,
            layout: layout(rules, &mounts, nix::unistd::geteuid().is_root()),
            leftovers,
        }
    }

    /// The bubblewrap program.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Every argument before the command: the isolation flags, the mounts and the binary that
    /// runs inside.
    pub fn arguments(&self, grace_ms: u128) -> Vec<OsString> {
        let mut arguments = self.layout.clone();
        arguments.push("--ro-bind".into());
        arguments.push(self.entry.clone().into_os_string());
        arguments.push(ENTRY_INSIDE.into());
        arguments.push("--".into());
        arguments.push(ENTRY_INSIDE.into());
        arguments.push("sandbox-entry".into());
        arguments.push(format!("--grace-ms={grace_ms}").into());
        arguments.push("--".into());
        arguments
    }

    /// Removes the empty files bubblewrap left where it blocked a missing protected path.
    ///
    /// A file is removed only while it is still empty, read-only and a plain file, so a file a
    /// person made at that path since is kept.
    pub fn remove_leftovers(&self) {
        for path in &self.leftovers {
            remove_if_left_over(path);
        }
    }
}

fn remove_if_left_over(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return;
    };
    let read_only = metadata.permissions().mode() & 0o777 == 0o444;
    if metadata.file_type().is_file() && metadata.size() == 0 && read_only {
        // A file that cannot be removed stays as bubblewrap left it; the next command blocks the
        // same path again.
        let _ = fs::remove_file(path);
    }
}

/// Every flag before the binary that runs inside, in the order bubblewrap needs them.
fn layout(rules: &FileRules, mounts: &[Mount], as_root: bool) -> Vec<OsString> {
    let mut layout: Vec<OsString> = ISOLATION.iter().map(OsString::from).collect();
    layout.push("ALL".into());
    if as_root {
        for flag in ["--uid", "--gid"] {
            layout.push(flag.into());
            layout.push(UNPRIVILEGED_ID.into());
        }
    }
    for argument in ["--ro-bind", "/", "/", "--proc", "/proc", "--dev", "/dev"] {
        layout.push(argument.into());
    }
    // Where the Docker socket, the session bus and the SSH agent live on a normal machine.
    layout.extend(["--tmpfs".into(), "/run".into()]);
    layout.extend([
        "--bind".into(),
        rules.temp.clone().into_os_string(),
        "/tmp".into(),
    ]);
    for mount in mounts {
        layout.extend(mount.arguments());
    }
    for mount in mounts {
        if let Mount::HiddenFolder(path) = mount {
            layout.extend(["--remount-ro".into(), path.clone().into_os_string()]);
        }
    }
    layout.push("--chdir".into());
    layout.push(rules.workspace.clone().into_os_string());
    layout
}

/// The mounts for `rules`, parents before children, so that a mount inside another lands on
/// top of it.
fn mounts(rules: &FileRules) -> Vec<Mount> {
    let mut mounts = Vec::new();
    for path in &rules.hidden {
        match fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => mounts.push(Mount::HiddenFolder(path.clone())),
            Ok(_) => mounts.push(Mount::HiddenFile(path.clone())),
            Err(_) => {}
        }
    }
    mounts.push(Mount::Writable(rules.workspace.clone()));
    mounts.push(Mount::Writable(rules.temp.clone()));
    mounts.extend(rules.writable.iter().cloned().map(Mount::Writable));
    mounts.extend(rules.readable.iter().cloned().map(Mount::Readable));
    for path in &rules.protected {
        mounts.extend(protected_mounts(rules, path));
    }
    // Sorting by the number of parts puts a parent first, and keeps the order above between
    // paths of the same depth. The same folder may come twice, such as a pin shared by two
    // protected paths; binding it twice does no harm.
    mounts.sort_by_key(|mount| mount.path().components().count());
    mounts.dedup();
    mounts
}

/// The mounts that keep one protected path read-only: every folder on the way is pinned, and
/// the path itself is bound read-only, or blocked at its first missing part.
fn protected_mounts(rules: &FileRules, path: &Path) -> Vec<Mount> {
    let mut mounts = Vec::new();
    for folder in rules.folders_between(path) {
        if fs::symlink_metadata(&folder).is_err() {
            mounts.push(Mount::Blocked(folder));
            return mounts;
        }
        mounts.push(Mount::Pinned(folder));
    }
    if fs::symlink_metadata(path).is_ok() {
        mounts.push(Mount::Protected(path.to_owned()));
    } else {
        mounts.push(Mount::Blocked(path.to_owned()));
    }
    mounts
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir()
                .join(format!("halter-bubblewrap-{}-{name}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn rules(workspace: &Path) -> FileRules {
        FileRules {
            workspace: workspace.to_owned(),
            temp: workspace.join("tmp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
        }
    }

    #[test]
    fn a_protected_path_pins_each_folder_on_the_way() {
        let scratch = Scratch::new("pins");
        fs::create_dir_all(scratch.0.join(".git/hooks")).unwrap();
        let mut rules = rules(&scratch.0);
        rules.protected = vec![scratch.0.join(".git/hooks")];
        let mounts = mounts(&rules);
        assert!(mounts.contains(&Mount::Pinned(scratch.0.join(".git"))));
        assert!(mounts.contains(&Mount::Protected(scratch.0.join(".git/hooks"))));
    }

    #[test]
    fn a_missing_protected_path_is_blocked_at_its_first_missing_part() {
        let scratch = Scratch::new("blocked");
        let mut rules = rules(&scratch.0);
        rules.protected = vec![scratch.0.join(".git/hooks"), scratch.0.join(".git/config")];
        let mounts = mounts(&rules);
        let blocked: Vec<_> = mounts
            .iter()
            .filter(|mount| matches!(mount, Mount::Blocked(_)))
            .collect();
        assert_eq!(blocked, [&Mount::Blocked(scratch.0.join(".git"))]);
    }

    #[test]
    fn a_hidden_path_that_does_not_exist_is_skipped() {
        let scratch = Scratch::new("hidden");
        fs::create_dir_all(scratch.0.join("keys")).unwrap();
        fs::write(scratch.0.join("token"), "made-up").unwrap();
        let mut rules = rules(&scratch.0);
        rules.hidden = vec![
            scratch.0.join("keys"),
            scratch.0.join("token"),
            scratch.0.join("missing"),
        ];
        let mounts = mounts(&rules);
        assert!(mounts.contains(&Mount::HiddenFolder(scratch.0.join("keys"))));
        assert!(mounts.contains(&Mount::HiddenFile(scratch.0.join("token"))));
        assert!(!mounts.iter().any(|mount| mount.path().ends_with("missing")));
    }

    #[test]
    fn a_mount_inside_another_comes_after_it() {
        let scratch = Scratch::new("order");
        let home = scratch.0.join("home");
        fs::create_dir_all(home.join("cache")).unwrap();
        let mut rules = rules(&scratch.0.join("work"));
        rules.writable = vec![home.join("cache")];
        rules.hidden = vec![home.clone()];
        let mounts = mounts(&rules);
        let position = |wanted: &Mount| mounts.iter().position(|mount| mount == wanted).unwrap();
        assert!(
            position(&Mount::HiddenFolder(home.clone()))
                < position(&Mount::Writable(home.join("cache")))
        );
    }

    #[test]
    fn as_root_the_command_runs_as_another_user() {
        let rules = rules(Path::new("/work"));
        let as_root = layout(&rules, &[], true);
        let as_user = layout(&rules, &[], false);
        assert!(
            as_root
                .windows(2)
                .any(|pair| pair == ["--uid", UNPRIVILEGED_ID])
        );
        assert!(!as_user.iter().any(|argument| argument == "--uid"));
        assert!(as_user.windows(2).any(|pair| pair == ["--cap-drop", "ALL"]));
    }

    #[test]
    fn only_an_empty_read_only_file_is_taken_for_a_leftover() {
        let scratch = Scratch::new("leftover");
        let left = scratch.0.join("left");
        let kept = scratch.0.join("kept");
        for path in [&left, &kept] {
            fs::write(path, "").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o444)).unwrap();
        }
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o644)).unwrap();
        remove_if_left_over(&left);
        remove_if_left_over(&kept);
        assert!(!left.exists());
        assert!(kept.exists());
    }
}
