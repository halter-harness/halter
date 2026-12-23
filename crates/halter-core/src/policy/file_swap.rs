//! Replaces a file whole, so that a reader finds the old one or the new one and never a part.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The permissions of a file that did not exist before: readable by the user alone.
const NEW_FILE_MODE: u32 = 0o600;

/// The permission that lets the owner of a file write it.
const OWNER_WRITES: u32 = 0o200;

/// New content for a file, written beside it. Dropping it unused removes it.
#[derive(Debug)]
pub(super) struct FileSwap {
    target: PathBuf,
    beside: PathBuf,
}

/// Why the new content did not take the file's place. The file is then as it was.
#[derive(Debug, thiserror::Error)]
pub(super) enum SwapError {
    /// The file no longer holds what it held.
    #[error("another program changed the file")]
    FileChanged,
    /// A step on the disk failed.
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl FileSwap {
    /// Writes `text` beside `target`, which must not be a link, with the permissions `target`
    /// has, and waits until the disk has it. A `target` that its owner may not write is refused.
    pub(super) fn prepare(target: &Path, text: &str) -> io::Result<FileSwap> {
        let mode = match fs::symlink_metadata(target) {
            Ok(metadata) => metadata.permissions().mode() & 0o777,
            Err(error) if error.kind() == ErrorKind::NotFound => NEW_FILE_MODE,
            Err(error) => return Err(error),
        };
        if mode & OWNER_WRITES == 0 {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "it is read-only",
            ));
        }
        let mut beside = target.as_os_str().to_owned();
        beside.push(format!(".{}.new", std::process::id()));
        let swap = FileSwap {
            target: target.to_owned(),
            beside: beside.into(),
        };
        // One that a killed Halter with this number left behind.
        match fs::remove_file(&swap.beside) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(NEW_FILE_MODE)
            .open(&swap.beside)?;
        file.write_all(text.as_bytes())?;
        file.set_permissions(Permissions::from_mode(mode))?;
        file.sync_all()?;
        Ok(swap)
    }

    /// Puts the new content in the file's place, and waits until the disk has the change. `old`
    /// is what the file held when the new content was made from it, or none when it was missing.
    /// When it holds something else by now, it is left alone.
    pub(super) fn put_in_place(self, old: Option<&str>) -> Result<(), SwapError> {
        let now = match fs::read(&self.target) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if now.as_deref() != old.map(str::as_bytes) {
            return Err(SwapError::FileChanged);
        }
        fs::rename(&self.beside, &self.target)?;
        // Without this a power cut could bring the old file back.
        File::open(self.target.parent().unwrap_or(&self.target))?.sync_all()?;
        Ok(())
    }
}

impl Drop for FileSwap {
    fn drop(&mut self) {
        // After a rename there is nothing left to remove, and a file left behind harms nothing.
        let _ = fs::remove_file(&self.beside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder with a file in it, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let folder =
                std::env::temp_dir().join(format!("halter-swap-{name}-{}", std::process::id()));
            // Left over only if an earlier run was killed; a missing folder is fine.
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("file"), "old").unwrap();
            Scratch(folder)
        }

        fn file(&self) -> PathBuf {
            self.0.join("file")
        }

        fn text(&self) -> String {
            fs::read_to_string(self.file()).unwrap()
        }

        fn names(&self) -> usize {
            fs::read_dir(&self.0).unwrap().count()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A folder left in the temporary folder harms nothing.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_file_is_the_old_one_until_the_whole_new_one_takes_its_place() {
        let scratch = Scratch::new("steps");
        let swap = FileSwap::prepare(&scratch.file(), "new").unwrap();
        assert_eq!(scratch.text(), "old");
        assert_eq!(fs::read_to_string(&swap.beside).unwrap(), "new");

        swap.put_in_place(Some("old")).unwrap();
        assert_eq!(scratch.text(), "new");
        assert_eq!(scratch.names(), 1);
    }

    #[test]
    fn what_a_killed_halter_left_behind_does_not_stop_the_next_swap() {
        let scratch = Scratch::new("left");
        std::mem::forget(FileSwap::prepare(&scratch.file(), "a longer text").unwrap());
        assert_eq!(scratch.text(), "old");

        let swap = FileSwap::prepare(&scratch.file(), "new").unwrap();
        swap.put_in_place(Some("old")).unwrap();
        assert_eq!(scratch.text(), "new");
        assert_eq!(scratch.names(), 1);
    }

    #[test]
    fn a_file_another_program_wrote_in_between_is_left_alone() {
        let scratch = Scratch::new("raced");
        let swap = FileSwap::prepare(&scratch.file(), "new").unwrap();
        fs::write(scratch.file(), "theirs").unwrap();
        let swapped = swap.put_in_place(Some("old"));
        assert!(
            matches!(swapped, Err(SwapError::FileChanged)),
            "{swapped:?}"
        );
        assert_eq!(scratch.text(), "theirs");
        assert_eq!(scratch.names(), 1);

        let swap = FileSwap::prepare(&scratch.file(), "new").unwrap();
        let swapped = swap.put_in_place(None);
        assert!(
            matches!(swapped, Err(SwapError::FileChanged)),
            "{swapped:?}"
        );
        assert_eq!(scratch.text(), "theirs");
    }
}
