//! Opens a file that the user picked for a message.
//!
//! Halter reads it itself, since it can lie where no command may look. So what is opened is checked
//! against the session's hidden paths, and a file is decoded in the process that can reach nothing.

use std::fs::{File, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::clock::Clock;
use crate::file_decoder::{FileDecoder, NotDecoded};
use crate::file_reader::ReadFailure;
use crate::file_reader::request::{FileKind, PdfText, Unreadable, WrittenPicture};
use crate::sandbox::file_rules::FileRules;
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::tool::file_read::{LARGEST_FILE, open_to_read, read_opened};
use crate::viewed::Made;

/// How long reading one file may take. One on a network disk can hang.
const READ_LIMIT: Duration = Duration::from_secs(5);

/// Opens the files that the user picks in one session.
#[derive(Debug)]
pub struct FilePicker<C> {
    decoder: FileDecoder,
    /// The rules whose hidden paths no file may lie in. None in a container that is the boundary.
    rules: Option<FileRules>,
    workspace: PathBuf,
    clock: C,
}

/// A picture or a PDF that goes with the next message, in memory until then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    /// The file, as the user named it.
    pub(crate) name: String,
    /// Where it is, with links followed, or none for a picture that came without its file.
    pub(crate) place: Option<PathBuf>,
    /// Its bytes.
    pub(crate) bytes: Vec<u8>,
    /// What the model is to see of it.
    pub(crate) made: Made,
}

/// What a picked file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked<'a> {
    /// A picture.
    Picture(&'a WrittenPicture),
    /// A PDF.
    Pdf(&'a PdfText),
}

/// Why a file can't go with a message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotPicked {
    /// It is neither a picture nor a PDF that Halter reads. The model can open it by its path.
    #[error("this is no picture or PDF that Halter reads")]
    AnotherKind(FileKind),
    /// It lies in a hidden path, which is this one with links followed.
    #[error("{} is hidden from the agent", .0.display())]
    Hidden(PathBuf),
    /// It could not be read or decoded, for this reason.
    #[error("{0}")]
    NotRead(String),
}

impl PickedFile {
    /// The picture named `name` at `place`, of which the model sees `picture`. Its bytes are `shown`,
    /// and stand for those of the file too.
    pub fn picture(
        name: &str,
        place: &Path,
        picture: WrittenPicture,
        shown: Vec<u8>,
    ) -> PickedFile {
        PickedFile {
            name: name.to_owned(),
            place: Some(place.to_path_buf()),
            bytes: shown.clone(),
            made: Made::Picture {
                picture,
                bytes: shown,
            },
        }
    }

    /// The PDF named `name` at `place` with the bytes `bytes`, of which the model reads `words`.
    pub fn pdf(name: &str, place: &Path, bytes: Vec<u8>, text: PdfText, words: &str) -> PickedFile {
        PickedFile {
            name: name.to_owned(),
            place: Some(place.to_path_buf()),
            bytes,
            made: Made::Text {
                text,
                words: words.to_owned(),
            },
        }
    }

    /// The file, as the user named it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Where it is, with links followed, or none for a picture that came without its file.
    pub fn place(&self) -> Option<&Path> {
        self.place.as_deref()
    }

    /// How many bytes it has.
    pub fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    /// What it is.
    pub fn what(&self) -> Picked<'_> {
        match &self.made {
            Made::Picture { picture, .. } => Picked::Picture(picture),
            Made::Text { text, .. } => Picked::Pdf(text),
        }
    }
}

impl<C: Clock> FilePicker<C> {
    /// Opens files for the session in `session_folder` that runs in `sandbox`. A relative path
    /// starts from the workspace.
    pub fn sandboxed(sandbox: &SessionSandbox, session_folder: &Path, clock: C) -> FilePicker<C> {
        FilePicker {
            decoder: FileDecoder::sandboxed(sandbox, session_folder),
            workspace: sandbox.rules().workspace.clone(),
            rules: Some(sandbox.rules().clone()),
            clock,
        }
    }

    /// Opens files for a session in a container that is the boundary, where the halter binary is at
    /// `entry`. Nothing is hidden there.
    pub fn outside(
        entry: &Path,
        workspace: &Path,
        session_folder: &Path,
        clock: C,
    ) -> FilePicker<C> {
        FilePicker {
            decoder: FileDecoder::outside(entry, session_folder),
            workspace: workspace.to_path_buf(),
            rules: None,
            clock,
        }
    }

    /// Reads and decodes the file at `path`, which the user named `name`.
    ///
    /// A link is followed, and what counts is where the opened file lies: a path that is changed
    /// while this looks leads to no hidden file. Dropping the future gives the file up. A read that
    /// hangs on a network disk then goes on by itself, and changes nothing.
    pub async fn pick(&self, name: &str, path: &Path) -> Result<PickedFile, NotPicked> {
        let path = self.workspace.join(path);
        let rules = self.rules.clone();
        let read = self.in_time(move || read_shown(&path, rules.as_ref()));
        let (place, bytes) = read.await??;
        self.decoded(name, Some(place), bytes).await
    }

    /// Decodes a picture that came without its file, from the clipboard or an editor, with the bytes
    /// `bytes`, which goes by `name` in the message. One larger than the largest file is refused.
    /// Dropping the future stops the decoding.
    pub async fn pick_from_memory(
        &self,
        name: &str,
        bytes: Vec<u8>,
    ) -> Result<PickedFile, NotPicked> {
        if bytes.len() as u64 > LARGEST_FILE {
            let most = LARGEST_FILE / (1024 * 1024);
            return Err(NotPicked::NotRead(format!("it is larger than {most} MB")));
        }
        self.decoded(name, None, bytes).await
    }

