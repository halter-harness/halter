//! Downloads the files of an open model, and goes on where an earlier download stopped.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::panic::resume_unwind;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::file_lock::FileLock;
use halter_core::sha256::hex;
use reqwest::Response;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::hugging_face::{HubFiles, RepositoryFile};
use crate::remote_files::FileRefusal;

/// What stays free on the disk, in bytes. A Mac with less than this slows down and can't update.
pub const KEPT_FREE: u64 = 10_000_000_000;

/// How long the server may send nothing before the connection counts as broken.
const SILENT_FOR: Duration = Duration::from_secs(60);

/// The first wait before trying again. Each further one is twice as long, up to the longest.
const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// How often to look how far another session's download is.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// How much is written or read at a time, off the threads that draw the screen.
const AT_ONCE: usize = 4 * 1024 * 1024;

/// What to download: files of one exact version of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WantedModel {
    /// The model's id on Hugging Face.
    pub id: String,
    /// The version of the repository.
    pub commit: String,
    /// The files. There is more than one when the model is split.
    pub files: Vec<RepositoryFile>,
}

/// How far a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    /// How many bytes are on the disk, those of an earlier download included.
    pub done: u64,
    /// How many bytes the model has.
    pub total: u64,
    /// What it is doing.
    pub stage: DownloadStage,
}

/// What a download is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadStage {
    /// Bytes are coming in.
    Downloading,
    /// The server can't be reached or is busy. Halter tries again by itself.
    WaitingForTheServer,
    /// Another session of Halter downloads the same files, and this one goes by its progress.
    InAnotherSession,
    /// All of a file is here, and its checksum is being computed.
    Checking,
}

/// Why a download stopped. Apart from a wrong checksum, what is on the disk stays, and the next
/// download goes on from there.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelDownloadError {
    /// The files are for accounts that accepted the model's terms on its page.
    #[error("the files need a Hugging Face key whose account accepted the model's terms")]
    NotAllowed,
    /// Hugging Face answered with a status that trying again won't change.
    #[error("Hugging Face answered with status {0}")]
    Status(u16),
    /// The server's certificate isn't trusted, so nothing was sent or read.
    #[error("the certificate of the download server isn't trusted: {0}")]
    Certificate(String),
    /// The server has a file of another size than Hugging Face lists, such as the page of a proxy.
    #[error("the server gave a file of another size than Hugging Face lists")]
    OtherSize,
    /// The site led to an address that isn't encrypted, or on and on.
    #[error("Hugging Face led to an address that Halter doesn't download from")]
    UnsafeRedirect,
    /// The disk would have less left than Halter keeps free.
    #[error("the disk needs {missing} more bytes of free space")]
    NoSpace {
        /// How many bytes have to be freed.
        missing: u64,
    },
    /// The file isn't the one that Hugging Face lists. It was deleted.
    #[error("the checksum of {path} is wrong, so the file was deleted")]
    WrongChecksum {
        /// Its path in the repository.
        path: String,
    },
    /// Another session downloads them.
    #[error("another window of Halter downloads it")]
    InAnotherSession,
    /// A file or folder of the download could not be read or written.
    #[error("the files of the download can't be written: {0}")]
    Disk(String),
}

/// The folder that holds the models Halter downloaded.
#[derive(Debug, Clone)]
pub struct ModelFolder {
    path: PathBuf,
    free_space: fn(&Path) -> io::Result<u64>,
}

/// The space that is free for this user on the disk that holds `path`, in bytes.
pub fn free_space(path: &Path) -> io::Result<u64> {
    let disk = rustix::fs::statvfs(path)?;
    Ok(disk.f_bavail.saturating_mul(disk.f_frsize))
}

impl ModelFolder {
    /// The folder at `path`, which is made by the first download. `free_space` tells what is free on
    /// its disk.
    pub fn new(path: PathBuf, free_space: fn(&Path) -> io::Result<u64>) -> ModelFolder {
        ModelFolder { path, free_space }
    }

    /// Whether every one of `files` is one that Halter downloaded to this folder. A file that the user
    /// put here lies in no folder of a repository's version.
    pub fn holds(&self, files: &[PathBuf]) -> bool {
        files.iter().all(|file| self.is_downloaded(file))
    }

