//! The git branch a folder is on, read from the repository's files.

use std::path::Path;

use super::small_file::read_small_file;

/// The branch the repository holding `folder` is on, or the first 7 characters of the commit
/// when no branch is checked out. None when the folder is in no repository or its head cannot
/// be read.
pub(crate) fn branch(folder: &Path) -> Option<String> {
    let git = folder
        .ancestors()
        .map(|path| path.join(".git"))
        .find(|git| git.exists())?;
    // In a worktree, `.git` is a file that names the folder holding its head.
    let head = if git.is_file() {
        let pointer = read_small_file(&git)?;
        let folder = pointer.strip_prefix("gitdir:")?.trim();
        git.parent()?.join(folder).join("HEAD")
    } else {
        git.join("HEAD")
    };
    from_head(&read_small_file(&head)?)
}

/// The branch named by the text of a HEAD file.
fn from_head(head: &str) -> Option<String> {
    let head = head.trim();
    match head.strip_prefix("ref: ") {
        Some(reference) => Some(
            reference
                .strip_prefix("refs/heads/")
                .unwrap_or(reference)
                .to_owned(),
        ),
        None if head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit()) => {
            Some(head[..7].to_owned())
        }
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    #[test]
    fn a_head_names_its_branch_or_its_short_commit() {
        assert_eq!(from_head("ref: refs/heads/main\n").as_deref(), Some("main"));
        assert_eq!(
            from_head("ref: refs/heads/fix/leap-years").as_deref(),
            Some("fix/leap-years")
        );
        assert_eq!(
            from_head("2222222222222222222222222222222222222222\n").as_deref(),
            Some("2222222")
        );
        assert_eq!(from_head("not a head"), None);
    }

    /// A made-up folder under the system's temporary folder.
    fn scratch(name: &str) -> std::path::PathBuf {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "halter-git-branch-{name}-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("the temporary folder is writable");
        path
    }

    #[test]
    fn a_folder_inside_a_repository_gets_the_repository_branch() {
        let root = scratch("repository");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/dates\n").unwrap();
        fs::create_dir_all(root.join("src/deep")).unwrap();

        assert_eq!(branch(&root.join("src/deep")).as_deref(), Some("dates"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_named_pipe_in_place_of_the_head_gives_no_branch_and_no_wait() {
        let root = scratch("pipe");
        fs::create_dir_all(root.join(".git")).unwrap();
        nix::unistd::mkfifo(&root.join(".git/HEAD"), nix::sys::stat::Mode::S_IRWXU).unwrap();

        assert_eq!(branch(&root), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_worktree_reads_the_head_its_git_file_points_to() {
        let root = scratch("worktree");
        fs::create_dir_all(root.join("store/worktrees/two")).unwrap();
        fs::write(
            root.join("store/worktrees/two/HEAD"),
            "ref: refs/heads/two\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("two")).unwrap();
        fs::write(root.join("two/.git"), "gitdir: ../store/worktrees/two\n").unwrap();

        assert_eq!(branch(&root.join("two")).as_deref(), Some("two"));
        fs::remove_dir_all(root).unwrap();
    }
}
