//! The process that runs a model file on this machine, in a sandbox that keeps it from the
//! network and from the user's files.
//!
//! A model file comes from a stranger, and the program that reads it is large. So the program
//! gets what it needs for its work and nothing else, and Halter talks to it over a Unix socket.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, PipeWriter};
use std::net::TcpListener;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;

use crate::clock::Clock;
use crate::grant::Mask;
use crate::sandbox::kept_output::KeptOutput;
use crate::sandbox::model_sandbox::{in_bubblewrap, under_seatbelt};
use crate::sandbox::session_sandbox::SandboxProgram;
use crate::tool::shell::entry_process::EntryProcess;

/// How long the program may take until it has tried its sandbox.
const START_LIMIT: Duration = Duration::from_secs(20);

/// The line in which the hidden mode says that its sandbox holds. It starts the program then, and
/// anything after the line is why that failed.
pub const HOLDS_LINE: &str = "holds\n";

/// What the hidden mode writes instead, before what it could do.
pub const COULD: &str = "could ";

/// The most bytes that are read of what the hidden mode says.
const MOST_SAID: u64 = 4096;

/// The most links that are followed to a file, as many as Linux follows.
const MOST_LINKS: usize = 40;

/// How much is kept of the last words of a program that ended, in bytes.
const MOST_LAST_WORDS: usize = 4096;

/// The longest path of a Unix socket, in bytes, on macOS and on Linux. The system's own limit
/// counts the zero byte after it.
const LONGEST_SOCKET: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

/// One start of the program: what it reads, where it writes, and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRun {
    pub(crate) program: PathBuf,
    pub(crate) program_folder: PathBuf,
    pub(crate) files: Vec<ModelFile>,
    pub(crate) folder: PathBuf,
    pub(crate) arguments: Vec<OsString>,
}

/// A file of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelFile {
    /// Its path as the program sees it. The parts of a model find each other by their names, so
    /// a link keeps its own.
    pub(crate) shown: PathBuf,
    /// Where it is, with every link followed.
    pub(crate) real: PathBuf,
    /// Every link on the way from the one to the other.
    pub(crate) links: Vec<PathBuf>,
}

/// What the hidden mode tries, and must fail at, before the program starts.
pub(crate) struct OpenAttempts<'a> {
    pub(crate) port: u16,
    pub(crate) file: &'a Path,
}

/// Why the program did not start.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelStartError {
    /// Halter could not get ready, as when a file is missing.
    #[error("Halter could not get ready to run the model: {0}")]
    NotReady(String),
    /// The program did not start. The words can be its own.
    #[error("the program that runs the model did not start: {0}")]
    NotStarted(String),
    /// The program could do what its sandbox must stop, so it was not started.
    #[error("the sandbox of the program that runs the model doesn't hold: it could {0}")]
    DoesNotHold(String),
}

impl ModelRun {
    /// The name of the socket in the folder that the program may write to.
    pub const SOCKET: &str = "model.sock";

    /// A run of `program` with the model in `files`, the first part first, and with `folder` as
    /// the only place it may write.
    ///
    /// The program sees every file in its own folder, so nothing else belongs there. Fails when one
    /// of the paths is not there, when the program or the model lies in `folder`, where the
    /// program could change it, or when `folder` lies so deep that a socket in it could not be
    /// reached.
    pub fn new(program: &Path, files: &[PathBuf], folder: &Path) -> io::Result<ModelRun> {
        let program = program.canonicalize()?;
        let program_folder = folder_of(&program)?.to_owned();
        let files = files.iter().map(|file| ModelFile::at(file));
        let run = ModelRun {
            program_folder,
            program,
            files: files.collect::<io::Result<_>>()?,
            folder: folder.canonicalize()?,
            arguments: Vec::new(),
        };
        if run.socket().as_os_str().len() > LONGEST_SOCKET {
            return Err(io::Error::other(format!(
                "the path {} is too long for a socket",
                run.socket().display()
            )));
        }
        let files = run.files.iter().flat_map(|file| [&file.shown, &file.real]);
        if files
            .chain([&run.program])
            .any(|path| path.starts_with(&run.folder))
        {
            return Err(io::Error::other(format!(
                "the program could change what lies in {}",
                run.folder.display()
            )));
        }
        Ok(run)
    }

