//! Starts the program of an extension in its sandbox, where it stays up with its input and its
//! output connected until the session ends it.

use std::ffi::{CStr, CString, OsString};
use std::fs::{self, DirBuilder};
use std::io::{self, PipeWriter};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use command_fds::CommandFdExt;
use nix::dir::Dir;
use nix::fcntl::{AT_FDCWD, AtFlags, OFlag};
use nix::sys::stat::{FchmodatFlags, Mode, SFlag, fchmodat, fstatat};
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

use crate::clock::Clock;
use crate::grant::Mask;
use crate::network_use::NetworkUse;
use crate::proxy::running_proxy::RunningProxy;
use crate::sandbox::bare_repository::refuse_bare_repository;
use crate::sandbox::bubblewrap::{Bubblewrap, BubblewrapStart};
use crate::sandbox::closed_names::ClosedNames;
use crate::sandbox::extension_files::{COMMAND_LINE_TOOLS, refuse_without_repository};
use crate::sandbox::file_rules::FileRules;
use crate::sandbox::first_process::wait_until_gone;
use crate::sandbox::seatbelt::{SANDBOX_EXEC, Seatbelt};
use crate::tool::shell::entry_process::EntryProcess;

/// Where `/usr/bin/git` and `/usr/bin/python3` of a Mac look for the real programs. The person can
/// have chosen the ones in Xcode, which lies among the apps, where a program sees nothing.
const DEVELOPER_DIR: &str = "DEVELOPER_DIR";

/// How long a program gets to end once its input has closed, before it is made to.
pub const END_TIME_LIMIT: Duration = Duration::from_secs(2);

/// How long the error output is still read once the program has ended.
const LAST_READ: Duration = Duration::from_millis(250);

/// How much of a program's error output is kept: enough for the last lines, which say why it
/// ended. A server can log for as long as a session lasts.
const MOST_LAST_WORDS: usize = 4 * 1024;

/// The sandbox of one extension's program, with all it takes to start the program there.
///
/// It holds the values of the program's credentials, so it has no `Debug` output.
#[derive(Clone)]
pub struct ProgramSandbox {
    pub(crate) launcher: ProgramLauncher,
    pub(crate) command: Vec<String>,
    pub(crate) environment: Vec<(OsString, OsString)>,
    /// The program's own folder for temporary files, which nothing else uses.
    pub(crate) temp: PathBuf,
    /// The program's own proxy. None when it may reach no host.
    pub(crate) proxy: Option<Arc<RunningProxy>>,
    /// Hides the program's credentials and its proxy's password in what it writes.
    pub(crate) mask: Mask,
}

/// What holds the program.
#[derive(Clone)]
pub(crate) enum ProgramLauncher {
    /// A bubblewrap sandbox, on Linux.
    Bubblewrap(Bubblewrap),
    /// A Seatbelt profile, on macOS, and the rules it was made from.
    Seatbelt(Seatbelt, Box<FileRules>),
}

/// A program that has started. Dropping it kills the program with everything it started, on
/// macOS a moment later.
pub struct RunningProgram {
    process: EntryProcess,
    /// None on macOS, where a sandbox leaves nothing on the disk and closes paths by their names.
    bubblewrap: Option<StartedBubblewrap>,
    /// What the profile closes on macOS, and nothing on Linux.
    closed: ClosedNames,
    temp: PathBuf,
    last_words: LastWords,
    mask: Mask,
    /// Kept open for as long as the program runs.
    proxy: Option<Arc<RunningProxy>>,
}

/// What a bubblewrap sandbox needs once its program has ended.
struct StartedBubblewrap {
    /// Where bubblewrap names its first process inside.
    info: Receiver,
    start: BubblewrapStart,
}

/// The program's input and output. Closing the input asks it to end.
#[derive(Debug)]
pub struct ProgramPipes {
    /// What it reads.
    pub input: ChildStdin,
    /// What it writes.
    pub output: ChildStdout,
}

