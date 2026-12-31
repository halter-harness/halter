//! The arguments that start bubblewrap with a session's file rules, for one command at a time.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};

use crate::sandbox::bare_repository::refuse_bare_repository;
use crate::sandbox::closed_paths::{ClosedPaths, is_missing};
use crate::sandbox::entry_status::{STATUS_FD_FLAG, STOP_FD_FLAG};
use crate::sandbox::extension_files::{ExtensionFiles, system_folders};
use crate::sandbox::file_rules::{
    FileRules, GIT_COMMON_FOLDER_FILE, GIT_WORKTREE_SETTINGS, WorkspaceAccess,
};
use crate::sandbox::home_folder::{HomeFolder, without_hidden};
use crate::sandbox::pause_pipes::PauseNumbers;
use crate::sandbox::stand_in::{
    HeldStandIns, STAND_IN_FOLDERS, StandInLock, is_left_stand_in, make_stand_in,
    make_stand_in_folder, open_parent_to_owner, remove_stand_in,
};
use crate::tool::edit_step::EDIT_MODE;

/// Where the halter binary is bound inside the sandbox. `/run` is an empty folder there, so the
/// binary is reachable even when it is installed under a hidden folder.
pub const ENTRY_INSIDE: &str = "/run/halter";

/// The file numbers of the pipes bubblewrap and the halter binary inside are given, as Halter
/// has them, since the started program keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassedPipes {
    /// Where the halter binary inside writes how bash ended.
    pub status: RawFd,
    /// What Halter closes to ask for a stop.
    pub stop: RawFd,
    /// Where bubblewrap writes, as JSON, the process id of its first process inside the
    /// sandbox. Halter waits for that process to end, since everything else inside ends before
    /// it does.
    pub info: RawFd,
    /// Over which Halter has everything inside paused, for a sandbox that may be.
    pub pause: Option<PauseNumbers>,
    /// Whether standard input holds the listeners for ports that the command is to serve.
    pub serves_ports: bool,
}

/// The halter binary's hidden mode that starts an extension's program inside a sandbox.
pub const PROGRAM_MODE: &str = "program-entry";

/// Where the proxy's Unix socket is bound inside the sandbox.
pub const PROXY_SOCKET_INSIDE: &str = "/run/halter-proxy";

/// Where the folder with the sockets of the ports that background jobs serve is bound inside the
/// sandbox. Each socket is named after its port.
pub const PORTS_INSIDE: &str = "/run/halter-ports";

/// The flag that has the halter binary inside listen on those ports.
const JOB_PORTS_FLAG: &str = "--job-ports";

/// The flag that tells it that its standard input holds the listeners for the job it runs.
const SERVES_PORTS_FLAG: &str = "--serves-ports";

/// The loopback port inside the sandbox that leads to the proxy. Each sandbox has a network of
/// its own, so the same port serves every command.
pub const BRIDGE_PORT: u16 = 3128;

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
    /// A protected path that does not exist and where even an empty file would change what
    /// Git does. Nothing is bound there; whatever a command makes is removed when it ends,
    /// with every process that could still use it already gone.
    Undone(PathBuf),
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
            | Mount::Undone(path)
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
            Mount::Undone(_) => Vec::new(),
        }
    }
}

/// What a sandbox shows of the machine where no rule says otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
enum View {
    /// Every file, to read only.
    WholeMachine,
    /// The system's own folders, to read only, and these links, each with the path it leads to.
    /// Nothing else is there.
    SystemFolders { links: BTreeMap<PathBuf, PathBuf> },
}

/// How to start bubblewrap for a session.
///
/// bubblewrap makes an empty file on the real disk where it binds over a path that does not
/// exist. A blocked protected path leaves such a file in the workspace, so the shell removes
/// the ones still empty after each command, unless another session's sandbox is using them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bubblewrap {
    program: PathBuf,
    entry: PathBuf,
    // Boxed, since a Seatbelt profile is far smaller where one of the two is held.
    rules: Box<FileRules>,
    view: View,
    /// The user's home folder, when it is put together without its hidden files.
    home: Option<PathBuf>,
    as_root: bool,
    proxy_socket: Option<PathBuf>,
    /// The protected paths whose place something else may take while the sandbox runs.
    may_be_replaced: Vec<PathBuf>,
    /// The folder with the sockets of the ports that jobs serve, for a command that may reach them.
    job_ports: Option<PathBuf>,
    stand_in_lock: Option<StandInLock>,
}

/// The arguments for one command's sandbox, and the empty files its blocked paths will leave.
#[derive(Debug)]
pub struct BubblewrapStart {
    arguments: Vec<OsString>,
    /// None when the sandbox shares its workspace with no other session.
    held: Option<HeldStandIns>,
    leftovers: Vec<PathBuf>,
    undone: Vec<PathBuf>,
    closed: ClosedPaths,
}

impl Bubblewrap {
    /// The sandbox for `rules`, started by the bubblewrap at `program`, running the halter
    /// binary at `entry` inside.
    pub fn new(program: PathBuf, entry: PathBuf, rules: &FileRules) -> Bubblewrap {
        Bubblewrap {
            program,
            entry,
            rules: Box::new(rules.clone()),
            view: View::WholeMachine,
            home: None,
            as_root: nix::unistd::geteuid().is_root(),
            proxy_socket: None,
            may_be_replaced: Vec::new(),
            job_ports: None,
            stand_in_lock: None,
        }
    }

    /// The same sandbox for a workspace where other sessions may run commands too, which `lock`
    /// keeps from removing each other's empty files.
    #[must_use]
    pub fn sharing_the_workspace(mut self, lock: StandInLock) -> Bubblewrap {
        self.stand_in_lock = Some(lock);
        self
    }

