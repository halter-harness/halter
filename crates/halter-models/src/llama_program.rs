//! Gets the program that runs open models: one exact build of llama.cpp, from its makers' own
//! releases, held to a checksum that is written here.

use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::file_lock::FileLock;
use halter_core::server_url::ServerUrl;
use halter_core::sha256::sha256_hex;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::remote_files::{FileRefusal, RemoteFiles};
use crate::setup_error::SetupError;

/// The build, as its makers name it. A new one gets new sizes and checksums below, and another
/// look at what its sandbox has to allow.
const BUILD: &str = "b13435";

/// The site with the releases.
const SITE: &str = "https://github.com";

/// The program in the archive that Halter starts.
const PROGRAM: &str = "llama-server";

/// How long the server may send nothing.
const SILENCE: Duration = Duration::from_secs(60);

/// How often it is looked whether another session has got the program.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// The archive with the program for one kind of machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramArchive {
    /// Its name in the release.
    pub name: String,
    /// Its size.
    pub bytes: u64,
    /// Its checksum.
    pub sha256: String,
}

/// Why the program is not there.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProgramError {
    /// The server could not be reached, or it stopped sending.
    #[error("llama.cpp could not be downloaded: github.com could not be reached")]
    Unreachable,
    /// The server's certificate isn't trusted, for this reason.
    #[error("llama.cpp could not be downloaded: {0}")]
    Certificate(String),
    /// The server gave something other than the archive.
    #[error("llama.cpp could not be downloaded: {0}")]
    Refused(String),
    /// The archive is not the one that was built, so nothing of it was used.
    #[error("the download of llama.cpp has another checksum than Halter expects, and was not used")]
    WrongChecksum,
    /// The archive could not be unpacked or saved.
    #[error("llama.cpp could not be saved: {0}")]
    NotSaved(String),
}

impl ProgramArchive {
    /// The archive for the machine that this binary is built for, or none where Halter runs no
    /// models. The one for Linux uses a graphics card through Vulkan, and the processor where
    /// there is no card.
    pub fn for_this_machine() -> Option<ProgramArchive> {
        let (system, bytes, sha256) = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            (
                "macos-arm64",
                17_775_148,
                "b8fc9481304339d3cc5f65765c15a586ac23685a889e7f1c0d72a2e3218240b4",
            )
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            (
                "ubuntu-vulkan-x64",
                29_285_949,
                "ee501b9984abf969c13f98bf05b71046f8d15020fcf7049af11bc17769afc2e4",
            )
        } else {
            return None;
        };
        Some(ProgramArchive {
            name: format!("llama-{BUILD}-bin-{system}.tar.gz"),
            bytes,
            sha256: sha256.to_owned(),
        })
    }
}

/// Where the program comes from.
#[derive(Debug, Clone)]
pub struct ProgramSource {
    site: RemoteFiles,
    archive: ProgramArchive,
}

impl ProgramSource {
    /// The makers' own releases.
    pub fn new(archive: ProgramArchive) -> Result<ProgramSource, SetupError> {
        let site = RemoteFiles::new(SITE, None)?;
        Ok(ProgramSource { site, archive })
    }

    /// A server at `address` that answers as theirs does.
    pub fn at(address: &ServerUrl, archive: ProgramArchive) -> Result<ProgramSource, SetupError> {
        let site = RemoteFiles::new(address.as_str(), None)?;
        Ok(ProgramSource { site, archive })
    }

    /// Where this build of the program is in `folder` once it was downloaded.
    pub fn program_in(folder: &Path) -> PathBuf {
        folder.join(BUILD).join(PROGRAM)
    }

