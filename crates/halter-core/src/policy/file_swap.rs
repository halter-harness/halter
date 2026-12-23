//! Replaces a file whole, so that a reader finds the old one or the new one and never a part.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown};
use std::path::{Path, PathBuf};

use nix::unistd::geteuid;

/// The permissions of a file that did not exist before: readable by the user alone.
const NEW_FILE_MODE: u32 = 0o600;

/// The permission that lets the owner of a file write it.
const OWNER_WRITES: u32 = 0o200;

/// New content for a file, written beside it. Dropping it unused removes it.
#[derive(Debug)]
pub(super) struct FileSwap {
    target: PathBuf,
    beside: PathBuf,
    /// The new content, open.
    file: File,
    /// The permissions it gets.
    mode: u32,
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
    /// Writes `text` beside `target`, which must not be a link, and waits until the disk has it.
    /// Until it takes the place of `target` nobody may read it, since only the name of `target`
    /// is hidden from commands. A `target` that is read-only or another user's is refused.
    pub(super) fn prepare(target: &Path, text: &str) -> io::Result<FileSwap> {
        let replaced = match fs::symlink_metadata(target) {
            Ok(metadata) => Some(metadata),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let mode = replaced
            .as_ref()
            .map_or(NEW_FILE_MODE, |file| file.mode() & 0o777);
        let owner = replaced.as_ref().map(MetadataExt::uid);
        if let Some(reason) = not_ours_to_write(mode, owner, geteuid().as_raw()) {
            return Err(io::Error::new(ErrorKind::PermissionDenied, reason));
        }
        let mut beside = target.as_os_str().to_owned();
        beside.push(format!(".{}.new", std::process::id()));
        let beside = PathBuf::from(beside);
        // One that a killed Halter with this number left behind.
        match fs::remove_file(&beside) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o0)
            .open(&beside)?;
        let mut swap = FileSwap {
            target: target.to_owned(),
            beside,
            file,
            mode,
        };
        swap.file.write_all(text.as_bytes())?;
        if let Some(replaced) = replaced {
            fchown(&swap.file, None, Some(replaced.gid()))?;
        }
        swap.file.sync_all()?;
        Ok(swap)
    }

    /// Puts the new content in the file's place with the permissions and the group that one had,
    /// and waits until the disk has the change. `old` is what the file held when the new content
    /// was made from it, or none when it was missing. When it holds something else by now, it is
    /// left alone.
    pub(super) fn put_in_place(self, old: Option<&str>) -> Result<(), SwapError> {
        let now = match fs::read(&self.target) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if now.as_deref() != old.map(str::as_bytes) {
            return Err(SwapError::FileChanged);
        }
        let folder = File::open(self.target.parent().unwrap_or(&self.target))?;
        self.file
            .set_permissions(Permissions::from_mode(self.mode))?;
        fs::rename(&self.beside, &self.target)?;
        // Without this a power cut could bring the old file back. Some file systems can't do it
        // for a folder, and the new file is in place by now, so that is no failure.
        let _ = folder.sync_all();
        Ok(())
    }
}

impl Drop for FileSwap {
    fn drop(&mut self) {
        // After a rename there is nothing left to remove, and a file left behind harms nothing.
        let _ = fs::remove_file(&self.beside);
    }
}

/// Why the user `me` may not replace a file with the permissions `mode`, which `owner` has when it
/// is there already.
///
/// The system would allow it in a folder of the user's own. The new file would then belong to
/// `me`, and the owner of the old one could be shut out of it.
fn not_ours_to_write(mode: u32, owner: Option<u32>, me: u32) -> Option<&'static str> {
    if mode & OWNER_WRITES == 0 {
        return Some("it is read-only");
    }
    owner
        .is_some_and(|owner| owner != me)
        .then_some("it belongs to another user")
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
        let beside = fs::metadata(&swap.beside).unwrap();
        assert_eq!((beside.len(), beside.mode() & 0o777), (3, 0));

        swap.put_in_place(Some("old")).unwrap();
        assert_eq!(scratch.text(), "new");
        assert_eq!(scratch.names(), 1);
    }

    #[test]
    fn a_read_only_file_and_another_users_are_left_alone() {
        assert_eq!(not_ours_to_write(0o600, Some(501), 501), None);
        assert_eq!(not_ours_to_write(0o600, None, 501), None);
        assert_eq!(
            not_ours_to_write(0o444, Some(501), 501),
            Some("it is read-only")
        );
        assert_eq!(
            not_ours_to_write(0o644, Some(0), 501),
            Some("it belongs to another user")
        );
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

    #[test]
    fn what_cannot_be_read_in_the_files_place_is_left_alone() {
        let scratch = Scratch::new("unread");
        fs::remove_file(scratch.file()).unwrap();
        let swap = FileSwap::prepare(&scratch.file(), "new").unwrap();
        // A link that leads to itself can't be read by anyone.
        std::os::unix::fs::symlink("file", scratch.file()).unwrap();

        let swapped = swap.put_in_place(None);

        assert!(matches!(swapped, Err(SwapError::Io(_))), "{swapped:?}");
        assert!(scratch.file().is_symlink());
    }
}