    /// The same sandbox with the proxy's Unix socket at `socket` bound inside, and a bridge
    /// from [`BRIDGE_PORT`] on the sandbox's loopback address to it.
    #[must_use]
    pub fn through_proxy(mut self, socket: PathBuf) -> Bubblewrap {
        self.proxy_socket = Some(socket);
        self
    }

    /// The same sandbox, in which a command also reaches the ports that background jobs serve, now and
    /// later. Their sockets are in the folder `sockets` while they answer.
    #[must_use]
    pub(crate) fn reaching_job_ports(mut self, sockets: PathBuf) -> Bubblewrap {
        self.job_ports = Some(sockets);
        self
    }

    /// The same bubblewrap and halter binary under `rules`, with no way out to a proxy.
    #[must_use]
    pub fn under(&self, rules: &FileRules) -> Bubblewrap {
        Bubblewrap::new(self.program.clone(), self.entry.clone(), rules)
    }

    /// The same bubblewrap and halter binary for the program of an extension, which sees `files`
    /// and the system's own folders, and nothing else of the machine. It has no way out to a
    /// proxy.
    #[must_use]
    pub(crate) fn for_extension(&self, files: &ExtensionFiles) -> Bubblewrap {
        let mut bubblewrap = self.under(&files.rules);
        bubblewrap.view = View::SystemFolders {
            links: files.links.clone(),
        };
        // While the lock is held, the empty files that commands leave stay. A program runs for
        // long, so it holds the lock only when it has paths of its own to block.
        if !files.rules.protected.is_empty() {
            bubblewrap.stand_in_lock.clone_from(&self.stand_in_lock);
        }
        bubblewrap
    }

    /// The same sandbox for a command that runs for hours beside other work, with a way out through
    /// the proxy's socket at `socket`.
    ///
    /// A program outside can save a file as a new one meanwhile, and a mount closes only the old
    /// one. So all of `.git` is read-only, and the hidden files in the user's `home` folder are
    /// missing, also those that are made later. Where [`without_hidden`] gives no such folder they
    /// are closed as they are for a command. `BubblewrapStart::first_opened` tells of every path
    /// that is still closed by a mount, apart from the `repositories`, folders that it can't write
    /// either.
    #[must_use]
    pub(crate) fn for_job(
        &self,
        home: PathBuf,
        socket: PathBuf,
        repositories: &[PathBuf],
    ) -> Bubblewrap {
        let mut bubblewrap = self.clone();
        bubblewrap.rules = Box::new(self.rules.for_job().also_protecting(repositories));
        bubblewrap.may_be_replaced = repositories.into();
        bubblewrap.home = Some(home);
        bubblewrap.proxy_socket = Some(socket);
        bubblewrap
    }

    /// The same sandbox for the commands of a helper of the session, which keep `rules`, with a way
    /// out through the proxy's socket at `socket`.
    #[must_use]
    pub(crate) fn for_helper(&self, rules: FileRules, socket: PathBuf) -> Bubblewrap {
        let mut bubblewrap = self.keeping(rules);
        bubblewrap.proxy_socket = Some(socket);
        bubblewrap
    }

    /// The same sandbox for commands that keep `rules` from now on.
    #[must_use]
    pub(crate) fn keeping(&self, rules: FileRules) -> Bubblewrap {
        let mut bubblewrap = self.clone();
        bubblewrap.rules = Box::new(rules);
        bubblewrap
    }

    /// The rules its sandboxes keep.
    pub(crate) fn rules(&self) -> &FileRules {
        &self.rules
    }

    /// The bubblewrap program.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Every argument before the command: the isolation flags, the mounts and the binary that
    /// runs inside.
    ///
    /// Paths are looked at now, for this command: a hidden path that does not exist is
    /// skipped, and a protected path that does not exist is blocked at its first missing part.
    ///
    /// Fails, saying why, when the workspace's `.git` folder holds a `commondir` file. Git
    /// never makes one there, and it would point Git outside the sandbox at another folder's
    /// settings and hooks, so it is left for the user to look at and remove. Fails in the same
    /// way while the workspace looks like a bare Git repository. Fails too when a writable folder
    /// or the workspace now leads somewhere else, when a command closed a folder above a hidden
    /// path, and when the lock that other sessions in the workspace look at cannot be taken.
    ///
    /// bubblewrap and the halter binary inside are told the numbers of the `pipes`.
    pub fn start(&self, grace_ms: u128, pipes: PassedPipes) -> Result<BubblewrapStart, String> {
        self.refuse_planted_repository()?;
        let mut start = self.start_with_rules()?;
        start.arguments.push("--info-fd".into());
        start.arguments.push(pipes.info.to_string().into());
        self.push_proxy_socket(&mut start);
        if let Some(sockets) = &self.job_ports {
            // When the folder could not be made, no job can serve a port.
            start.arguments.push("--ro-bind-try".into());
            start.arguments.push(sockets.clone().into_os_string());
            start.arguments.push(PORTS_INSIDE.into());
        }
        start.push_entry(&self.entry);
        start.arguments.push("sandbox-entry".into());
        start
            .arguments
            .push(format!("--grace-ms={grace_ms}").into());
        start
            .arguments
            .push(format!("{STATUS_FD_FLAG}={}", pipes.status).into());
        start
            .arguments
            .push(format!("{STOP_FD_FLAG}={}", pipes.stop).into());
        if let Some(pause) = pipes.pause {
            start.arguments.extend(pause.arguments());
        }
        if pipes.serves_ports {
            start.arguments.push(SERVES_PORTS_FLAG.into());
        }
        if self.job_ports.is_some() {
            start.arguments.push(JOB_PORTS_FLAG.into());
        }
        self.push_bridge(&mut start);
        start.arguments.push("--".into());
        Ok(start)
    }

