//! The process that runs a model file on this machine, in a sandbox that keeps it from the
//! network and from the user's files.
//!
//! A model file comes from a stranger, and the program that reads it is large. So the program
//! gets what it needs for its work and nothing else, and Halter talks to it over a Unix socket.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

use crate::clock::Clock;
use crate::grant::Mask;
use crate::sandbox::kept_output::KeptOutput;
use crate::sandbox::model_sandbox::{in_bubblewrap, under_seatbelt};
use crate::sandbox::session_sandbox::SandboxProgram;
use crate::tool::shell::entry_process::EntryProcess;

/// How long the program may take until it has tried its sandbox.
const START_LIMIT: Duration = Duration::from_secs(20);

/// The most bytes that the hidden mode may say about its sandbox.
const MOST_SAID: u64 = 4096;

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
    /// A run of `program` with the model in `files`, the first part first, and with `folder` as
    /// the only place it may write.
    ///
    /// The program sees every file in its own folder, so nothing else belongs there. Fails when one
    /// of the paths is not there, or when `folder` lies so deep that a socket in it could not be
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
        self.folder.join("model.sock")
    }
}

impl ModelFile {
    fn at(path: &Path) -> io::Result<ModelFile> {
        let real = path.canonicalize()?;
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        // The file's own folder is real, and only its last name can still be a link.
        let folder = std::path::absolute(path)?;
        let shown = folder_of(&folder)?.canonicalize()?.join(name);
        Ok(ModelFile { shown, real })
    }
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

impl ModelProcess {
    /// Starts `run` in the sandbox that `sandbox` builds, with an empty environment but for the
    /// folder it may write to.
    ///
    /// Inside the sandbox, and before the program itself, the halter binary tries to connect to a
    /// port of this machine and to read `outside`, a file that Halter can read and the program
    /// must not. When either works, the program is not started. When this returns, the program has
    /// been started and may still be reading its model. Nothing is left running after an error, or
    /// when the future is dropped.
    pub async fn start(
        sandbox: &SandboxProgram,
        run: &ModelRun,
        outside: &Path,
        clock: &impl Clock,
    ) -> Result<ModelProcess, ModelStartError> {
        let not_ready = |error: io::Error| ModelStartError::NotReady(error.to_string());
        // What Halter can't open says nothing when the program can't open it either.
        File::open(outside).map_err(not_ready)?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(not_ready)?;
        let attempts = OpenAttempts {
            port: listener.local_addr().map_err(not_ready)?.port(),
            file: outside,
        };
        // macOS knows a file by its real path.
        let mut command = match sandbox {
            SandboxProgram::Bubblewrap { program, entry, .. } => {
                let entry = entry.canonicalize().map_err(not_ready)?;
                in_bubblewrap(program, &entry, run, &attempts)
            }
            SandboxProgram::Seatbelt { entry } => {
                let entry = entry.canonicalize().map_err(not_ready)?;
                under_seatbelt(&entry, run, &attempts)
            }
        };
        let environment =
            ["HOME", "TMPDIR"].map(|name| (OsString::from(name), run.folder.clone().into()));
        let mut mode = EntryProcess::start_with(&mut command, &environment)
            .map_err(ModelStartError::NotStarted)?;
        let could = tokio::select! {
            could = what_it_could(&mut mode) => could,
            () = clock.sleep(START_LIMIT) => {
                mode.end_now(Duration::ZERO, clock).await;
                let limit = START_LIMIT.as_secs();
                let problem = format!("it said nothing for {limit} seconds");
                return Err(ModelStartError::NotStarted(problem));
            }
        };
        match could.as_deref() {
            Some("") => {}
            Some(could) => {
                mode.end_now(Duration::ZERO, clock).await;
                return Err(ModelStartError::DoesNotHold(could.to_owned()));
            }
            None => return Err(ModelStartError::NotStarted(mode.why_it_ended().await)),
        }
        let errors = last_words(&mut mode);
        Ok(ModelProcess { mode, errors })
    }

    /// Waits until the program has ended by itself, and gives its last words. They can hold
    /// anything the model file led it to write. Dropping the future changes nothing, and it can
    /// be asked again.
    pub async fn ended(&mut self, clock: &impl Clock) -> String {
        // The wait fails only for a process that has been waited for already.
        let _ = self.mode.child.wait().await;
        self.mode.end_what_is_left().await;
        self.errors.end(clock).await.text
    }

    /// Stops the program. When this returns, it has ended and its memory is free again, unless the
    /// system takes more than a moment to end it.
    pub async fn stop(mut self, clock: &impl Clock) {
        // It has nothing to save, so it gets no time to end by itself.
        self.mode.end_now(Duration::ZERO, clock).await;
        // On Linux only the sandbox around it has been waited for. What the program writes to closes
        // with its own end.
        self.errors.end(clock).await;
    }
}

/// The one line in which the hidden mode says what it could do that it must not. An empty one
/// means that the sandbox holds, and none that the mode ended before it had tried.
async fn what_it_could(mode: &mut EntryProcess) -> Option<String> {
    let output = mode.child.stdout.take()?;
    // It waits for no input.
    drop(mode.child.stdin.take());
    let mut line = String::new();
    let mut output = BufReader::new(output.take(MOST_SAID));
    output.read_line(&mut line).await.ok()?;
    line.strip_suffix('\n').map(str::to_owned)
}

/// Keeps the end of what the program writes.
fn last_words(mode: &mut EntryProcess) -> KeptOutput {
    let errors = mode.child.stderr.take();
    let errors = errors.expect("the mode was started with its errors on a pipe");
    KeptOutput::end_of(errors, MOST_LAST_WORDS, Mask::default())
}