impl ProgramSandbox {
    /// Starts the program in a sandbox of its own, in an empty folder for its temporary files.
    /// It may be started again once [`RunningProgram::end`] has returned. Fails with the reason,
    /// and with nothing left running, when the sandbox cannot be made. A program that cannot be
    /// started inside it ends at once instead, and its last words say why.
    ///
    /// The program ends when Halter does, however that comes. On Linux it also ends with the
    /// thread that calls this, so call it from one that lasts as long as the session.
    ///
    /// On macOS a program can get away on purpose: it can start a process in a session of its own
    /// and then kill the mode that would end it. A command in its sandbox can do so too. That
    /// process keeps to the same sandbox, and its proxy is gone.
    ///
    /// # Errors
    ///
    /// Fails too when a command left something in the workspace that no sandbox may start with.
    ///
    /// # Panics
    ///
    /// Never: the program is always started with its input and both outputs on pipes.
    pub fn start(&self) -> Result<(RunningProgram, ProgramPipes), String> {
        self.start_telling(None)
    }

    /// As `start`. What runs inside to start the program writes on `status`, when there is one,
    /// how the program ended, as `EntryReport` reads it.
    pub(crate) fn start_telling(
        &self,
        status: Option<PipeWriter>,
    ) -> Result<(RunningProgram, ProgramPipes), String> {
        let cannot = |error: io::Error| format!("cannot start the sandbox: {error}");
        make_empty_folder(&self.temp).map_err(cannot)?;
        let (mut process, bubblewrap, closed) = match &self.launcher {
            ProgramLauncher::Bubblewrap(bubblewrap) => {
                let (process, started) = self.start_in_bubblewrap(bubblewrap, status)?;
                (process, Some(started), ClosedNames::default())
            }
            ProgramLauncher::Seatbelt(seatbelt, rules) => {
                // Taken before the start, so that a change in between shows as one.
                let closed = ClosedNames::of(rules.hidden.iter().chain(&rules.protected));
                let process = self.start_under_seatbelt(seatbelt, rules, status)?;
                (process, None, closed)
            }
        };
        let child = &mut process.child;
        let pipes = child.stdin.take().zip(child.stdout.take());
        let ((input, output), errors) = pipes
            .zip(child.stderr.take())
            .expect("the program was started with all three on pipes");
        let running = RunningProgram {
            process,
            bubblewrap,
            closed,
            temp: self.temp.clone(),
            last_words: LastWords::of(errors, self.mask.fresh()),
            mask: self.mask.fresh(),
            proxy: self.proxy.clone(),
        };
        Ok((running, ProgramPipes { input, output }))
    }

    fn start_in_bubblewrap(
        &self,
        bubblewrap: &Bubblewrap,
        status: Option<PipeWriter>,
    ) -> Result<(EntryProcess, StartedBubblewrap), String> {
        let cannot = |error: io::Error| format!("cannot start the sandbox: {error}");
        let (info, info_writer) = io::pipe().map_err(cannot)?;
        let info = Receiver::from_owned_fd(info.into()).map_err(cannot)?;
        let start = bubblewrap.start_program(
            info_writer.as_raw_fd(),
            status.as_ref().map(AsRawFd::as_raw_fd),
        )?;
        // Halter's own copy is closed with the command, so the reader sees the end once
        // bubblewrap has written.
        let mut passed: Vec<OwnedFd> = vec![info_writer.into()];
        passed.extend(status.map(OwnedFd::from));
        let mut program = Command::new(bubblewrap.program());
        program
            .args(start.arguments())
            .args(&self.command)
            .preserved_fds(passed);
        match EntryProcess::start_with(&mut program, &self.environment) {
            Ok(process) => Ok((process, StartedBubblewrap { info, start })),
            Err(problem) => {
                start.restore_protected();
                Err(problem)
            }
        }
    }

    fn start_under_seatbelt(
        &self,
        seatbelt: &Seatbelt,
        rules: &FileRules,
        status: Option<PipeWriter>,
    ) -> Result<EntryProcess, String> {
        refuse_without_repository(rules).map_err(|error| error.to_string())?;
        refuse_bare_repository(&rules.workspace)?;
        let mut program = Command::new(SANDBOX_EXEC);
        program
            .args(seatbelt.program_arguments(status.as_ref().map(AsRawFd::as_raw_fd)))
            .args(&self.command)
            .preserved_fds(status.map(OwnedFd::from).into_iter().collect())
            // Python and others load code from the folder they start in.
            .current_dir(&self.temp);
        let mut environment = self.environment.clone();
        environment.push((DEVELOPER_DIR.into(), COMMAND_LINE_TOOLS.into()));
        let process = EntryProcess::start_with(&mut program, &environment)?;
        Ok(process.ending_when_asked())
    }
}