    fn is_downloaded(&self, file: &Path) -> bool {
        let Ok(inside) = file.strip_prefix(&self.path) else {
            return false;
        };
        let mut steps = inside.components();
        let commit = steps.clone().nth(2).map(Component::as_os_str);
        let is_commit = commit.and_then(OsStr::to_str).is_some_and(|commit| {
            commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        is_commit
            && steps.clone().count() > 3
            && steps.all(|step| matches!(step, Component::Normal(_)))
    }

    /// Deletes `files`, finished or not, with the folders that are empty after it, and gives how many
    /// bytes they took. A file that isn't there is no failure, so a call after a kill deletes the rest.
    ///
    /// Fails when one of them isn't [held](ModelFolder::holds) here, before anything is deleted, or while
    /// another session downloads them.
    pub fn delete(&self, files: &[PathBuf]) -> Result<u64, ModelDownloadError> {
        if !self.holds(files) {
            return Err(ModelDownloadError::Disk(
                "one of them is not in Halter's folder".to_owned(),
            ));
        }
        let first = files
            .first()
            .filter(|file| file.parent().is_some_and(Path::is_dir));
        let lock = first.map(|file| file.with_added_extension("lock"));
        let taken = match &lock {
            Some(lock) => Some(
                FileLock::try_take(lock)
                    .map_err(|error| disk(&error))?
                    .ok_or(ModelDownloadError::InAnotherSession)?,
            ),
            None => None,
        };
        let mut bytes = 0;
        for file in files {
            for file in [file, &unfinished(file)] {
                let size = size_of(file).map_err(|error| disk(&error))?;
                if let Some(size) = size {
                    fs::remove_file(file).map_err(|error| disk(&error))?;
                    bytes += size;
                }
            }
        }
        if let Some(lock) = &lock {
            fs::remove_file(lock).map_err(|error| disk(&error))?;
        }
        drop(taken);
        for file in files {
            for folder in file.ancestors().skip(1) {
                // One that holds something else stays, and so does the folder of all the models.
                if folder == self.path || fs::remove_dir(folder).is_err() {
                    break;
                }
            }
        }
        Ok(bytes)
    }

    /// Where the finished file `file` of `model` is.
    pub fn place_of(&self, model: &WantedModel, file: &RepositoryFile) -> PathBuf {
        self.home_of(model).join(&file.path)
    }

    /// How many bytes of `model` are on the disk, finished or not.
    pub fn kept(&self, model: &WantedModel) -> u64 {
        let files = model.files.iter().map(|file| {
            let place = self.place_of(model, file);
            if is_whole(&place, file) {
                return file.bytes;
            }
            // One that can't be read stops the download itself, and is as good as missing here.
            let kept = size_of(&unfinished(&place)).ok().flatten();
            kept.unwrap_or(0)
        });
        files.fold(0, u64::saturating_add)
    }

    fn home_of(&self, model: &WantedModel) -> PathBuf {
        self.path.join(&model.id).join(&model.commit)
    }

    /// Downloads the files of `model` that aren't here yet, and tells `progress` how far it is.
    /// Every returned path is of a whole file whose checksum is the one Hugging Face lists.
    ///
    /// A broken connection is no failure: it waits and goes on from the same byte, for as long as
    /// it takes. Only one session downloads a model, and another waits for it here.
    /// Dropping the future stops the download and keeps what is on the disk, and so does a kill.
    pub async fn download(
        &self,
        model: &WantedModel,
        from: &HubFiles,
        clock: &impl Clock,
        progress: &watch::Sender<DownloadProgress>,
    ) -> Result<Vec<PathBuf>, ModelDownloadError> {
        let download = Download {
            folder: self,
            model,
            from,
            clock,
            progress,
        };
        let lock = Arc::new(download.lock().await?);
        let mut places = Vec::new();
        for file in &model.files {
            let place = self.place_of(model, file);
            if !is_whole(&place, file) {
                download.fetch(file, &place, &lock).await?;
            }
            places.push(place);
        }
        Ok(places)
    }
}

/// A download that is running.
struct Download<'a, C> {
    folder: &'a ModelFolder,
    model: &'a WantedModel,
    from: &'a HubFiles,
    clock: &'a C,
    progress: &'a watch::Sender<DownloadProgress>,
}

/// A file that isn't whole yet. It holds the lock too, so that no other session can write to the file
/// while a last write of this one is still going on.
struct Unfinished {
    file: File,
    lock: Arc<FileLock>,
}

impl<C: Clock> Download<'_, C> {
    /// Waits until no other session downloads the same files. Each size of a model has its own lock.
    async fn lock(&self) -> Result<FileLock, ModelDownloadError> {
        let Some(first) = self.model.files.first() else {
            return Err(ModelDownloadError::Disk("no file is wanted".to_owned()));
        };
        let place = self.folder.place_of(self.model, first);
        if let Some(parent) = place.parent() {
            make_folder(parent).map_err(|error| disk(&error))?;
        }
        let path = place.with_added_extension("lock");
        loop {
            if let Some(lock) = FileLock::try_take(&path).map_err(|error| disk(&error))? {
                return Ok(lock);
            }
            self.tell(DownloadStage::InAnotherSession);
            self.clock.sleep(LOOK_AGAIN).await;
        }
    }

