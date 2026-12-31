//! Finds a link that a command could point somewhere else, on the way to a path.

use std::collections::VecDeque;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use nix::unistd::AccessFlags;

/// The most links followed on the way to one path, as the system's own limit.
const MOST_LINKS: usize = 40;

/// The folder `path` leads to, or the first link on the way that a command can replace in some
/// session. The path itself counts too, and so does a place that can't be looked at, since a
/// command can close a folder to keep a link from being seen.
///
/// Any folder the user can write may be the workspace of another session, so a link counts
/// wherever it lies in one. The system's own links, such as `/tmp` on a Mac, are followed.
/// `path` has to be absolute. The part of it that does not exist yet is kept as given.
pub(crate) fn follow_fixed_links(path: &Path) -> Result<PathBuf, PathBuf> {
    follow_links_outside(path, can_be_changed)
}

/// The folder `path` leads to, or the first link on the way that lies in a folder that
/// `is_changeable`, which gets each folder by its real name. `path` has to be absolute, and a
/// place that can't be looked at counts as a link.
pub(crate) fn follow_links_outside(
    path: &Path,
    is_changeable: impl Fn(&Path) -> bool,
) -> Result<PathBuf, PathBuf> {
    follow_links(path, |folder, _, turn| {
        turn == Turn::Link && is_changeable(folder)
    })
}

/// The place `path` leads to, when no command can make it lead anywhere else, or the first link
/// or folder on the way that a command could replace: one that lies in a folder that
/// `is_changeable`, which gets each folder by its real name. A folder counts where the way goes
/// back out of it with `..`, since a link in its place would go back out of another. `path` has
/// to be absolute, and a place that can't be looked at counts as a link.
pub(crate) fn follow_unchangeable(
    path: &Path,
    is_changeable: impl Fn(&Path) -> bool,
) -> Result<PathBuf, PathBuf> {
    follow_links(path, |folder, _, _| is_changeable(folder))
}

/// What the way to a path does at a place where it could be led elsewhere.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// It follows the link there.
    Link,
    /// It goes back out of the folder there.
    Back,
}

/// Every link on the way to `path`, which counts too, each by its real place. `path` has to be
/// absolute. Those after a place that can't be looked at are left out.
pub(crate) fn links_on_the_way(path: &Path) -> Vec<PathBuf> {
    let mut links = Vec::new();
    // Only the links count here, and not where they lead in the end.
    let _ = follow_links(path, |_, place, turn| {
        if turn == Turn::Link {
            links.push(place.to_owned());
        }
        false
    });
    links
}

/// The folder `path` leads to, or the first turn for which `stops` is true. It gets the real
/// folder that the link or the folder at the turn lies in, that place itself, and which turn it
/// is. A place that can't be looked at stops the way too.
fn follow_links(
    path: &Path,
    mut stops: impl FnMut(&Path, &Path, Turn) -> bool,
) -> Result<PathBuf, PathBuf> {
    let mut ahead: VecDeque<PathBuf> = steps(path).collect();
    let mut reached = PathBuf::from("/");
    let mut links = 0;
    while let Some(step) = ahead.pop_front() {
        match step.components().next() {
            Some(Component::ParentDir) => {
                if let Some(folder) = reached.parent()
                    && stops(folder, &reached, Turn::Back)
                {
                    return Err(reached);
                }
                reached.pop();
            }
            Some(Component::RootDir) => reached = PathBuf::from("/"),
            _ => {
                let next = reached.join(&step);
                let target = match fs::read_link(&next) {
                    Ok(target) => target,
                    // Not a link, or not there.
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::InvalidInput
                                | ErrorKind::NotFound
                                | ErrorKind::NotADirectory
                        ) =>
                    {
                        reached = next;
                        continue;
                    }
                    Err(_) => return Err(next),
                };
                links += 1;
                if stops(&reached, &next, Turn::Link) || links > MOST_LINKS {
                    return Err(next);
                }
                for step in steps(&target).rev() {
                    ahead.push_front(step);
                }
            }
        }
    }
    Ok(reached)
}