impl RunningProgram {
    /// The first path hidden from the program, or closed to its writes, that may be open to it
    /// now. On Linux a sandbox closes the file that is there when it starts, so a file that is put
    /// in its place later is open, as when an editor saves one. A hidden path that is made later
    /// is open too. On macOS it closes the path itself, which this names once it leads somewhere
    /// else, as when a folder above it was renamed.
    ///
    /// Call it once the program has answered, and before each use of it. End a program for which
    /// this names a path, and start it again: the new sandbox closes the path as it is now. The
    /// program could have read or written the path since it was replaced.
    pub fn first_opened_path(&self) -> Option<&Path> {
        match &self.bubblewrap {
            Some(bubblewrap) => bubblewrap.start.first_opened(),
            None => self.closed.first_opened(),
        }
    }

    /// The hosts the program reached through its proxy, and those it was refused, since the last
    /// time this was asked. A secret of the program's in a name is hidden.
    pub fn take_network_use(&self) -> NetworkUse {
        let proxy = self.proxy.as_ref();
        let mut used = proxy.map_or_else(NetworkUse::default, |proxy| proxy.take_network_use());
        self.mask.network(&mut used);
        used
    }

    /// `written`, which came from the program, with a name in place of each secret that Halter gave
    /// it: its credentials and the password of its proxy.
    pub fn hide_secrets(&self, written: &[u8]) -> Vec<u8> {
        self.mask.whole(written)
    }

    /// Ends the program and everything it started, but for what `start` says of macOS, and returns
    /// the last of what it wrote to its error output, which may be empty. Drop its pipes first: a
    /// server ends when its input closes, and one that has not within 2 seconds is made to.
    ///
    /// The returned text is the program's own, with the names of its credentials in place of their
    /// values. It may hold anything that acts on a terminal.
    pub async fn end(mut self, clock: &impl Clock) -> String {
        self.process.end_within(END_TIME_LIMIT, clock).await;
        self.clean_up(clock).await
    }

    /// As `end`, for a program that is to end at once. On macOS what ends it from inside gets 2
    /// seconds.
    pub(crate) async fn stop(mut self, clock: &impl Clock) -> String {
        self.process.end_now(END_TIME_LIMIT, clock).await;
        self.clean_up(clock).await
    }

    /// Waits until the program has ended on its own.
    pub(crate) async fn ended(&mut self) {
        // The wait fails only for a process that has been waited for already.
        let _ = self.process.child.wait().await;
    }

    /// Puts back what the sandbox changed on the disk, once the program has ended. Returns the last
    /// of its error output.
    async fn clean_up(mut self, clock: &impl Clock) -> String {
        if let Some(bubblewrap) = &mut self.bubblewrap {
            // A process that is still ending could write a file that is put back here.
            wait_until_gone(&mut bubblewrap.info, clock).await;
        }
        let last_words = self.last_words.end(clock).await;
        if let Some(bubblewrap) = self.bubblewrap {
            bubblewrap.start.restore_protected();
        }
        // One that cannot be removed is emptied before the next start.
        let _ = remove_folder(&self.temp);
        last_words
    }
}

/// Makes `folder`, which only the user can look into, without anything a program that was killed
/// left there.
fn make_empty_folder(folder: &Path) -> io::Result<()> {
    remove_folder(folder)?;
    DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// Removes `folder` with all in it, or does nothing when it is missing. Go, for one, takes its
/// owner's right to write off every folder it downloads, and nothing in such a folder can be
/// removed until it is given back.
fn remove_folder(folder: &Path) -> io::Result<()> {
    let removed = match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let name = CString::new(folder.as_os_str().as_bytes())?;
            open_folders_to_owner(AT_FDCWD, &name)?;
            fs::remove_dir_all(folder)
        }
        removed => removed,
    };
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// Gives the owner of the folder `name` in `parent`, and of every folder in it, all rights to
/// them. A process of a program that was just killed can still put a link in a folder's place, so
/// each is opened from the one before, and a link is never followed.
fn open_folders_to_owner(parent: BorrowedFd<'_>, name: &CStr) -> nix::Result<()> {
    let all_rights = Mode::S_IRWXU;
    fchmodat(parent, name, all_rights, FchmodatFlags::NoFollowSymlink)?;
    let as_folder = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let mut folder = Dir::openat(parent, name, as_folder, Mode::empty())?;
    let mut inside = Vec::new();
    for entry in folder.iter() {
        inside.push(entry?.file_name().to_owned());
    }
    inside.retain(|name| ![c".", c".."].contains(&name.as_c_str()));
    for name in &inside {
        // The listing itself doesn't give the kind on every disk.
        let mode = fstatat(
            folder.as_fd(),
            name.as_c_str(),
            AtFlags::AT_SYMLINK_NOFOLLOW,
        )?
        .st_mode;
        if SFlag::from_bits_truncate(mode) & SFlag::S_IFMT == SFlag::S_IFDIR {
            open_folders_to_owner(folder.as_fd(), name)?;
        }
    }
    Ok(())
}