    /// The same run with these arguments for the program. A path in them is one that this type
    /// gave, since the program sees no other.
    #[must_use]
    pub fn with_arguments(mut self, arguments: impl IntoIterator<Item = OsString>) -> ModelRun {
        self.arguments = arguments.into_iter().collect();
        self
    }

    /// The path of the model's first file, as the program sees it.
    pub fn first_file(&self) -> Option<&Path> {
        self.files.first().map(|file| file.shown.as_path())
    }

    /// Where the program is to make its socket. One that an earlier run left there has to be
    /// removed first.
    pub fn socket(&self) -> PathBuf {
        self.folder.join(ModelRun::SOCKET)
    }

    /// The folder it may write to, by its real path.
    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl ModelFile {
    fn at(path: &Path) -> io::Result<ModelFile> {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        // The file's own folder is real, and only its last name can still be a link.
        let folder = std::path::absolute(path)?;
        let shown = folder_of(&folder)?.canonicalize()?.join(name);
        let (real, links) = follow(&shown)?;
        Ok(ModelFile { shown, real, links })
    }
}

/// Follows every link in `path`. Returns where it leads, and the links by their own real paths.
fn follow(path: &Path) -> io::Result<(PathBuf, Vec<PathBuf>)> {
    let steps_of = |path: &Path| -> Vec<PathBuf> {
        let steps = path.components().rev();
        steps.map(|step| PathBuf::from(step.as_os_str())).collect()
    };
    let mut real = PathBuf::new();
    let mut links = Vec::new();
    // The next step is the last one here.
    let mut left = steps_of(path);
    while let Some(step) = left.pop() {
        match step.components().next() {
            Some(Component::ParentDir) => {
                real.pop();
                continue;
            }
            Some(Component::CurDir) => continue,
            Some(Component::Prefix(_) | Component::RootDir | Component::Normal(_)) | None => {}
        }
        let next = real.join(&step);
        if !fs::symlink_metadata(&next)?.is_symlink() {
            real = next;
            continue;
        }
        if links.len() == MOST_LINKS {
            return Err(io::Error::other("too many links lead to it"));
        }
        // A target that begins at the top starts over there, since joining it replaces `real`.
        left.extend(steps_of(&fs::read_link(&next)?));
        links.push(next);
    }
    Ok((real, links))
}

fn folder_of(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}

/// A running program with its model. Dropping it kills the program, and so does Halter's own end,
/// however it comes.
pub struct ModelProcess {
    mode: EntryProcess,
    errors: KeptOutput,
}

impl fmt::Debug for ModelProcess {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ModelProcess")
            .field("id", &self.mode.child.id())
            .finish_non_exhaustive()
    }
}

