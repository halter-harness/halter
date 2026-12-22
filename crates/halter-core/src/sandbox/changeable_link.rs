//! Finds a link that a command could point somewhere else, on the way to a path.

use std::collections::VecDeque;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// The most links followed on the way to one path, as the system's own limit.
const MOST_LINKS: usize = 40;

/// The first link on the way to `path` that a command can replace in some session. The path
/// itself counts too. Every link is followed one step at a time, so a link that leads to
/// another one is no way around this.
///
/// Any folder the user owns may be the workspace of another session, so a link counts wherever
/// it lies in one. The system's own links, such as `/tmp` on a Mac, do not count. `path` has to
/// be absolute.
pub(crate) fn changeable_link(path: &Path) -> Option<PathBuf> {
    let mut ahead: VecDeque<PathBuf> = steps(path).collect();
    let mut reached = PathBuf::from("/");
    let mut links = 0;
    while let Some(step) = ahead.pop_front() {
        match step.components().next() {
            Some(Component::ParentDir) => {
                reached.pop();
            }
            Some(Component::RootDir) => reached = PathBuf::from("/"),
            _ => {
                let next = reached.join(&step);
                let Ok(target) = std::fs::read_link(&next) else {
                    reached = next;
                    continue;
                };
                if is_the_users(&reached) {
                    return Some(next);
                }
                links += 1;
                if links > MOST_LINKS {
                    return None;
                }
                for step in steps(&target).rev() {
                    ahead.push_front(step);
                }
            }
        }
    }
    None
}

/// Whether the user can put another link in `folder`. The top folder never counts, since it
/// belongs to root and Halter can run as root in a container.
fn is_the_users(folder: &Path) -> bool {
    folder != Path::new("/")
        && std::fs::metadata(folder)
            .is_ok_and(|metadata| metadata.uid() == nix::unistd::geteuid().as_raw())
}

/// Each part of `path` on its own.
fn steps(path: &Path) -> impl DoubleEndedIterator<Item = PathBuf> {
    path.components()
        .map(|part| PathBuf::from(part.as_os_str()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_link_in_a_folder_of_the_users_is_found_and_the_systems_own_are_not() {
        let scratch =
            std::env::temp_dir().join(format!("halter-changeable-link-{}", std::process::id()));
        fs::create_dir_all(scratch.join("work/real")).unwrap();
        fs::create_dir_all(scratch.join("outside/deep")).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        let work = scratch.join("work");
        symlink(scratch.join("outside"), work.join("data")).unwrap();

        let answers = [
            work.join("data"),
            work.join("data/deep/new"),
            work.join("real/../data"),
            work.join("real/new"),
            // Links on a Mac, and on most Linux systems.
            PathBuf::from("/tmp/halter-new"),
            PathBuf::from("/bin/halter-new"),
        ]
        .map(|path| changeable_link(&path));

        fs::remove_dir_all(&scratch).unwrap();
        let link = Some(work.join("data"));
        assert_eq!(
            answers,
            [link.clone(), link.clone(), link, None, None, None]
        );
    }
}
