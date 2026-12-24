//! The check that keeps sandboxed commands from running while the workspace looks like a bare
//! Git repository.
//!
//! Git treats a folder that holds `HEAD` and `objects`, or `HEAD` and `commondir`, as a bare
//! repository, and reads its `config` and `hooks`. A command could make the workspace look like
//! one, so that Git run there outside the sandbox uses settings and hooks the command wrote.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::sandbox::stand_in::is_left_stand_in;

/// The names Git looks for. A folder is a bare repository to Git only when it holds `HEAD`
/// and one of the others.
pub(crate) const HEAD: &str = "HEAD";
const OBJECTS: &str = "objects";
const COMMON_FOLDER_FILE: &str = "commondir";

/// Fails, saying why, when `workspace` holds `HEAD` and also `objects` or `commondir`, as a
/// bare Git repository does. Each name counts whatever it is, a file, a folder or a link, since
/// a link is enough for Git.
///
/// A name that cannot be looked up counts as there, so a lookup that fails refuses the command
/// rather than letting it run. The empty `HEAD` that keeps a running job from making one doesn't
/// count: Git passes over it.
pub(crate) fn refuse_bare_repository(workspace: &Path) -> Result<(), String> {
    let holds = |name: &str| match fs::symlink_metadata(workspace.join(name)) {
        Ok(_) => true,
        Err(error) => error.kind() != ErrorKind::NotFound,
    };
    if !holds(HEAD) || is_left_stand_in(workspace, &workspace.join(HEAD)) {
        return Ok(());
    }
    let Some(other) = [OBJECTS, COMMON_FOLDER_FILE]
        .into_iter()
        .find(|name| holds(name))
    else {
        return Ok(());
    };
    Err(format!(
        "{} holds {HEAD} and {other}, as a bare Git repository does: a command may have made it \
         so that Git run there uses settings and hooks of its own, so no command runs until they \
         are looked at and removed",
        workspace.display()
    ))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let path = std::env::temp_dir().join(format!(
                "halter-bare-repository-{name}-{}",
                std::process::id()
            ));
            // A folder left by an earlier run would be in the way; none is fine too.
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            // A folder that cannot be removed only leaves litter in the temporary folder.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_workspace_with_head_and_objects_is_refused() {
        let folder = Folder::new("objects");
        fs::write(folder.0.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir(folder.0.join("objects")).unwrap();
        let problem = refuse_bare_repository(&folder.0).unwrap_err();
        assert!(problem.contains("holds HEAD and objects"), "{problem}");
    }

    #[test]
    fn a_workspace_with_head_and_commondir_is_refused() {
        let folder = Folder::new("commondir");
        fs::write(folder.0.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(folder.0.join("commondir"), "../elsewhere\n").unwrap();
        let problem = refuse_bare_repository(&folder.0).unwrap_err();
        assert!(problem.contains("holds HEAD and commondir"), "{problem}");
    }

    #[test]
    fn links_count_as_much_as_files() {
        let folder = Folder::new("links");
        symlink("nowhere", folder.0.join("HEAD")).unwrap();
        symlink("nowhere", folder.0.join("objects")).unwrap();
        assert!(refuse_bare_repository(&folder.0).is_err());
    }

    #[test]
    fn a_name_that_cannot_be_looked_up_counts_as_there() {
        let folder = Folder::new("too-long");
        let too_long = folder.0.join("x".repeat(300));
        assert!(refuse_bare_repository(&too_long).is_err());
    }

    #[test]
    fn a_head_file_alone_is_allowed() {
        let folder = Folder::new("head");
        fs::write(folder.0.join("HEAD"), "a project file\n").unwrap();
        fs::create_dir(folder.0.join("refs")).unwrap();
        assert_eq!(refuse_bare_repository(&folder.0), Ok(()));
    }

    #[test]
    fn objects_without_head_is_allowed() {
        let folder = Folder::new("no-head");
        fs::create_dir(folder.0.join("objects")).unwrap();
        fs::write(folder.0.join("commondir"), "x").unwrap();
        fs::create_dir(folder.0.join(".git")).unwrap();
        assert_eq!(refuse_bare_repository(&folder.0), Ok(()));
    }
}