/// Whether the user, or a command of theirs, can put another link in `folder`. The top folder
/// never counts, since Halter can run as root in a container.
pub(crate) fn can_be_changed(folder: &Path) -> bool {
    let is_owned = || {
        fs::metadata(folder).is_ok_and(|metadata| metadata.uid() == nix::unistd::geteuid().as_raw())
    };
    folder != Path::new("/")
        && (nix::unistd::access(folder, AccessFlags::W_OK).is_ok() || is_owned())
}

/// Each part of `path` on its own.
fn steps(path: &Path) -> impl DoubleEndedIterator<Item = PathBuf> {
    path.components()
        .map(|part| PathBuf::from(part.as_os_str()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_link_in_a_folder_the_user_can_write_is_named_and_the_systems_own_are_followed() {
        let scratch =
            std::env::temp_dir().join(format!("halter-changeable-link-{}", std::process::id()));
        fs::create_dir_all(scratch.join("work/real")).unwrap();
        fs::create_dir_all(scratch.join("outside/deep")).unwrap();
        fs::write(scratch.join("file"), "").unwrap();
        let scratch = scratch.canonicalize().unwrap();
        let work = scratch.join("work");
        symlink(scratch.join("outside"), work.join("data")).unwrap();

        let answers = [
            work.join("data"),
            work.join("data/deep/new"),
            work.join("real/../data"),
            work.join("real/new/deeper"),
            // Nothing is there below a file.
            scratch.join("file/new"),
        ]
        .map(|path| follow_fixed_links(&path));
        // A link on a Mac, and on most Linux systems.
        let of_the_system = ["/tmp", "/bin"]
            .map(|name| (follow_fixed_links(Path::new(name)), fs::canonicalize(name)));

        fs::remove_dir_all(&scratch).unwrap();
        let link = Err(work.join("data"));
        assert_eq!(
            answers,
            [
                link.clone(),
                link.clone(),
                link,
                Ok(work.join("real/new/deeper")),
                Ok(scratch.join("file/new")),
            ]
        );
        for (followed, real) in of_the_system {
            assert_eq!(followed.unwrap(), real.unwrap());
        }
    }

    #[test]
    fn links_are_followed_to_the_end_but_no_more_than_the_system_follows() {
        let scratch =
            std::env::temp_dir().join(format!("halter-many-links-{}", std::process::id()));
        fs::create_dir_all(scratch.join("work/real")).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        let link = |number: usize| scratch.join(format!("work/{number}"));
        // Link 1 leads to the folder and each other one to the link before it, by turns with its
        // whole path and with its name alone.
        symlink(scratch.join("work/real"), link(1)).unwrap();
        for number in 2..=MOST_LINKS + 1 {
            let before = if number % 2 == 0 {
                link(number - 1)
            } else {
                PathBuf::from((number - 1).to_string())
            };
            symlink(before, link(number)).unwrap();
        }

        let follow = |number| follow_links_outside(&link(number).join("new"), |_| false);
        let answers = [follow(MOST_LINKS), follow(MOST_LINKS + 1)];

        fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(answers, [Ok(scratch.join("work/real/new")), Err(link(1))]);
    }

    #[test]
    fn every_link_on_the_way_is_named_by_its_real_place() {
        let scratch = std::env::temp_dir().join(format!("halter-way-{}", std::process::id()));
        fs::create_dir_all(scratch.join("real/deep")).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        symlink("real", scratch.join("first")).unwrap();
        symlink("deep", scratch.join("real/second")).unwrap();

        let through_links = links_on_the_way(&scratch.join("first/second/missing"));
        let through_none = links_on_the_way(&scratch.join("real/deep/../deep"));

        fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(
            through_links,
            [scratch.join("first"), scratch.join("real/second")]
        );
        assert_eq!(through_none, [] as [PathBuf; 0]);
    }
}