impl ModelProcess {
    /// Starts `run` in the sandbox that `sandbox` builds, with an empty environment but for the
    /// folder it may write to.
    ///
    /// Inside the sandbox, and before the program itself, the halter binary tries to connect to a
    /// port of this machine and to read `outside`, a file that Halter can read and the program
    /// must not. When either works, the program is not started. When this returns a process, the
    /// program has been started and may still be reading its model. Nothing is left running after an
    /// error, or when the future is dropped.
    pub async fn start(
        sandbox: &SandboxProgram,
        run: &ModelRun,
        outside: &Path,
        clock: &impl Clock,
    ) -> Result<ModelProcess, ModelStartError> {
        let not_ready = |error: io::Error| ModelStartError::NotReady(error.to_string());
        // What Halter can't open says nothing when the program can't open it either.
        File::open(outside).map_err(not_ready)?;
        // The mode runs in another folder.
        let outside = outside.canonicalize().map_err(not_ready)?;
        let (mut status, status_writer) = status_pipe().map_err(not_ready)?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(not_ready)?;
        let attempts = OpenAttempts {
            port: listener.local_addr().map_err(not_ready)?.port(),
            file: &outside,
        };
        // macOS knows a file by its real path.
        let mut command = match sandbox {
            SandboxProgram::Bubblewrap { program, entry, .. } => {
                let entry = entry.canonicalize().map_err(not_ready)?;
                in_bubblewrap(program, &entry, run, &attempts, status_writer)
            }
            SandboxProgram::Seatbelt { entry } => {
                let entry = entry.canonicalize().map_err(not_ready)?;
                under_seatbelt(&entry, run, &attempts, status_writer)
            }
        };
        let environment =
            ["HOME", "TMPDIR"].map(|name| (OsString::from(name), run.folder.clone().into()));
        let mut mode = EntryProcess::start_with(&mut command, &environment)
            .map_err(ModelStartError::NotStarted)?;
        // The command holds a copy of the pipe, which would keep it open.
        drop(command);
        let said = tokio::select! {
            said = all_it_said(&mut status) => said,
            () = clock.sleep(START_LIMIT) => {
                mode.end_now(Duration::ZERO, clock).await;
                let limit = START_LIMIT.as_secs();
                let problem = format!("it said nothing for {limit} seconds");
                return Err(ModelStartError::NotStarted(problem));
            }
        };
        if said != HOLDS_LINE {
            let problem = if let Some(could) = said.strip_prefix(COULD) {
                ModelStartError::DoesNotHold(could.trim().to_owned())
            } else if let Some(problem) = said.strip_prefix(HOLDS_LINE) {
                ModelStartError::NotStarted(problem.trim().to_owned())
            } else {
                return Err(ModelStartError::NotStarted(mode.why_it_ended().await));
            };
            mode.end_now(Duration::ZERO, clock).await;
            return Err(problem);
        }
        let errors = last_words(&mut mode);
        Ok(ModelProcess { mode, errors })
    }

    /// Waits until the program has ended by itself, and gives its last words. They can hold
    /// anything the model file led it to write. Dropping the future changes nothing, and it can
    /// be asked again.
    pub async fn ended(&mut self, clock: &impl Clock) -> String {
        // It can start no other process on macOS, and on Linux what it started ends with its sandbox,
        // so nothing is left to kill.
        self.mode.end().await;
        self.errors.end(clock).await.text
    }

    /// Stops the program. When this returns, it has ended and its memory is free again, unless the
    /// system takes more than a moment to end it.
    pub async fn stop(mut self, clock: &impl Clock) {
        // Once it has been waited for, its number can belong to another process.
        if self.mode.child.id().is_some() {
            // It has nothing to save, so it gets no time to end by itself.
            self.mode.end_now(Duration::ZERO, clock).await;
        }
        // On Linux only the sandbox around it has been waited for. What the program writes to closes
        // with its own end.
        self.errors.end(clock).await;
    }
}

fn status_pipe() -> io::Result<(Receiver, PipeWriter)> {
    let (reader, writer) = io::pipe()?;
    Ok((Receiver::from_owned_fd(reader.into())?, writer))
}

/// What the hidden mode writes until its end of the pipe closes, which the start of the program
/// does. Nothing when it ended before it had tried its sandbox.
async fn all_it_said(status: &mut Receiver) -> String {
    let mut said = Vec::new();
    // What was read before a failure is not the whole line, and so no line at all.
    let _ = status.take(MOST_SAID).read_to_end(&mut said).await;
    String::from_utf8_lossy(&said).into_owned()
}

/// Keeps the end of what the program writes.
fn last_words(mode: &mut EntryProcess) -> KeptOutput {
    let errors = mode.child.stderr.take();
    let errors = errors.expect("the mode was started with its errors on a pipe");
    KeptOutput::end_of(errors, MOST_LAST_WORDS, Mask::default())
}