    /// Downloads `file` to `place`.
    async fn fetch(
        &self,
        file: &RepositoryFile,
        place: &Path,
        lock: &Arc<FileLock>,
    ) -> Result<(), ModelDownloadError> {
        let unfinished = unfinished(place);
        if let Some(parent) = place.parent() {
            make_folder(parent).map_err(|error| disk(&error))?;
        }
        let mut wait = FIRST_WAIT;
        loop {
            let had = kept_of(&unfinished)?;
            if had >= file.bytes {
                break;
            }
            self.check_space()?;
            self.tell(DownloadStage::Downloading);
            match self.receive(file, &unfinished, had, lock).await {
                Ok(()) => {}
                Err(Stop::NotNow) => {
                    if kept_of(&unfinished)? > had {
                        wait = FIRST_WAIT;
                    }
                    self.tell(DownloadStage::WaitingForTheServer);
                    self.clock.sleep(wait).await;
                    wait = (wait * 2).min(LONGEST_WAIT);
                }
                Err(Stop::Failed(error)) => return Err(error),
            }
        }
        self.finish(file, &unfinished, place, lock).await
    }

    /// Adds what the server sends to `unfinished`, which holds the first `had` bytes of `file`.
    async fn receive(
        &self,
        file: &RepositoryFile,
        unfinished: &Path,
        had: u64,
        lock: &Arc<FileLock>,
    ) -> Result<(), Stop> {
        let (id, commit) = (&self.model.id, &self.model.commit);
        let opening = self.from.open(id, commit, file, had);
        let opened = self.in_time(opening).await?.map_err(Stop::from)?;
        let mut written = Unfinished {
            file: open(unfinished)?,
            lock: Arc::clone(lock),
        };
        let mut response = opened.response;
        // A server that can't begin part way sends again what is here already.
        let mut skip = had - opened.from;
        let mut gathered = Vec::with_capacity(AT_ONCE);
        loop {
            // What came before the connection broke is kept as well.
            let piece = self.gather(&mut response, &mut skip, &mut gathered).await;
            let goes_on = matches!(piece, Ok(1..));
            if goes_on && gathered.len() < AT_ONCE {
                continue;
            }
            written = written.with(std::mem::take(&mut gathered)).await?;
            self.tell(DownloadStage::Downloading);
            if !goes_on {
                // The answer said how long it is, so one that ends early is a failure here.
                return piece.map(|_| ());
            }
            self.check_space()?;
        }
    }

    /// Adds the next bytes of `response` after the first `skip` to `gathered` and returns how many came,
    /// which is none at the end.
    async fn gather(
        &self,
        response: &mut Response,
        skip: &mut u64,
        gathered: &mut Vec<u8>,
    ) -> Result<usize, Stop> {
        let had = gathered.len();
        loop {
            let piece = self.in_time(response.chunk()).await?;
            let Some(piece) = piece.map_err(|_| Stop::NotNow)? else {
                return Ok(0);
            };
            let skipped = usize::try_from(*skip).map_or(piece.len(), |skip| skip.min(piece.len()));
            *skip -= skipped as u64;
            gathered.extend_from_slice(&piece[skipped..]);
            if gathered.len() > had {
                return Ok(gathered.len() - had);
            }
        }
    }

    /// What `answer` gives, unless the server is silent for too long.
    async fn in_time<T>(&self, answer: impl Future<Output = T>) -> Result<T, Stop> {
        tokio::select! {
            biased;
            answer = answer => Ok(answer),
            () = self.clock.sleep(SILENT_FOR) => Err(Stop::NotNow),
        }
    }

    /// Checks the whole file at `unfinished` and gives it its own name.
    async fn finish(
        &self,
        file: &RepositoryFile,
        unfinished: &Path,
        place: &Path,
        lock: &Arc<FileLock>,
    ) -> Result<(), ModelDownloadError> {
        self.tell(DownloadStage::Checking);
        if checksum(unfinished).await.map_err(|error| disk(&error))? != file.sha256 {
            fs::remove_file(unfinished).map_err(|error| disk(&error))?;
            let path = file.path.clone();
            return Err(ModelDownloadError::WrongChecksum { path });
        }
        let (from, to) = (unfinished.to_owned(), place.to_owned());
        let lock = Arc::clone(lock);
        let renamed = off_the_screen(move || {
            // The finished name is a promise, so the bytes have to outlast a power cut first.
            let renamed = File::open(&from)
                .and_then(|file| file.sync_all())
                .and_then(|()| fs::rename(&from, &to));
            drop(lock);
            renamed
        });
        renamed.await.map_err(|error| disk(&error))
    }