/// Reads a program's error output for as long as it runs, since a full pipe would stop it, and
/// keeps the end of it. Dropping it stops the reading.
struct LastWords {
    kept: Arc<Mutex<Vec<u8>>>,
    reading: JoinHandle<()>,
}

impl LastWords {
    fn of(mut errors: ChildStderr, mut mask: Mask) -> LastWords {
        let kept = Arc::new(Mutex::new(Vec::new()));
        let keep = Arc::clone(&kept);
        let reading = tokio::spawn(async move {
            let mut part = [0_u8; 4096];
            // A failed read ends the output as its close does.
            while let Ok(read @ 1..) = errors.read(&mut part).await {
                keep_end(&keep, &mask.push(&part[..read]));
            }
            keep_end(&keep, &mask.end());
        });
        LastWords { kept, reading }
    }

    /// What was kept, once the output has closed. A process that got away with a copy of the
    /// pipe holds this up only a moment.
    async fn end(&mut self, clock: &impl Clock) -> String {
        tokio::select! {
            _ = &mut self.reading => {}
            () = clock.sleep(LAST_READ) => {}
        }
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&kept).trim().to_owned()
    }
}

/// Adds `more` to what is kept, and drops the start of it past the limit. A credential is hidden
/// by then, since one cut in two would no longer be found.
fn keep_end(kept: &Mutex<Vec<u8>>, more: &[u8]) {
    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    kept.extend_from_slice(more);
    let too_many = kept.len().saturating_sub(MOST_LAST_WORDS);
    kept.drain(..too_many);
}

impl Drop for LastWords {
    fn drop(&mut self) {
        self.reading.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::Permissions;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn only_a_folder_that_is_missing_counts_as_removed() {
        let scratch = std::env::temp_dir().join(format!("halter-removed-{}", std::process::id()));
        fs::create_dir_all(&scratch).unwrap();
        assert!(remove_folder(&scratch.join("missing")).is_ok());
        fs::write(scratch.join("file"), "").unwrap();
        assert!(remove_folder(&scratch.join("file/below")).is_err());
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn a_folder_its_owner_cannot_write_is_emptied_and_no_link_in_it_is_followed() {
        let scratch =
            std::env::temp_dir().join(format!("halter-running-program-{}", std::process::id()));
        let [temp, outside] = ["temp", "outside"].map(|name| scratch.join(name));
        for folder in [temp.join("a/b"), outside.clone()] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(temp.join("a/b/file"), "left").unwrap();
        symlink(&outside, temp.join("a/link")).unwrap();
        for folder in [&outside, &temp.join("a/b"), &temp.join("a")] {
            fs::set_permissions(folder, Permissions::from_mode(0o500)).unwrap();
        }
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let name = |path: &Path| CString::new(path.as_os_str().as_bytes()).unwrap();

        // Called by itself too, since nothing keeps an administrator from removing them.
        open_folders_to_owner(AT_FDCWD, &name(&temp)).unwrap();
        let opened = [mode(&temp.join("a")), mode(&temp.join("a/b"))];
        let through_a_link = open_folders_to_owner(AT_FDCWD, &name(&temp.join("a/link")));
        let kept = mode(&outside);
        fs::set_permissions(temp.join("a"), Permissions::from_mode(0o500)).unwrap();
        make_empty_folder(&temp).unwrap();
        let left = fs::read_dir(&temp).unwrap().count();
        fs::remove_dir_all(&scratch).unwrap();

        assert_eq!(opened, [0o700; 2]);
        assert!(through_a_link.is_err());
        assert_eq!(kept, 0o500);
        assert_eq!(left, 0);
    }
}
