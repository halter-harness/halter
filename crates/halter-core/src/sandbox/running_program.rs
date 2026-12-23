//! Starts the program of an extension in its sandbox, where it stays up with its input and its
//! output connected until the session ends it.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, Permissions};
use std::io::{self, PipeWriter};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use command_fds::CommandFdExt;
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

use crate::clock::Clock;
use crate::proxy::running_proxy::RunningProxy;
use crate::sandbox::bubblewrap::{Bubblewrap, BubblewrapStart};
use crate::sandbox::first_process::wait_until_gone;
use crate::tool::shell::entry_process::EntryProcess;

/// How long a program gets to end once its input has closed, before it is killed.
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
    pub(crate) bubblewrap: Bubblewrap,
    pub(crate) command: Vec<String>,
    pub(crate) environment: Vec<(OsString, OsString)>,
    /// The program's own folder for temporary files, which nothing else uses.
    pub(crate) temp: PathBuf,
    /// The program's own proxy. None when it may reach no host.
    pub(crate) proxy: Option<Arc<RunningProxy>>,
}

/// A program that has started. Dropping it kills the program with everything it started.
pub struct RunningProgram {
    process: EntryProcess,
    /// Where bubblewrap names its first process inside.
    info: Receiver,
    start: BubblewrapStart,
    temp: PathBuf,
    last_words: LastWords,
    /// Kept open for as long as the program runs.
    _proxy: Option<Arc<RunningProxy>>,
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
    /// Starts the program in a sandbox of its own, with an empty folder for its temporary files.
    /// It may be started again once it has ended. Fails with the reason, and with nothing left
    /// running, when the sandbox cannot be made. A program that cannot be started inside it ends
    /// at once instead, and its last words say why.
    ///
    /// The program ends when Halter does, however that comes. On Linux it also ends with the
    /// thread that calls this, so call it from one that lasts as long as the session.
    ///
    /// # Errors
    ///
    /// Fails too when a command left something in the workspace that no sandbox may start with.
    ///
    /// # Panics
    ///
    /// Never: the program is always started with its input and both outputs on pipes.
    pub fn start(&self) -> Result<(RunningProgram, ProgramPipes), String> {
        let cannot = |error: io::Error| format!("cannot start the sandbox: {error}");
        make_empty_folder(&self.temp).map_err(cannot)?;
        let (info, info_writer) = io::pipe().map_err(cannot)?;
        let info = Receiver::from_owned_fd(info.into()).map_err(cannot)?;
        let start = self.bubblewrap.start_program(info_writer.as_raw_fd())?;
        let mut process = match self.start_process(&start, info_writer) {
            Ok(process) => process,
            Err(problem) => {
                start.restore_protected();
                return Err(problem);
            }
        };
        let child = &mut process.child;
        let pipes = child.stdin.take().zip(child.stdout.take());
        let ((input, output), errors) = pipes
            .zip(child.stderr.take())
            .expect("the program was started with all three on pipes");
        let running = RunningProgram {
            process,
            info,
            start,
            temp: self.temp.clone(),
            last_words: LastWords::of(errors),
            _proxy: self.proxy.clone(),
        };
        Ok((running, ProgramPipes { input, output }))
    }

    /// Starts bubblewrap with `start`'s arguments, which name `info`. Halter's own copy of `info`
    /// is closed when this returns, so its reader sees the end once bubblewrap has written.
    fn start_process(
        &self,
        start: &BubblewrapStart,
        info: PipeWriter,
    ) -> Result<EntryProcess, String> {
        let passed: Vec<OwnedFd> = vec![info.into()];
        let mut bubblewrap = Command::new(self.bubblewrap.program());
        bubblewrap
            .args(start.arguments())
            .args(&self.command)
            .preserved_fds(passed);
        EntryProcess::start_with(&mut bubblewrap, &self.environment)
    }
}

impl RunningProgram {
    /// The first path hidden from the program, or closed to its writes, that may be open to it
    /// now. A sandbox closes the file that is there when it starts, so a file that is put in its
    /// place later is open, as when an editor saves one. A hidden path that is made later is open
    /// too.
    ///
    /// Call it once the program has answered, and before each use of it. End a program for which
    /// this names a path, and start it again: the new sandbox closes the path as it is now. The
    /// program could have read or written the path since it was replaced.
    pub fn first_opened_path(&self) -> Option<&Path> {
        self.start.first_opened()
    }

    /// Ends the program and everything it started, and returns the last of what it wrote to its
    /// error output, which may be empty. Drop its pipes first: a server ends when its input
    /// closes, and one that has not within 2 seconds is killed.
    ///
    /// The returned text is the program's own. It may hold its credentials, and anything that
    /// acts on a terminal.
    pub async fn end(mut self, clock: &impl Clock) -> String {
        self.process.end_within(END_TIME_LIMIT, clock).await;
        // A process that is still ending could write a file that is put back here.
        wait_until_gone(&mut self.info, clock).await;
        let last_words = self.last_words.end(clock).await;
        self.start.restore_protected();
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
            open_folders_to_owner(folder)?;
            fs::remove_dir_all(folder)
        }
        removed => removed,
    };
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// Gives the owner of `folder` and of every folder in it all rights to them. No link is followed.
fn open_folders_to_owner(folder: &Path) -> io::Result<()> {
    let mut left = vec![folder.to_owned()];
    while let Some(folder) = left.pop() {
        let mode = fs::symlink_metadata(&folder)?.permissions().mode();
        fs::set_permissions(&folder, Permissions::from_mode(mode | 0o700))?;
        for inside in fs::read_dir(&folder)? {
            let inside = inside?;
            if inside.file_type()?.is_dir() {
                left.push(inside.path());
            }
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
    fn of(mut errors: ChildStderr) -> LastWords {
        let kept = Arc::new(Mutex::new(Vec::new()));
        let keep = Arc::clone(&kept);
        let reading = tokio::spawn(async move {
            let mut part = [0_u8; 4096];
            // A failed read ends the output as its close does.
            while let Ok(read @ 1..) = errors.read(&mut part).await {
                let mut kept = keep.lock().unwrap_or_else(PoisonError::into_inner);
                kept.extend_from_slice(&part[..read]);
                let too_many = kept.len().saturating_sub(MOST_LAST_WORDS);
                kept.drain(..too_many);
            }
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

impl Drop for LastWords {
    fn drop(&mut self) {
        self.reading.abort();
    }
}