    /// Every argument before a program that is started without a shell, with bubblewrap's own
    /// standard input, output and error output. bubblewrap is told `info`, the number of the pipe
    /// where it names its first process inside. Fails as `start` does.
    pub(crate) fn start_program(
        &self,
        info: RawFd,
        status: Option<RawFd>,
    ) -> Result<BubblewrapStart, String> {
        self.refuse_planted_repository()?;
        let mut start = self.start_with_rules()?;
        start.arguments.push("--info-fd".into());
        start.arguments.push(info.to_string().into());
        self.push_proxy_socket(&mut start);
        start.push_entry(&self.entry);
        start.arguments.push(PROGRAM_MODE.into());
        self.push_bridge(&mut start);
        if let Some(status) = status {
            start
                .arguments
                .push(format!("{STATUS_FD_FLAG}={status}").into());
        }
        start.arguments.push("--".into());
        Ok(start)
    }

    /// Binds the proxy's socket inside, when there is one.
    fn push_proxy_socket(&self, start: &mut BubblewrapStart) {
        if let Some(socket) = &self.proxy_socket {
            // A read-only socket can still be connected to, and a command cannot change its
            // mode, which keeps other users out.
            start.arguments.push("--ro-bind".into());
            start.arguments.push(socket.clone().into_os_string());
            start.arguments.push(PROXY_SOCKET_INSIDE.into());
        }
    }

    /// Tells the halter binary inside to lead a port to the proxy's socket, when there is one.
    fn push_bridge(&self, start: &mut BubblewrapStart) {
        if self.proxy_socket.is_some() {
            start
                .arguments
                .push(format!("--bridge-port={BRIDGE_PORT}").into());
        }
    }

    /// Every argument for a sandbox that makes one edit: as for a command, but running the
    /// halter binary's edit mode. Fails as `start` does.
    pub fn start_edit(&self) -> Result<BubblewrapStart, String> {
        self.refuse_planted_repository()?;
        self.start_mode(EDIT_MODE)
    }

    /// Every argument for a sandbox that runs `mode`, one of the halter binary's hidden modes
    /// that read their requests on standard input, under the same file rules as a command.
    ///
    /// Unlike `start` it does not look for a planted repository, so it is for a mode that
    /// starts no Git there. That lets a restore remove such a repository. It fails for every
    /// other reason `start` does.
    pub fn start_mode(&self, mode: &str) -> Result<BubblewrapStart, String> {
        let mut start = self.start_with_rules()?;
        start.push_entry(&self.entry);
        start.arguments.push(mode.into());
        Ok(start)
    }

    /// Fails while Git in the workspace could use settings and hooks a command made.
    fn refuse_planted_repository(&self) -> Result<(), String> {
        let pointer = self.rules.workspace.join(GIT_COMMON_FOLDER_FILE);
        if fs::symlink_metadata(&pointer).is_ok() {
            return Err(format!(
                "{} exists: a command may have made it to point Git at settings and hooks of its \
                 own, so no command runs until it is looked at and removed",
                pointer.display()
            ));
        }
        refuse_bare_repository(&self.rules.workspace)
    }

    /// Fails while a folder commands may use, or one on the way to a protected or hidden path, leads
    /// somewhere else than at the session's start or can't be looked at. bubblewrap follows links
    /// for every command anew, and a session in a folder above can have put a link on the way.
    ///
    /// A session that does so between this look and bubblewrap's is not caught.
    fn refuse_moved_folders(&self) -> Result<(), String> {
        let rules = &self.rules;
        let writable = rules.all_writable().map(Path::to_owned);
        // A protected path itself too: bubblewrap would show the file that a link there leads to.
        let protected = rules.protected.iter().cloned().chain(
            rules
                .protected
                .iter()
                .flat_map(|path| rules.folders_between(path)),
        );
        let above_hidden = rules
            .hidden
            .iter()
            .flat_map(|path| path.ancestors().skip(1))
            .filter(|folder| can_have_changed(rules, folder))
            .map(Path::to_owned);
        let mut folders: Vec<PathBuf> = writable
            .chain([rules.workspace.clone()])
            .chain(rules.readable.iter().cloned())
            .chain(protected)
            .chain(above_hidden)
            .collect();
        // Parents first, so that the link itself is named and not a folder below it.
        folders.sort();
        folders.dedup();
        for folder in folders {
            match folder.canonicalize() {
                Ok(real) if real == folder => {}
                Ok(real) => {
                    return Err(format!(
                        "{} now leads to {}: a command may have put a link there, so no command \
                         runs until the folder is back in its place",
                        folder.display(),
                        real.display()
                    ));
                }
                // bubblewrap itself says so when one it needs is missing.
                Err(error) if is_missing(&error) => {}
                // bubblewrap can get past a folder that nobody may search, as root in there.
                Err(error) => {
                    return Err(format!("{} cannot be looked at: {error}", folder.display()));
                }
            }
        }
        Ok(())
    }