    /// Fails when the rest of the model would leave too little free on the disk.
    fn check_space(&self) -> Result<(), ModelDownloadError> {
        let home = self.folder.home_of(self.model);
        let free = (self.folder.free_space)(&home).map_err(|error| disk(&error))?;
        let left = self
            .model
            .total()
            .saturating_sub(self.folder.kept(self.model));
        let missing = left.saturating_add(KEPT_FREE).saturating_sub(free);
        if missing > 0 {
            return Err(ModelDownloadError::NoSpace { missing });
        }
        Ok(())
    }

    fn tell(&self, stage: DownloadStage) {
        let total = self.model.total();
        self.progress.send_replace(DownloadProgress {
            done: self.folder.kept(self.model).min(total),
            total,
            stage,
        });
    }
}

impl WantedModel {
    /// The size of all its files together.
    pub fn total(&self) -> u64 {
        let sizes = self.files.iter().map(|file| file.bytes);
        sizes.fold(0, u64::saturating_add)
    }
}

/// Why no more bytes came.
enum Stop {
    /// It can go on later.
    NotNow,
    Failed(ModelDownloadError),
}

impl From<ModelDownloadError> for Stop {
    fn from(error: ModelDownloadError) -> Stop {
        Stop::Failed(error)
    }
}

impl From<FileRefusal> for Stop {
    fn from(refusal: FileRefusal) -> Stop {
        Stop::Failed(match refusal {
            FileRefusal::NotNow => return Stop::NotNow,
            FileRefusal::NotAllowed => ModelDownloadError::NotAllowed,
            FileRefusal::UnsafeRedirect => ModelDownloadError::UnsafeRedirect,
            FileRefusal::Certificate(message) => ModelDownloadError::Certificate(message),
            FileRefusal::OtherSize => ModelDownloadError::OtherSize,
            FileRefusal::Status(status) => ModelDownloadError::Status(status),
        })
    }
}

impl Unfinished {
    /// The file with `bytes` added at its end.
    async fn with(self, bytes: Vec<u8>) -> Result<Unfinished, ModelDownloadError> {
        let written = off_the_screen(move || {
            let Unfinished { mut file, lock } = self;
            file.write_all(&bytes)?;
            Ok(Unfinished { file, lock })
        });
        written.await.map_err(|error| disk(&error))
    }
}

/// Opens the unfinished file at `path` to add to it.
fn open(path: &Path) -> Result<File, ModelDownloadError> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| disk(&error))
}

/// The name of the file at `place` while it isn't whole.
fn unfinished(place: &Path) -> PathBuf {
    place.with_added_extension("part")
}

/// The size of the file at `path`, or none when nothing is there. What is no file of its own, such as a
/// link, is a failure.
fn size_of(path: &Path) -> io::Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Ok(Some(found.len())),
        Ok(_) => Err(io::Error::other(format!("{} is no file", path.display()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// How many bytes of a file are at `unfinished`, from which a download goes on.
fn kept_of(unfinished: &Path) -> Result<u64, ModelDownloadError> {
    let size = size_of(unfinished).map_err(|error| disk(&error))?;
    Ok(size.unwrap_or(0))
}

/// Whether all of `file` is at `place`, where only a file that was checked gets.
fn is_whole(place: &Path, file: &RepositoryFile) -> bool {
    size_of(place).is_ok_and(|size| size == Some(file.bytes))
}

fn make_folder(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// The SHA-256 checksum of the file at `path`. It is read piece by piece, so that dropping the future
/// stops the work.
pub async fn checksum(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    loop {
        let (read, rest, so_far) = off_the_screen(move || {
            let mut bytes = Vec::with_capacity(AT_ONCE);
            let read = Read::by_ref(&mut file)
                .take(AT_ONCE as u64)
                .read_to_end(&mut bytes)?;
            hash.update(&bytes);
            Ok((read, file, hash))
        })
        .await?;
        (file, hash) = (rest, so_far);
        if read == 0 {
            return Ok(hex(&hash.finalize()));
        }
    }
}

/// Does `work` on a thread that may wait for the disk.
async fn off_the_screen<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(done) => done,
        Err(error) => resume_unwind(error.into_panic()),
    }
}

fn disk(error: &io::Error) -> ModelDownloadError {
    ModelDownloadError::Disk(error.to_string())
}
