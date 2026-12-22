//! Finds a link that a command could point somewhere else, on the way to a path.

use std::collections::VecDeque;
use std::path::{Component, Path, PathBuf};

/// The most links followed on the way to one path, as the system's own limit.
const MOST_LINKS: usize = 40;

/// The first link on the way to `path` that lies in one of the `writable` folders, where a
/// command can replace it. The path itself counts too. Every link is followed one step at a
/// time, so a link outside those folders that leads to one inside is found as well.
///
/// `path` has to be absolute and the folders to hold no link.
pub(crate) fn changeable_link(path: &Path, writable: &[PathBuf]) -> Option<PathBuf> {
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
                // The folders carry the names on disk, and a Mac also takes `Work` for `work`.
                let holder = reached.canonicalize().unwrap_or_else(|_| reached.clone());
                if writable.iter().any(|folder| holder.starts_with(folder)) {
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
    fn a_link_is_found_where_commands_can_write_and_nowhere_else() {
        let scratch =
            std::env::temp_dir().join(format!("halter-changeable-link-{}", std::process::id()));
        fs::create_dir_all(scratch.join("work/real")).unwrap();
        fs::create_dir_all(scratch.join("outside/deep")).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        let (work, outside) = (scratch.join("work"), scratch.join("outside"));
        symlink(&outside, work.join("data")).unwrap();
        symlink("../work/data", outside.join("into-work")).unwrap();
        symlink(outside.join("deep"), scratch.join("fine")).unwrap();
        symlink("circle", scratch.join("circle")).unwrap();
        let found = |path: PathBuf| changeable_link(&path, std::slice::from_ref(&work));

        let answers = [
            found(work.join("data")),
            found(work.join("data/deep/new")),
            found(outside.join("into-work/deep")),
            found(work.join("real/../data")),
            found(work.join("real/new")),
            found(scratch.join("fine/new")),
            found(scratch.join("circle")),
        ];

        #[cfg(target_os = "macos")]
        let in_another_case = found(scratch.join("WORK/data"));

        fs::remove_dir_all(&scratch).unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(in_another_case, Some(scratch.join("WORK/data")));
        let link = Some(work.join("data"));
        assert_eq!(
            answers,
            [
                link.clone(),
                link.clone(),
                link.clone(),
                link,
                None,
                None,
                None
            ]
        );
    }
}
