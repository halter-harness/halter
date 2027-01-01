//! Saves a copy of a page where the user wants it.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};

use halter_core::page_store::PageStore;
use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, open, openat, renameat};
use nix::sys::stat::{FileStat, Mode, SFlag, fchmod, fstatat};
use nix::unistd::{UnlinkatFlags, unlinkat};

use crate::text_log::in_one_row;
use crate::ui::pages_page::Copy;

/// What came of a copy.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Saved {
    /// It is there.
    There,
    /// The user has to say yes to this first, and nothing was written.
    Asks(Copy),
}

/// Writes `copy` from `store`. It asks first when a file is in its place, and when a link leads to
/// another place than the one the user typed.
///
/// Fails with what the user is told, and then what was in its place is still there. A write that is
/// cut off leaves that too, or a part of a new file. A command that swaps a folder for a link
/// meanwhile makes it fail, and never leads the copy elsewhere.
pub(crate) fn save(copy: &Copy, store: &PageStore) -> Result<Saved, String> {
    let (folder, name) = real_place(&copy.place)?;
    let place = folder.join(name);
    let not_written = |error: io::Error| format!("{} can't be written: {error}.", shown(&place));
    // From here on the path is not looked up again, so the copy goes where the user is told.
    let folder = open_folder(&folder).map_err(|error| not_written(error.into()))?;
    let there = found_in(&folder, name).map_err(|error| not_written(error.into()))?;
    if there.is_some_and(|there| is_a(&there, SFlag::S_IFDIR)) {
        return Err(format!("{} is a folder.", shown(&place)));
    }
    let replaces = there.is_some();
    let asks = || {
        Ok(Saved::Asks(Copy {
            place: place.clone(),
            replaces,
            agreed: false,
            ..copy.clone()
        }))
    };
    let agreed = copy.agreed && place == copy.place && replaces == copy.replaces;
    if !agreed && (replaces || place != copy.place) {
        return asks();
    }
    let (page, version) = (copy.page.as_str(), copy.version);
    let text = if copy.is_markdown() {
        store.text(page, version)
    } else {
        store.whole_file(page, version)
    };
    let text = text
        .map_err(|error| format!("The page can't be read: {error}."))?
        .ok_or_else(|| format!("Halter no longer has version {version} of this page."))?;
    let written = match &there {
        Some(there) => replace(&folder, name, there, &text),
        None => write_new(&folder, name, &text, ANYONE).map(|_| ()),
    };
    match written {
        Ok(()) => Ok(Saved::There),
        // It came between the look and the write.
        Err(error) if error.kind() == ErrorKind::AlreadyExists => save(
            &Copy {
                agreed: false,
                ..copy.clone()
            },
            store,
        ),
        Err(error) => Err(not_written(error)),
    }
}

/// The folder and the name of `place`, with the links in the folder followed, so that the user sees
/// where the copy ends up.
fn real_place(place: &Path) -> Result<(PathBuf, &OsStr), String> {
    let (Some(folder), Some(name)) = (place.parent(), place.file_name()) else {
        return Err(format!("{} names no file.", shown(place)));
    };
    match folder.canonicalize() {
        Ok(folder) => Ok((folder, name)),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Err(format!("There is no folder {}.", shown(folder)))
        }
        Err(error) => Err(format!("{} can't be read: {error}.", shown(folder))),
    }
}

/// How each folder on the way is opened. On Linux that works for one that the user may go through and
/// not list.
#[cfg(target_os = "linux")]
const FOLDER: OFlag = OFlag::O_PATH
    .union(OFlag::O_DIRECTORY)
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_CLOEXEC);
#[cfg(not(target_os = "linux"))]
const FOLDER: OFlag = OFlag::O_RDONLY
    .union(OFlag::O_DIRECTORY)
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_CLOEXEC);

/// Opens the folder at `path`, which starts at the top of the disk. Fails when a part of it is a link.
fn open_folder(path: &Path) -> nix::Result<OwnedFd> {
    let mut folder = open("/", FOLDER, Mode::empty())?;
    for part in path.components() {
        if let Component::Normal(part) = part {
            folder = openat(&folder, part, FOLDER, Mode::empty())?;
        }
    }
    Ok(folder)
}