    /// The path of the program in `folder`, which is made when missing. The program is downloaded
    /// first when this build of it isn't there yet.
    ///
    /// While another session of Halter gets it, this waits for that. The build has a folder of its
    /// own, which appears only once all of it is there, so after a failure, a kill or a dropped
    /// future the next call begins again, as it does when the program is missing from it. Nothing else in `folder` is changed.
    pub async fn get(&self, folder: &Path, clock: &impl Clock) -> Result<PathBuf, ProgramError> {
        let place = folder.join(BUILD);
        let program = ProgramSource::program_in(folder);
        if program.is_file() {
            return Ok(program);
        }
        make_folder(folder).map_err(|error| not_saved(&error))?;
        let _lock = loop {
            let lock = FileLock::try_take(&folder.join("lock"));
            if let Some(lock) = lock.map_err(|error| not_saved(&error))? {
                break lock;
            }
            clock.sleep(LOOK_AGAIN).await;
        };
        if program.is_file() {
            return Ok(program);
        }
        let archive = self.download(clock).await?;
        let unfinished = folder.join(format!("{BUILD}.part"));
        unpack(&archive, &unfinished)
            .await
            // Without the program it is of no use, and nothing can take the place of a full folder.
            .and_then(|()| remove(&place))
            .and_then(|()| fs::rename(&unfinished, &place))
            .map_err(|error| not_saved(&error))?;
        Ok(program)
    }

    /// Downloads the archive and holds it to its checksum.
    async fn download(&self, clock: &impl Clock) -> Result<Vec<u8>, ProgramError> {
        let release = ["ggml-org", "llama.cpp", "releases", "download", BUILD];
        let name = self.archive.name.as_str();
        let url = self.site.address(release.into_iter().chain([name]));
        let opened = self.site.open(url, self.archive.bytes, 0);
        let mut response = in_time(opened, clock).await?.map_err(refused)?.response;
        let mut archive = Vec::new();
        loop {
            let part = in_time(response.chunk(), clock).await?;
            let Some(part) = part.map_err(|_| ProgramError::Unreachable)? else {
                break;
            };
            archive.extend_from_slice(&part);
        }
        if sha256_hex(&archive) == self.archive.sha256 {
            Ok(archive)
        } else {
            Err(ProgramError::WrongChecksum)
        }
    }
}

/// What `answer` gives, unless the server is silent for too long.
async fn in_time<T>(
    answer: impl Future<Output = T>,
    clock: &impl Clock,
) -> Result<T, ProgramError> {
    tokio::select! {
        biased;
        answer = answer => Ok(answer),
        () = clock.sleep(SILENCE) => Err(ProgramError::Unreachable),
    }
}

fn refused(refusal: FileRefusal) -> ProgramError {
    let why = match refusal {
        FileRefusal::NotNow => return ProgramError::Unreachable,
        FileRefusal::Certificate(message) => return ProgramError::Certificate(message),
        FileRefusal::NotAllowed => "github.com refused it".to_owned(),
        FileRefusal::UnsafeRedirect => "github.com led to an address without encryption".to_owned(),
        FileRefusal::OtherSize => "github.com sent a file of another size".to_owned(),
        FileRefusal::Status(status) => format!("github.com answered with status {status}"),
    };
    ProgramError::Refused(why)
}

fn not_saved(error: &io::Error) -> ProgramError {
    ProgramError::NotSaved(error.to_string())
}

fn make_folder(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// Removes `folder` if it is there.
fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Unpacks `archive` into the new folder `into`, without the one folder that everything in the
/// archive lies in. What an earlier try left there is removed.
///
/// The system's `tar` does it, with none of the user's variables but the path of the programs.
/// The checksum has been compared, so the archive holds what its makers put there.
async fn unpack(archive: &[u8], into: &Path) -> io::Result<()> {
    remove(into)?;
    make_folder(into)?;
    let mut tar = Command::new("tar")
        .args(["-xzf", "-", "--strip-components", "1", "-C"])
        .arg(into)
        .env_clear()
        .envs(std::env::var_os("PATH").map(|path| ("PATH", path)))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let input = tar.stdin.take();
    let write = async move {
        if let Some(mut input) = input {
            // A `tar` that stops reading says why on its own.
            let _ = input.write_all(archive).await;
        }
    };
    let ((), ended) = tokio::join!(write, tar.wait_with_output());
    let ended = ended?;
    if !ended.status.success() {
        let said = String::from_utf8_lossy(&ended.stderr).trim().to_owned();
        return Err(io::Error::other(format!("tar failed: {said}")));
    }
    if !into.join(PROGRAM).is_file() {
        return Err(io::Error::other(format!("it holds no {PROGRAM}")));
    }
    // Without this, a loss of power after the rename could leave a program with holes.
    for entry in fs::read_dir(into)? {
        let path = entry?.path();
        if path.is_file() {
            File::open(path)?.sync_all()?;
        }
    }
    Ok(())
}
