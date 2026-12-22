//! Brings the store's index, and the contents it names, up to date with the workspace.

use std::io::{self, Write};
use std::process::{ChildStdin, Stdio};
use std::thread;

use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// How many paths one git stores. It flushes its files to disk in one batch at its end, and
/// what a killed git had stored by then is read again.
pub(crate) const PATHS_AT_ONCE: usize = 5_000;

/// Takes `paths` out of the index. One that is not in it is no failure.
pub(crate) fn drop_paths(
    git: &WorkspaceGit,
    paths: &[WorkspacePath],
) -> Result<(), CheckpointFailure> {
    match update(git, &["--force-remove"], paths)? {
        Updated::Done => Ok(()),
        Updated::Refused(path) => Err(failure(&format!("git cannot forget {path}"))),
    }
}

/// Stores what is at `paths` now, and returns the ones git refused, which then are not in the
/// index. One that has vanished is taken out of the index.
///
/// `stored` hears how many paths are done, after each [`PATHS_AT_ONCE`] of them.
pub(crate) fn store_paths(
    git: &WorkspaceGit,
    paths: &[WorkspacePath],
    stored: &mut dyn FnMut(usize),
) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
    let mut refused = Vec::new();
    let mut done = 0;
    for part in paths.chunks(PATHS_AT_ONCE) {
        let mut part = part.to_vec();
        done += part.len();
        // Git stops at the first path it refuses and keeps nothing of the index, so the rest is
        // sent again. What it has stored by then is found and not stored twice.
        while let Updated::Refused(path) = update(git, &["--add", "--remove", "--replace"], &part)?
        {
            part.retain(|other| *other != path);
            refused.push(path);
        }
        stored(done);
    }
    drop_paths(git, &refused)?;
    Ok(refused)
}

/// How one `git update-index` ended.
enum Updated {
    Done,
    /// It stopped at this path.
    Refused(WorkspacePath),
}

fn update(
    git: &WorkspaceGit,
    how: &[&str],
    paths: &[WorkspacePath],
) -> Result<Updated, CheckpointFailure> {
    if paths.is_empty() {
        return Ok(Updated::Done);
    }
    let cannot = |error: io::Error| failure(&format!("updating the store's index failed: {error}"));
    let mut child = git
        .command()
        .and_then(|mut command| {
            command
                .arg("update-index")
                .args(how)
                // The paths never stand on the command line, where they could be too long.
                .args(["-z", "--stdin"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
        })
        .map_err(cannot)?;
    let input = child.stdin.take();
    // Git can have much to say while it reads, so both pipes are kept moving at once.
    let ended = thread::scope(|scope| {
        scope.spawn(|| send(input, paths));
        child.wait_with_output()
    })
    .map_err(cannot)?;
    if ended.status.success() {
        return Ok(Updated::Done);
    }
    let problem = String::from_utf8_lossy(&ended.stderr);
    let failure = failure(&format!("updating the store's index failed: {problem}"));
    if failure == CheckpointFailure::DiskFull {
        return Err(failure);
    }
    match paths.iter().find(|path| is_refused(path, &ended.stderr)) {
        Some(path) => Ok(Updated::Refused(path.clone())),
        None => Err(failure),
    }
}

/// Writes `paths` to git, each ended by a zero byte.
fn send(input: Option<ChildStdin>, paths: &[WorkspacePath]) {
    let Some(input) = input else { return };
    let mut input = io::BufWriter::new(input);
    for path in paths {
        // Git closes its input only when it stops early, and then it says why.
        if input.write_all(path.as_bytes()).is_err() || input.write_all(b"\0").is_err() {
            return;
        }
    }
    // The same holds for the last bytes.
    let _ = input.flush();
}

/// Whether git's last words are that it refuses `path`.
fn is_refused(path: &WorkspacePath, said: &[u8]) -> bool {
    // Git prints a question mark for a control character, but for these two.
    let shown = path.as_bytes().iter().map(|&byte| match byte {
        b'\t' | b'\n' => byte,
        _ if byte.is_ascii_control() => b'?',
        _ => byte,
    });
    let line: Vec<u8> = b"fatal: Unable to process path "
        .iter()
        .copied()
        .chain(shown)
        .chain(*b"\n")
        .collect();
    said.ends_with(&line)
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use super::*;
    use crate::checkpoint_store::git_program::find_git;
    use crate::checkpoint_store::index_file::IndexFile;
    use crate::checkpoint_store::store_folder::prepare_store;
    use crate::checkpoint_store::store_git::StoreGit;

    #[test]
    fn a_path_git_refuses_is_named_and_the_others_are_stored() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("index-update-{}", std::process::id()));
        let (work, store) = (root.join("work"), root.join("store"));
        for folder in [&work.join("real"), &store] {
            fs::create_dir_all(folder).unwrap();
        }
        let lock = File::create(store.join("lock")).unwrap();
        let git = StoreGit::new(find_git().unwrap(), store.clone(), lock);
        prepare_store(&git).unwrap();
        let git = WorkspaceGit::new(git, work.canonicalize().unwrap()).unwrap();
        for name in ["a", "real/odd\x01\tname\n", "z"] {
            fs::write(work.join(name), name).unwrap();
        }
        symlink("real", work.join("link")).unwrap();

        let path = |text: &str| WorkspacePath::new(text).unwrap();
        // As if the folder turned into a link, and a file vanished, after they were looked at.
        let odd = path("link/odd\x01\tname\n");
        let paths = vec![path("a"), path("gone"), odd.clone(), path("z")];
        let mut stored = 0;
        let refused = store_paths(&git, &paths, &mut |count| stored = count);
        let index = IndexFile::read(&store);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(refused, Ok(vec![odd]));
        assert_eq!(stored, 4);
        let index = index.unwrap();
        assert_eq!(index.files(), 2);
        assert_eq!((index.size(b"a"), index.size(b"z")), (Some(1), Some(1)));
    }
}