    async fn decoded(
        &self,
        name: &str,
        place: Option<PathBuf>,
        bytes: Vec<u8>,
    ) -> Result<PickedFile, NotPicked> {
        let decoded = self.decoder.decode(None, None, &bytes, &self.clock).await;
        let made = decoded.map_err(|problem| self.not_picked(&problem))?;
        Ok(PickedFile {
            name: name.to_owned(),
            place,
            bytes,
            made,
        })
    }

    /// Whether there is a file at `path`, with links followed. It is not opened, so this says nothing
    /// of whether it can be picked. A disk that doesn't answer in time is a failure.
    pub async fn finds(&self, path: &Path) -> Result<bool, NotPicked> {
        let path = self.workspace.join(path);
        self.in_time(move || path.is_file()).await
    }

    /// What `work` gives on a file, which goes on by itself when it takes too long.
    async fn in_time<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, NotPicked> {
        tokio::select! {
            biased;
            done = tokio::task::spawn_blocking(work) => {
                done.map_err(|error| NotPicked::NotRead(error.to_string()))
            }
            () = self.clock.sleep(READ_LIMIT) => {
                let seconds = READ_LIMIT.as_secs();
                Err(NotPicked::NotRead(format!(
                    "opening this file took more than {seconds} seconds"
                )))
            }
        }
    }

    /// Whether the file at `path` lies in a hidden place, links followed, so that it can't be picked.
    pub fn hides(&self, path: &Path) -> bool {
        let rules = self.rules.as_ref();
        rules.is_some_and(|rules| rules.hides(&self.workspace.join(path)))
    }

    fn not_picked(&self, problem: &NotDecoded) -> NotPicked {
        match problem {
            NotDecoded::Unreadable(
                Unreadable::NotAPicture { kind } | Unreadable::NotAPdf { kind },
            ) => NotPicked::AnotherKind(*kind),
            NotDecoded::Unreadable(
                Unreadable::Damaged { .. }
                | Unreadable::Unsupported { .. }
                | Unreadable::TooLarge { .. }
                | Unreadable::Locked
                | Unreadable::NoSuchPage { .. }
                | Unreadable::EmptyRegion { .. },
            )
            | NotDecoded::NotRead(
                ReadFailure::NoAnswer(_)
                | ReadFailure::TimedOut
                | ReadFailure::OutOfMemory
                | ReadFailure::MemoryNotSeen
                | ReadFailure::TooLong
                | ReadFailure::NotStarted(_),
            )
            | NotDecoded::NotChecked(_)
            | NotDecoded::RegionOfNoPage
            | NotDecoded::AnotherAnswer => {
                NotPicked::NotRead(self.decoder.cleaned(&problem.to_string()))
            }
        }
    }
}

/// Where the file at `path` lies and its bytes, unless `rules` hide the place.
fn read_shown(path: &Path, rules: Option<&FileRules>) -> Result<(PathBuf, Vec<u8>), NotPicked> {
    let file = open_to_read(path).map_err(NotPicked::NotRead)?;
    let place = place_of(&file).map_err(|error| NotPicked::NotRead(error.to_string()))?;
    // Where a file was deleted or replaced since, its place is no longer a name that a rule knows.
    if !is_at(&file, &place) {
        return Err(NotPicked::NotRead(
            "it was moved or replaced while it was opened. Try again".to_owned(),
        ));
    }
    if rules.is_some_and(|rules| rules.hides(&place)) {
        return Err(NotPicked::Hidden(place));
    }
    let bytes = read_opened(file).map_err(NotPicked::NotRead)?;
    Ok((place, bytes))
}

/// Whether `place` leads to the opened `file`.
fn is_at(file: &File, place: &Path) -> bool {
    let same = |opened: &Metadata, there: &Metadata| {
        (opened.dev(), opened.ino()) == (there.dev(), there.ino())
    };
    let there = std::fs::symlink_metadata(place);
    file.metadata()
        .and_then(|opened| Ok(same(&opened, &there?)))
        .unwrap_or(false)
}

/// Where an opened file lies, as the system knows it.
#[cfg(target_os = "linux")]
fn place_of(file: &File) -> io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

/// Where an opened file lies, as the system knows it.
#[cfg(target_os = "macos")]
fn place_of(file: &File) -> io::Result<PathBuf> {
    let mut place = PathBuf::new();
    nix::fcntl::fcntl(file, nix::fcntl::FcntlArg::F_GETPATH(&mut place))?;
    Ok(place)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_file_that_is_replaced_or_deleted_once_it_is_open_is_no_longer_at_its_place() {
        let folder = std::env::temp_dir().join(format!("halter-picked-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let path = fs::canonicalize(&folder).unwrap().join("scan.pdf");
        let is_there = |file: &File| is_at(file, &place_of(file).unwrap());
        fs::write(&path, "first").unwrap();
        let first = File::open(&path).unwrap();
        assert_eq!(place_of(&first).unwrap(), path);
        let before = is_there(&first);

        fs::write(folder.join("new"), "second").unwrap();
        fs::rename(folder.join("new"), &path).unwrap();
        let second = File::open(&path).unwrap();
        let replaced = is_there(&first) || is_at(&first, &path);
        fs::remove_file(&path).unwrap();
        let deleted = is_there(&second);
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!((before, replaced, deleted), (true, false, false));
    }
}