/// What is at `name` in `folder`, where a link is itself, or none.
fn found_in(folder: &OwnedFd, name: &OsStr) -> nix::Result<Option<FileStat>> {
    match fstatat(folder, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(found) => Ok(Some(found)),
        Err(Errno::ENOENT) => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_a(found: &FileStat, kind: SFlag) -> bool {
    SFlag::from_bits_truncate(found.st_mode) & SFlag::S_IFMT == kind
}

/// What a new file allows before the user's own setting takes its part from that.
const ANYONE: Mode = Mode::from_bits_truncate(0o666);

/// Writes a file that was not there, and gives it back while it is open.
fn write_new(folder: &OwnedFd, name: &OsStr, text: &str, mode: Mode) -> io::Result<File> {
    let new = OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC;
    let mut file = File::from(openat(folder, name, new, mode)?);
    file.write_all(text.as_bytes())?;
    Ok(file)
}

/// Puts a new file in the place of `old`, so a link in its place leads nowhere else. Whoever could read
/// the old file can read the new one, and nobody else.
fn replace(folder: &OwnedFd, name: &OsStr, old: &FileStat, text: &str) -> io::Result<()> {
    let mut beside = name.to_owned();
    beside.push(format!(".{}.new", std::process::id()));
    let mode = if is_a(old, SFlag::S_IFREG) {
        Mode::S_IRUSR | Mode::S_IWUSR
    } else {
        ANYONE
    };
    write_new(folder, &beside, text, mode)
        .and_then(|file| {
            if is_a(old, SFlag::S_IFREG) {
                // On the open file, since another one can stand at its path by now.
                let all = Mode::S_IRWXU | Mode::S_IRWXG | Mode::S_IRWXO;
                fchmod(&file, Mode::from_bits_truncate(old.st_mode) & all)?;
            }
            Ok(renameat(folder, beside.as_os_str(), folder, name)?)
        })
        .inspect_err(|_| {
            // The failure itself is what the user hears of.
            let _ = unlinkat(folder, beside.as_os_str(), UnlinkatFlags::NoRemoveDir);
        })
}

fn shown(path: &Path) -> String {
    in_one_row(&path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use halter_core::clock::ManualClock;
    use halter_core::page_store::{NewVersion, PageLimits};
    use halter_core::shown_page::PageKind;

    use super::*;

    /// A store with one page, beside a folder to save it in.
    struct Desk {
        folder: PathBuf,
        store: PageStore,
        page: String,
    }

    impl Desk {
        async fn new(name: &str) -> Desk {
            let of_this_test = format!("halter-copy-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(of_this_test);
            fs::create_dir_all(folder.join("desktop")).expect("it is writable");
            let folder = folder.canonicalize().expect("it is there");
            let store = PageStore::new(&folder.join("pages"), PageLimits::DEFAULT);
            let version = NewVersion {
                source: PathBuf::from("/made-up/report.md"),
                title: "Report".to_owned(),
                kind: PageKind::Document,
                text: "# Report\n".to_owned(),
                content: "<h1>Report</h1>".to_owned(),
            };
            let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a valid time"));
            let page = store.keep(version, &clock).await.expect("it is kept").page;
            Desk {
                folder,
                store,
                page,
            }
        }

        fn copy(&self, place: &str) -> Copy {
            Copy {
                kind: PageKind::Document,
                page: self.page.clone(),
                version: 1,
                place: self.folder.join(place),
                agreed: false,
                replaces: false,
            }
        }

        fn read(&self, place: &str) -> String {
            fs::read_to_string(self.folder.join(place)).expect("it is there")
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            // Nothing depends on a folder that stays behind.
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    #[tokio::test]
    async fn a_copy_is_the_page_or_its_markdown_as_its_name_says() {
        let desk = Desk::new("kinds").await;
        let page = save(&desk.copy("desktop/a.html"), &desk.store);
        assert_eq!(page, Ok(Saved::There));
        let html = desk.read("desktop/a.html");
        assert!(html.contains("<title>Report</title>"), "{html}");
        assert!(html.contains("<h1>Report</h1>"), "{html}");
        let markdown = save(&desk.copy("desktop/a.md"), &desk.store);
        assert_eq!(markdown, Ok(Saved::There));
        assert_eq!(desk.read("desktop/a.md"), "# Report\n");
    }

    #[tokio::test]
    async fn a_file_that_is_there_is_replaced_only_after_a_yes() {
        let desk = Desk::new("replaces").await;
        fs::write(desk.folder.join("desktop/a.md"), "mine").unwrap();
        let copy = desk.copy("desktop/a.md");
        // A yes to another place, or before the file was there, is no yes to this.
        for copy in [
            &copy,
            &Copy {
                agreed: true,
                ..copy.clone()
            },
        ] {
            let asks = Copy {
                replaces: true,
                ..desk.copy("desktop/a.md")
            };
            assert_eq!(save(copy, &desk.store), Ok(Saved::Asks(asks)));
            assert_eq!(desk.read("desktop/a.md"), "mine");
        }
        let agreed = Copy {
            agreed: true,
            replaces: true,
            ..copy
        };
        // Whoever could read it can still do so, and nobody else.
        for readers in [0o600, 0o664, 0o606] {
            fs::write(&agreed.place, "mine").unwrap();
            fs::set_permissions(&agreed.place, fs::Permissions::from_mode(readers)).unwrap();
            assert_eq!(save(&agreed, &desk.store), Ok(Saved::There));
            assert_eq!(desk.read("desktop/a.md"), "# Report\n");
            let mode = fs::metadata(&agreed.place).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, readers, "{mode:o}");
        }
        assert_eq!(
            fs::read_dir(desk.folder.join("desktop")).unwrap().count(),
            1
        );
    }

    #[tokio::test]
    async fn a_copy_never_follows_a_link_that_the_user_did_not_see() {
        let desk = Desk::new("links").await;
        fs::create_dir(desk.folder.join("elsewhere")).unwrap();
        fs::write(desk.folder.join("elsewhere/kept"), "mine").unwrap();
        symlink(desk.folder.join("elsewhere"), desk.folder.join("project")).unwrap();
        symlink(
            desk.folder.join("elsewhere/kept"),
            desk.folder.join("desktop/a.md"),
        )
        .unwrap();

        // The folder is a link, so the user is asked about the place it leads to.
        let asked = save(&desk.copy("project/a.md"), &desk.store).unwrap();
        let there = desk.copy("elsewhere/a.md");
        assert_eq!(asked, Saved::Asks(there.clone()));
        assert!(!there.place.exists());
        let agreed = Copy {
            agreed: true,
            ..there
        };
        assert_eq!(save(&agreed, &desk.store), Ok(Saved::There));
        assert_eq!(desk.read("elsewhere/a.md"), "# Report\n");

        // The file is a link, which is replaced itself.
        let agreed = Copy {
            agreed: true,
            replaces: true,
            ..desk.copy("desktop/a.md")
        };
        assert_eq!(save(&agreed, &desk.store), Ok(Saved::There));
        assert_eq!(desk.read("desktop/a.md"), "# Report\n");
        assert_eq!(desk.read("elsewhere/kept"), "mine");
    }

    #[tokio::test]
    async fn a_file_that_takes_the_place_of_the_new_one_is_not_written_to_and_the_user_is_asked_again()
     {
        let desk = Desk::new("taken").await;
        fs::write(desk.folder.join("desktop/a.md"), "mine").unwrap();
        fs::write(desk.folder.join("kept"), "mine").unwrap();
        let beside = format!("desktop/a.md.{}.new", std::process::id());
        symlink(desk.folder.join("kept"), desk.folder.join(beside)).unwrap();
        let asks = Copy {
            replaces: true,
            ..desk.copy("desktop/a.md")
        };
        let agreed = Copy {
            agreed: true,
            ..asks.clone()
        };
        assert_eq!(save(&agreed, &desk.store), Ok(Saved::Asks(asks)));
        assert_eq!(desk.read("kept"), "mine");
        assert_eq!(desk.read("desktop/a.md"), "mine");
        // The next yes finds its way free.
        assert_eq!(save(&agreed, &desk.store), Ok(Saved::There));
        assert_eq!(desk.read("desktop/a.md"), "# Report\n");
    }

    #[tokio::test]
    async fn a_folder_that_became_a_link_since_it_was_looked_at_is_not_opened() {
        let desk = Desk::new("swapped").await;
        let folder = desk.folder.join("desktop/inner");
        fs::create_dir(&folder).unwrap();
        let opened = open_folder(&folder).unwrap();
        fs::rename(desk.folder.join("desktop"), desk.folder.join("moved")).unwrap();
        symlink(desk.folder.join("moved"), desk.folder.join("desktop")).unwrap();
        assert!(open_folder(&folder).is_err());
        // One that is open stays the folder that it was.
        write_new(&opened, OsStr::new("a.md"), "mine", ANYONE).unwrap();
        assert_eq!(desk.read("moved/inner/a.md"), "mine");
    }

    #[tokio::test]
    async fn a_place_that_can_hold_no_copy_is_told_in_a_sentence() {
        let desk = Desk::new("refused").await;
        let told = |copy: &Copy| save(copy, &desk.store).unwrap_err();
        let folder = desk.folder.display();
        assert_eq!(
            told(&desk.copy("desktop")),
            format!("{folder}/desktop is a folder.")
        );
        assert_eq!(
            told(&desk.copy("nowhere/a.md")),
            format!("There is no folder {folder}/nowhere.")
        );
        fs::write(desk.folder.join("desktop/file"), "mine").unwrap();
        let in_a_file = told(&desk.copy("desktop/file/in/a.md"));
        let start = format!("{folder}/desktop/file/in can't be read: ");
        assert!(in_a_file.starts_with(&start), "{in_a_file}");
        // Nobody can make a file in this folder, not even root.
        let closed = if cfg!(target_os = "linux") {
            "/proc"
        } else {
            "/System"
        };
        let closed = Copy {
            place: Path::new(closed).join("halter-made-up.md"),
            ..desk.copy("")
        };
        let start = format!("{} can't be written: ", closed.place.display());
        assert!(told(&closed).starts_with(&start), "{}", told(&closed));
        let gone = Copy {
            version: 2,
            ..desk.copy("desktop/a.md")
        };
        assert_eq!(told(&gone), "Halter no longer has version 2 of this page.");
        assert!(!gone.place.exists());
    }
}