    /// Fails while a hidden path can't be looked at because a command may have closed a folder
    /// above it. Such a path looks as if it were missing, so nothing would hide it, and the next
    /// command could open the folder again. bubblewrap can't be told to hide it all the same.
    fn refuse_closed_folders(&self) -> Result<(), String> {
        for path in &self.rules.hidden {
            let Err(error) = fs::metadata(path) else {
                continue;
            };
            let in_reach = path
                .ancestors()
                .skip(1)
                .any(|folder| can_have_changed(&self.rules, folder));
            if !is_missing(&error) && in_reach {
                return Err(format!(
                    "the hidden path {} cannot be looked at: {error}. A command may have closed a \
                     folder above it, so no command runs until that folder can be opened again",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    /// The isolation flags and the mounts, with what the blocked paths will leave.
    fn start_with_rules(&self) -> Result<BubblewrapStart, String> {
        self.refuse_moved_folders()?;
        self.refuse_closed_folders()?;
        let cannot_lock =
            |error: io::Error| format!("the lock on the workspace cannot be taken: {error}");
        let held = self
            .stand_in_lock
            .as_ref()
            .map(StandInLock::hold)
            .transpose()
            .map_err(cannot_lock)?;
        let home = self
            .home
            .as_ref()
            .and_then(|home| without_hidden(home, &self.rules))
            .unwrap_or_default();
        let git = self.rules.workspace.join(".git");
        let made_folders: Vec<PathBuf> = STAND_IN_FOLDERS
            .iter()
            .map(|name| self.rules.workspace.join(name))
            .filter(|folder| self.rules.protected.contains(folder) && !folder.exists())
            .collect();
        let settings = self.rules.workspace.join(GIT_WORKTREE_SETTINGS);
        let closes_settings = self.rules.protected.contains(&settings);
        let is_missing = fs::symlink_metadata(&settings).is_err();
        let made_settings = (closes_settings && is_missing && git.is_dir()).then_some(settings);
        let made: Vec<PathBuf> = made_folders.iter().chain(&made_settings).cloned().collect();
        let held = match held {
            Some(held) => Some(held.list(&made).map_err(cannot_lock)?),
            None => None,
        };
        if let Err(why) = make_all(&made_folders, made_settings.as_deref()) {
            remove_stand_ins(held, &made);
            return Err(why);
        }
        let mut mounts = mounts(&self.rules);
        mounts.retain(|mount| !home.left_out.iter().any(|path| path == mount.path()));
        let still_there: Vec<PathBuf> = self
            .rules
            .hidden
            .iter()
            .filter(|path| !home.left_out.contains(path))
            .cloned()
            .collect();
        let leftovers: Vec<PathBuf> = mounts
            .iter()
            .filter_map(|mount| match mount {
                Mount::Blocked(path) => Some(path.clone()),
                _ => None,
            })
            .chain(made)
            .collect();
        let undone = mounts
            .iter()
            .filter_map(|mount| match mount {
                // One that is there now was not made in this sandbox.
                Mount::Undone(path) if fs::symlink_metadata(path).is_err() => Some(path.clone()),
                _ => None,
            })
            .collect();
        let held = match held {
            Some(held) => Some(held.list(&leftovers).map_err(cannot_lock)?),
            None => None,
        };
        let arguments = layout(&self.rules, &self.view, &home, &mounts, self.as_root);
        mounts.retain(|mount| !self.may_be_replaced.iter().any(|path| path == mount.path()));
        Ok(BubblewrapStart {
            arguments,
            held,
            leftovers,
            undone,
            closed: closed_paths(&mounts, &still_there),
        })
    }
}

/// The paths that `mounts` close, the links in `hidden` that lead to one of them, and those in
/// `hidden` that are missing, which no mount can hide.
fn closed_paths(mounts: &[Mount], hidden: &[PathBuf]) -> ClosedPaths {
    let mut closed = ClosedPaths::default();
    for mount in mounts {
        match mount {
            Mount::Blocked(path) => closed.add_stand_in(path.clone()),
            Mount::Protected(path)
            | Mount::Undone(path)
            | Mount::HiddenFolder(path)
            | Mount::HiddenFile(path) => closed.add(path.clone()),
            Mount::Writable(_) | Mount::Readable(_) | Mount::Pinned(_) => {}
        }
    }
    let is_mounted = |path: &Path| mounts.iter().any(|mount| mount.path() == path);
    for path in hidden.iter().filter(|path| !is_mounted(path)) {
        if leads_to_another(path, is_mounted) {
            closed.add(path.clone());
        } else {
            // One that is there by now was made after the mounts were chosen, and is open.
            closed.add_missing(path.clone());
        }
    }
    closed
}

impl BubblewrapStart {
    /// Binds the halter binary at `entry` inside and ends bubblewrap's own arguments with it.
    fn push_entry(&mut self, entry: &Path) {
        self.arguments.push("--ro-bind".into());
        self.arguments.push(entry.as_os_str().to_owned());
        self.arguments.push(ENTRY_INSIDE.into());
        self.arguments.push("--".into());
        self.arguments.push(ENTRY_INSIDE.into());
    }

    /// The arguments, up to the command.
    pub fn arguments(&self) -> &[OsString] {
        &self.arguments
    }

    /// The first hidden or protected path that the running sandbox may no longer close, because
    /// something else is there now than when it started. Call it once the sandbox is up.
    pub(crate) fn first_opened(&self) -> Option<&Path> {
        self.closed.first_opened()
    }

    /// Puts the protected paths back as they were before the command: removes the empty files
    /// bubblewrap left where it blocked a missing path, and whatever the command made where
    /// nothing may be made. Call it once the command and everything it started have ended.
    ///
    /// A blocked path's file is removed only while it still looks as bubblewrap left it, so a
    /// file a person made at that path since is kept. While another session's sandbox in the
    /// workspace may need it, it stays, and the last of them to end removes it. Something the
    /// command made that cannot be removed stays, and the next start refuses to run while it is
    /// there.
    ///
    /// Returns whether the command had made anything where nothing may be made.
    pub fn restore_protected(self) -> bool {
        remove_stand_ins(self.held, &self.leftovers);
        let mut made = false;
        for path in &self.undone {
            open_parent_to_owner(path);
            made |= remove_made(path);
        }
        made
    }
}

/// Makes an empty folder at each of `folders` and an empty file at `settings`, or says what can't be
/// made and why.
fn make_all(folders: &[PathBuf], settings: Option<&Path>) -> Result<(), String> {
    let cannot_make =
        |path: &Path, error: io::Error| format!("{} cannot be made: {error}", path.display());
    for folder in folders {
        make_stand_in_folder(folder).map_err(|error| cannot_make(folder, error))?;
    }
    settings.map_or(Ok(()), |settings| {
        make_stand_in(settings).map_err(|error| cannot_make(settings, error))
    })
}

/// Removes the stand-ins at `listed` and lets the lock go that is `held` for them. With a lock, the last
/// sandbox in the workspace to end removes them.
fn remove_stand_ins(held: Option<HeldStandIns>, listed: &[PathBuf]) {
    match held {
        Some(held) => held.remove(),
        None => listed.iter().for_each(|path| remove_stand_in(path)),
    }
}

/// Removes whatever is at `path`, and says whether anything was there. A link is removed
/// itself, never what it points at.
fn remove_made(path: &Path) -> bool {
    // A failure leaves the path for the next start to refuse.
    let _ = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => return false,
    };
    true
}

/// The flags that every sandbox gets. `as_root` says whether Halter runs as root.
pub(super) fn isolation(as_root: bool) -> Vec<OsString> {
    let mut flags: Vec<OsString> = ISOLATION.iter().map(OsString::from).collect();
    flags.push("ALL".into());
    if as_root {
        for flag in ["--uid", "--gid"] {
            flags.push(flag.into());
            flags.push(UNPRIVILEGED_ID.into());
        }
    }
    flags
}

/// Every flag before the binary that runs inside, in the order bubblewrap needs them.
fn layout(
    rules: &FileRules,
    view: &View,
    home: &HomeFolder,
    mounts: &[Mount],
    as_root: bool,
) -> Vec<OsString> {
    let mut layout = isolation(as_root);
    match view {
        View::WholeMachine => layout.extend(["--ro-bind", "/", "/"].map(OsString::from)),
        View::SystemFolders { .. } => layout.extend(system_folders().flat_map(shown_folder)),
    }
    layout.extend(["--proc", "/proc", "--dev", "/dev"].map(OsString::from));
    // Where the Docker socket, the session bus and the SSH agent live on a normal machine.
    layout.extend(["--tmpfs".into(), "/run".into()]);
    layout.extend([
        "--bind".into(),
        rules.temp.clone().into_os_string(),
        "/tmp".into(),
    ]);
    layout.extend(home.arguments.iter().cloned());
    for mount in mounts {
        layout.extend(mount.arguments());
    }
    if let View::SystemFolders { links } = view {
        for (link, target) in links {
            layout.extend(["--symlink".into(), target.into(), link.into()]);
        }
        // Nothing can be left at the top, where it would look like a file of the machine.
        layout.extend(["--remount-ro".into(), "/".into()]);
    }
    let hidden_folders = mounts.iter().filter_map(|mount| match mount {
        Mount::HiddenFolder(path) => Some(path),
        _ => None,
    });
    for path in home.made.iter().chain(hidden_folders) {
        layout.extend(["--remount-ro".into(), path.clone().into_os_string()]);
    }
    layout.push("--chdir".into());
    layout.push(match view {
        View::WholeMachine => rules.workspace.clone().into_os_string(),
        // Python and others load code from the folder they start in, and commands may write the
        // workspace.
        View::SystemFolders { .. } => rules.temp.clone().into_os_string(),
    });
    layout
}

/// The arguments that show the system's `folder`. On many systems `/bin` is a link into `/usr`,
/// and stays one.
pub(super) fn shown_folder(folder: &Path) -> [OsString; 3] {
    match fs::read_link(folder) {
        Ok(target) => ["--symlink".into(), target.into(), folder.into()],
        Err(_) => ["--ro-bind".into(), folder.into(), folder.into()],
    }
}

/// The mounts for `rules`, parents before children, so that a mount inside another lands on
/// top of it.
fn mounts(rules: &FileRules) -> Vec<Mount> {
    let mut mounts = Vec::new();
    mounts.push(match rules.workspace_access {
        WorkspaceAccess::Writable => Mount::Writable(rules.workspace.clone()),
        WorkspaceAccess::ReadOnly => Mount::Readable(rules.workspace.clone()),
    });
    mounts.push(Mount::Writable(rules.temp.clone()));
    let writable = rules.writable.iter().chain(&rules.pages);
    mounts.extend(writable.cloned().map(Mount::Writable));
    mounts.extend(rules.readable.iter().cloned().map(Mount::Readable));
    for path in &rules.protected {
        // Binding a path in a hidden folder would show it again.
        if !is_hidden(rules, path) {
            mounts.extend(protected_mounts(rules, path));
        }
    }
    for path in rules
        .hidden
        .iter()
        .map(PathBuf::as_path)
        .chain(rules.all_writable())
        .chain([rules.workspace.as_path()])
    {
        mounts.extend(pins_above(rules, path));
    }
    // After the others, so that a path under two rules is hidden.
    for path in &rules.hidden {
        // bubblewrap can't mount on an absolute link, and what it leads to is closed already.
        if leads_to_another(path, |real| {
            rules.hidden.iter().any(|hidden| hidden == real)
        }) {
            continue;
        }
        match fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => mounts.push(Mount::HiddenFolder(path.clone())),
            Ok(_) => mounts.push(Mount::HiddenFile(path.clone())),
            Err(_) => {}
        }
    }
    // Sorting by the number of parts puts a parent first, and keeps the order above between
    // paths of the same depth. The same folder may come twice, such as a pin shared by two
    // protected paths; binding it twice does no harm.
    mounts.sort_by_key(|mount| mount.path().components().count());
    mounts.dedup();
    mounts
}

/// Whether links on the way to `path` make it another name for one that `is_closed` is true for.
fn leads_to_another(path: &Path, is_closed: impl Fn(&Path) -> bool) -> bool {
    path.canonicalize()
        .is_ok_and(|real| real != path && is_closed(&real))
}

fn is_protected(rules: &FileRules, path: &Path) -> bool {
    rules
        .protected
        .iter()
        .any(|protected| path.starts_with(protected))
}

/// Whether commands see nothing at `path`, because the deepest folder around it that a rule names
/// is a hidden one that exists. A folder that is hidden and writable is hidden.
fn is_hidden(rules: &FileRules, path: &Path) -> bool {
    let depth = |rule: &Path| path.starts_with(rule).then(|| rule.components().count());
    let hidden = rules.hidden.iter().filter(|hidden| hidden.exists());
    let shown = rules.all_writable().filter_map(depth).max();
    hidden
        .filter_map(|path| depth(path))
        .max()
        .is_some_and(|hidden| Some(hidden) >= shown)
}

/// The pins on the folders between `path` and the writable folder it lies in, if it lies in one.
/// Each command's mounts go by name, so with one of these folders moved aside a hidden path
/// would show under its new name, and a link in its place would lead a writable one elsewhere.
fn pins_above(rules: &FileRules, path: &Path) -> Vec<Mount> {
    path.ancestors()
        .skip(1)
        // A pin is writable, so there is none where the folder is closed.
        .filter(|folder| rules.is_open_for_writing(folder))
        .filter(|folder| rules.all_writable().all(|writable| writable != *folder))
        // bubblewrap follows links, so a pin on one would open the folder it leads to.
        .filter(|folder| {
            folder.is_dir()
                && folder
                    .canonicalize()
                    .is_ok_and(|real| real.as_path() == *folder)
        })
        .map(|folder| Mount::Pinned(folder.to_owned()))
        .collect()
}

/// Whether a command of this session or another one can have changed `folder`. Another session
/// may write a workspace that is read-only in this one.
fn can_have_changed(rules: &FileRules, folder: &Path) -> bool {
    folder.starts_with(&rules.workspace) || rules.is_open_for_writing(folder)
}

/// The mounts that keep one protected path read-only: every folder on the way is pinned, and
/// the path itself is bound read-only, or blocked at its first missing part.
fn protected_mounts(rules: &FileRules, path: &Path) -> Vec<Mount> {
    let mut mounts = Vec::new();
    for folder in rules.folders_between(path) {
        let metadata = match fs::symlink_metadata(&folder) {
            Ok(metadata) if !is_left_stand_in(&rules.workspace, &folder) => metadata,
            // Another session's stand-in is blocked again and not bound as it is, since Git
            // stops at an empty `.git` file and passes over a blocked one.
            _ => {
                mounts.extend(blocked(rules, folder));
                return mounts;
            }
        };
        // A file on the way, such as the `.git` file of a linked worktree, has nothing under
        // it. It names where Git finds its settings, so it is kept read-only itself.
        if metadata.is_file() {
            mounts.push(Mount::Protected(folder));
            return mounts;
        }
        // A folder that is itself protected or hidden, or lies in one, is closed already, and a
        // writable pin on it would open it again.
        if !is_protected(rules, &folder) && !is_hidden(rules, &folder) {
            mounts.push(Mount::Pinned(folder));
        }
    }
    // `start` refuses to run while Git's pointer exists, so it is always undone after.
    if *path == rules.workspace.join(GIT_COMMON_FOLDER_FILE) {
        mounts.push(Mount::Undone(path.to_owned()));
    } else if fs::symlink_metadata(path).is_ok() && !is_left_stand_in(&rules.workspace, path) {
        mounts.push(Mount::Protected(path.to_owned()));
    } else {
        mounts.extend(blocked(rules, path.to_owned()));
    }
    mounts
}

/// The mount that keeps the missing `path` from being made. None where a folder above it is read-only as a
/// whole: nothing can be made there, and bubblewrap can't put its file there either.
fn blocked(rules: &FileRules, path: PathBuf) -> Option<Mount> {
    let is_closed = path
        .parent()
        .is_some_and(|folder| is_protected(rules, folder) && !rules.is_open_for_writing(folder));
    (!is_closed).then_some(Mount::Blocked(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Made-up file numbers for the pipes, as Halter would pass them.
    const PIPES: PassedPipes = PassedPipes {
        serves_ports: false,
        status: 17,
        stop: 18,
        info: 19,
        pause: None,
    };

    #[test]
    fn bubblewrap_and_the_binary_inside_are_told_the_pipes_numbers() {
        let scratch = Scratch::new("numbers");
        let bubblewrap = Bubblewrap::new("bwrap".into(), "halter".into(), &rules(&scratch.0));

        let start = bubblewrap.start(1, PIPES).unwrap();

        let arguments = start.arguments();
        assert!(
            arguments
                .windows(2)
                .any(|two| two == [OsString::from("--info-fd"), OsString::from("19")]),
            "{arguments:?}"
        );
        let entry = arguments
            .iter()
            .position(|argument| argument == "sandbox-entry")
            .expect("the binary inside is started");
        let after: Vec<&OsString> = arguments[entry..].iter().collect();
        assert!(
            after.contains(&&OsString::from("--status-fd=17")),
            "{after:?}"
        );
        assert!(
            after.contains(&&OsString::from("--stop-fd=18")),
            "{after:?}"
        );
    }

    #[test]
    fn only_a_sandbox_that_may_reach_the_ports_of_jobs_is_shown_their_sockets() {
        let scratch = Scratch::new("job-ports");
        let closed = Bubblewrap::new("bwrap".into(), "halter".into(), &rules(&scratch.0));
        let bubblewrap = closed.clone().reaching_job_ports("/sockets".into());
        let holds = |start: &BubblewrapStart, wanted: &[&str]| {
            let arguments = start.arguments();
            arguments.windows(wanted.len()).any(|some| some == wanted)
        };
        let shown = ["--ro-bind-try", "/sockets", PORTS_INSIDE];

        let start = bubblewrap.start(1, PIPES).unwrap();
        assert!(holds(&start, &shown) && holds(&start, &["--job-ports"]));
        assert!(!holds(&start, &["--serves-ports"]));

        for start in [closed.start(1, PIPES), bubblewrap.start_program(19, None)] {
            let start = start.unwrap();
            assert!(!holds(&start, &shown) && !holds(&start, &["--job-ports"]));
        }
        let serves = PassedPipes {
            serves_ports: true,
            ..PIPES
        };
        let start = closed.start(1, serves).unwrap();
        assert!(holds(&start, &["--serves-ports"]) && !holds(&start, &["--job-ports"]));
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir()
                .join(format!("halter-bubblewrap-{}-{name}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            // A Mac's temporary folder is reached through a link.
            Scratch(path.canonicalize().unwrap())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn rules(workspace: &Path) -> FileRules {
        FileRules {
            pages: None,
            workspace: workspace.to_owned(),
            workspace_access: WorkspaceAccess::Writable,
            temp: workspace.join("tmp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
        }
    }

    fn pinned(rules: &FileRules) -> Vec<PathBuf> {
        let mounts = mounts(rules).into_iter();
        mounts
            .filter_map(|mount| match mount {
                Mount::Pinned(path) => Some(path),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_folder_above_a_hidden_file_is_pinned_where_the_deepest_rule_lets_commands_write() {
        let scratch = Scratch::new("above-hidden");
        let notes = scratch.0.join("notes");
        let config = notes.join("site/config");
        fs::create_dir_all(&config).unwrap();
        let mut rules = rules(&notes.join("site"));
        rules.hidden = vec![notes.clone(), config.join("secret.env")];
        assert_eq!(pinned(&rules), std::slice::from_ref(&config));

        rules.workspace_access = WorkspaceAccess::ReadOnly;
        assert_eq!(pinned(&rules), [] as [PathBuf; 0]);
        rules.workspace_access = WorkspaceAccess::Writable;
        rules.protected = vec![config.clone()];
        assert_eq!(pinned(&rules), [] as [PathBuf; 0]);
        rules.protected.clear();
        rules.hidden.push(config);
        assert_eq!(pinned(&rules), [] as [PathBuf; 0]);
    }

    #[test]
    fn a_link_above_a_hidden_file_is_never_pinned() {
        let scratch = Scratch::new("link-above-hidden");
        let elsewhere = scratch.0.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        let workspace = scratch.0.join("shop");
        fs::create_dir(&workspace).unwrap();
        let link = workspace.join("config");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        let mut rules = rules(&workspace);
        rules.hidden = vec![link.join("secret.env")];
        assert_eq!(pinned(&rules), [] as [PathBuf; 0]);
    }

    #[test]
    fn a_link_that_no_command_can_have_made_stops_none() {
        let scratch = Scratch::new("own-link");
        let workspace = scratch.0.join("shop");
        fs::create_dir(&workspace).unwrap();
        fs::create_dir(scratch.0.join("real-home")).unwrap();
        std::os::unix::fs::symlink(scratch.0.join("real-home"), scratch.0.join("home")).unwrap();
        let mut rules = rules(&workspace);
        rules.hidden = vec![scratch.0.join("home/key")];
        let bubblewrap = Bubblewrap::new("bwrap".into(), "halter".into(), &rules);
        assert!(bubblewrap.start(1, PIPES).is_ok());
    }

    #[test]
    fn a_folder_between_a_writable_one_and_a_read_only_workspace_is_pinned() {
        let scratch = Scratch::new("above-read-only");
        let workspace = scratch.0.join("team/shop");
        fs::create_dir_all(&workspace).unwrap();
        let mut rules = rules(&workspace);
        rules.workspace_access = WorkspaceAccess::ReadOnly;
        rules.writable = vec![scratch.0.clone()];
        rules.temp = scratch.0.join("tmp");
        assert!(pinned(&rules).contains(&scratch.0.join("team")));
    }

    #[test]
    fn a_read_only_workspace_is_bound_read_only() {
        let scratch = Scratch::new("read-only");
        let mut rules = rules(&scratch.0);
        rules.workspace_access = WorkspaceAccess::ReadOnly;

        let mounts = mounts(&rules);

        assert!(mounts.contains(&Mount::Readable(scratch.0.clone())));
        assert!(!mounts.contains(&Mount::Writable(scratch.0.clone())));
        assert!(mounts.contains(&Mount::Writable(scratch.0.join("tmp"))));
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
    fn a_link_to_a_hidden_folder_is_closed_until_it_leads_elsewhere() {
        let scratch = Scratch::new("hidden-link");
        let link = scratch.0.join("link");
        let real = scratch.0.join("real");
        fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut rules = rules(&scratch.0.join("work"));
        rules.hidden = vec![real, link.clone()];
        let closed = closed_paths(&mounts(&rules), &rules.hidden);
        assert_eq!(closed.first_opened(), None);

        fs::create_dir(scratch.0.join("other")).unwrap();
        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(scratch.0.join("other"), &link).unwrap();

        assert_eq!(closed.first_opened(), Some(link.as_path()));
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
        let home = HomeFolder::default();
        let as_root = layout(&rules, &View::WholeMachine, &home, &[], true);
        let as_user = layout(&rules, &View::WholeMachine, &home, &[], false);
        assert!(
            as_root
                .windows(2)
                .any(|pair| pair == ["--uid", UNPRIVILEGED_ID])
        );
        assert!(!as_user.iter().any(|argument| argument == "--uid"));
        assert!(as_user.windows(2).any(|pair| pair == ["--cap-drop", "ALL"]));
    }

    #[test]
    fn a_frozen_path_inside_a_protected_folder_does_not_open_that_folder() {
        let scratch = Scratch::new("frozen-inside");
        fs::create_dir_all(scratch.0.join(".git/hooks")).unwrap();
        fs::write(scratch.0.join(".git/hooks/pre-commit"), "").unwrap();
        let mut rules = rules(&scratch.0);
        rules.protected = vec![
            scratch.0.join(".git/hooks"),
            scratch.0.join(".git/hooks/pre-commit"),
        ];
        let mounts = mounts(&rules);
        assert!(!mounts.contains(&Mount::Pinned(scratch.0.join(".git/hooks"))));
        assert!(mounts.contains(&Mount::Protected(scratch.0.join(".git/hooks"))));
    }

    #[test]
    fn nothing_is_put_at_a_missing_path_inside_a_folder_that_is_read_only_as_a_whole() {
        let scratch = Scratch::new("missing-inside");
        let settings = scratch.0.join(".halter");
        fs::create_dir(&settings).unwrap();
        let mut rules = rules(&scratch.0);
        let inside = [
            settings.join("policy.toml"),
            settings.join("skills/one/SKILL.md"),
        ];
        rules.protected = [settings.clone()].into_iter().chain(inside).collect();
        let mounts = mounts(&rules);
        assert!(mounts.contains(&Mount::Protected(settings)));
        let is_blocked = |mount: &Mount| matches!(mount, Mount::Blocked(_));
        assert!(!mounts.iter().any(is_blocked), "{mounts:?}");
    }

    #[test]
    fn a_missing_path_is_blocked_in_a_writable_folder_inside_a_read_only_one() {
        let scratch = Scratch::new("writable-inside");
        let out = scratch.0.join("deploy/out");
        fs::create_dir_all(&out).unwrap();
        let mut rules = rules(&scratch.0);
        rules.writable = vec![out.clone()];
        rules.protected = vec![
            scratch.0.join("deploy"),
            out.join("release.sh"),
            out.join("later/release.sh"),
        ];
        let mounts = mounts(&rules);
        assert!(mounts.contains(&Mount::Blocked(out.join("release.sh"))));
        assert!(mounts.contains(&Mount::Blocked(out.join("later"))));
    }

    #[test]
    fn a_start_that_cannot_make_its_stand_ins_keeps_no_lock_and_leaves_nothing() {
        let scratch = Scratch::new("cannot-make");
        let workspace = scratch.0.join("work");
        let mut rules = rules(&workspace);
        rules.protected = vec![workspace.join(".halter")];
        let lock = StandInLock::new(&scratch.0.join("home"), &workspace);
        let bubblewrap = Bubblewrap::new("bwrap".into(), "halter".into(), &rules)
            .sharing_the_workspace(lock.clone());
        // The project has become a file, and nothing can be made below one.
        fs::write(&workspace, "").unwrap();
        let refused = bubblewrap.start_with_rules().unwrap_err();
        assert!(refused.contains("cannot be made"), "{refused}");
        assert!(lock.is_free());
    }

    #[test]
    fn a_git_file_of_another_sessions_sandbox_is_blocked_as_if_it_were_missing() {
        let scratch = Scratch::new("stale");
        let git = scratch.0.join(".git");
        let halter = scratch.0.join(".halter");
        for path in [&git, &halter] {
            fs::write(path, "").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o444)).unwrap();
        }
        let mut rules = rules(&scratch.0);
        rules.protected = vec![git.join("hooks"), halter.clone()];
        let mounts = mounts(&rules);
        assert!(mounts.contains(&Mount::Blocked(git.clone())));
        assert!(mounts.contains(&Mount::Blocked(halter)));
        assert!(!mounts.contains(&Mount::Protected(git)));
    }

    #[test]
    fn an_empty_read_only_file_elsewhere_is_kept() {
        let scratch = Scratch::new("kept-elsewhere");
        let config = scratch.0.join("config");
        fs::write(&config, "").unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o444)).unwrap();
        let mut rules = rules(&scratch.0);
        rules.protected = vec![config.join("prod.yaml")];
        let _ = mounts(&rules);
        assert!(config.exists());
    }

    #[test]
    fn each_start_looks_at_the_paths_again() {
        let scratch = Scratch::new("again");
        let mut rules = rules(&scratch.0);
        rules.protected = vec![scratch.0.join(".git/hooks")];
        let bubblewrap = Bubblewrap::new("bwrap".into(), "halter".into(), &rules);
        let before = bubblewrap.start(1, PIPES).unwrap();
        fs::create_dir_all(scratch.0.join(".git/hooks")).unwrap();
        let after = bubblewrap.start(1, PIPES).unwrap();
        assert_eq!(before.leftovers, [scratch.0.join(".git")]);
        assert_eq!(after.leftovers, Vec::<PathBuf>::new());
    }

    #[test]
    fn a_locked_folder_holding_a_made_path_is_opened_to_its_owner() {
        let scratch = Scratch::new("locked");
        let mut rules = rules(&scratch.0);
        rules.protected = vec![scratch.0.join(GIT_COMMON_FOLDER_FILE)];
        fs::create_dir_all(scratch.0.join(".git")).unwrap();
        let bubblewrap = Bubblewrap::new("bwrap".into(), "halter".into(), &rules);
        let start = bubblewrap.start(1, PIPES).unwrap();
        fs::write(scratch.0.join(GIT_COMMON_FOLDER_FILE), "../elsewhere\n").unwrap();
        let git = scratch.0.join(".git");
        fs::set_permissions(&git, fs::Permissions::from_mode(0o500)).unwrap();
        start.restore_protected();
        let mode = fs::metadata(&git).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert!(!scratch.0.join(GIT_COMMON_FOLDER_FILE).exists());
    }
}
