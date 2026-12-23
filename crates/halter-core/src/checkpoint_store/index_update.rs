//! Brings the store's index, and the contents it names, up to date with the workspace.

use std::io::{self, Write};
use std::process::{ChildStdin, Stdio};
use std::thread;

use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason};
use crate::checkpoint_store::sorting::ToStore;
use crate::checkpoint_store::store_git::why_it_failed;
use crate::checkpoint_store::tidying::{cannot_pack, note_packing, remove_half_packs};
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// How many files one git stores at most. It flushes them to disk in one batch at its end, and
/// what a killed git had stored by then is read again.
pub(crate) const FILES_AT_ONCE: usize = 5_000;

/// How many bytes one git stores at most, unless a single file is larger. A slow machine stores
/// this many in a few seconds.
const BYTES_AT_ONCE: u64 = 128 * 1024 * 1024;

/// From how many files on git stores a batch in one pack, and not each file in a file of its own.
///
/// Git waits for the disk once for each file it writes, which takes several milliseconds on a
/// slow Mac. A small batch stays out of a pack, since a store with many packs is slow to read.
const FILES_FOR_A_PACK: usize = 1_000;

/// How git stores files, each in a file of its own.
const STORE: &[&str] = &["update-index", "--add", "--remove", "--replace"];

/// As [`STORE`], with every file larger than a byte written straight to one pack.
///
/// The links and the smallest files among them still get files of their own. Git is told to flush
/// those one by one: when it gathers them for one flush, it loses the pack.
const STORE_IN_A_PACK: &[&str] = &[
    "-c",
    "core.bigFileThreshold=1",
    "-c",
    "core.fsyncMethod=fsync",
    "update-index",
    "--add",
    "--remove",
    "--replace",
];

/// Takes `paths` out of the index. One that is not in it is no failure.
pub(crate) fn drop_paths(
    git: &WorkspaceGit,
    paths: &[WorkspacePath],
) -> Result<(), CheckpointFailure> {
    match update(git, &["update-index", "--force-remove"], paths)? {
        Updated::Done { .. } => Ok(()),
        Updated::Refused(path) => Err(failure(&format!("git cannot forget {path}"))),
    }
}

/// How many of `files` the next git stores.
pub(crate) fn next_batch(files: &[ToStore]) -> usize {
    let mut bytes = 0;
    let fitting = files.iter().take(FILES_AT_ONCE).take_while(|file| {
        bytes += file.bytes;
        bytes <= BYTES_AT_ONCE
    });
    fitting.count().max(1).min(files.len())
}

/// Stores what is at the paths of `files` now, and returns the ones git did not store, which
/// then are not in the index. A file that has vanished is taken out of the index.
///
/// `stored` hears how many files are done, after each batch of them.
pub(crate) fn store_files(
    git: &WorkspaceGit,
    files: &[ToStore],
    stored: &mut dyn FnMut(usize),
) -> Result<Vec<LeftOut>, CheckpointFailure> {
    let mut refused = Vec::new();
    let mut left_out = Vec::new();
    let mut done = 0;
    while done < files.len() {
        let batch = &files[done..done + next_batch(&files[done..])];
        done += batch.len();
        let mut paths: Vec<_> = batch.iter().map(|file| file.path.clone()).collect();
        let store = git.store_git().store();
        let mut in_a_pack = batch.len() >= FILES_FOR_A_PACK;
        if in_a_pack {
            // The packs of a large workspace are many, so the next tidying makes them one.
            note_packing(store).map_err(|error| cannot_pack(&error))?;
        }
        let passed_over = loop {
            let how = if in_a_pack { STORE_IN_A_PACK } else { STORE };
            match update(git, how, &paths) {
                Ok(Updated::Done { passed_over }) => break passed_over,
                // Git stops at the first path it refuses and keeps nothing of the index, so the
                // rest is sent again.
                Ok(Updated::Refused(path)) => {
                    paths.retain(|other| *other != path);
                    refused.push(path);
                }
                // With a pack, git does not always say which file it failed at, as when one
                // shrinks while it is read. Without one it does, and any other failure comes
                // again.
                Err(_) if in_a_pack => in_a_pack = false,
                Err(failure) => return Err(failure),
            }
            remove_half_packs(store).map_err(|error| cannot_pack(&error))?;
        };
        left_out.extend(passed_over.into_iter().map(|path| LeftOut {
            path,
            reason: LeftOutReason::GitName,
        }));
        stored(done);
    }
    drop_paths(git, &refused)?;
    left_out.extend(refused.into_iter().map(|path| LeftOut {
        path,
        reason: LeftOutReason::Unreadable,
    }));
    Ok(left_out)
}

/// How one `git update-index` ended.
enum Updated {
    Done {
        /// The paths it took no notice of, because of their names.
        passed_over: Vec<WorkspacePath>,
    },
    /// It stopped at this path.
    Refused(WorkspacePath),
}

fn update(
    git: &WorkspaceGit,
    how: &[&str],
    paths: &[WorkspacePath],
) -> Result<Updated, CheckpointFailure> {
    if paths.is_empty() {
        return Ok(Updated::Done {
            passed_over: Vec::new(),
        });
    }
    let cannot = |error: io::Error| failure(&format!("updating the store's index failed: {error}"));
    let mut child = git
        .command()
        .and_then(|mut command| {
            command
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
    let problem = String::from_utf8_lossy(&ended.stderr);
    if ended.status.success() {
        return Ok(Updated::Done {
            passed_over: passed_over(paths, &ended.stderr),
        });
    }
    let failure = failure(&format!(
        "updating the store's index failed: {}",
        why_it_failed(&ended)
    ));
    if failure == CheckpointFailure::DiskFull || is_the_stores(&problem) {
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

/// Whether git stopped at a path because it cannot write the store, and not because it cannot
/// read the file. Its last words are the same.
fn is_the_stores(problem: &str) -> bool {
    problem.contains(": failed to insert into database") && !problem.contains("while indexing")
}

/// The `paths` that git said it takes no notice of. It counts that as a success.
fn passed_over(paths: &[WorkspacePath], said: &[u8]) -> Vec<WorkspacePath> {
    const WORDS: &[u8] = b"Ignoring path ";
    let holds = |line: &[u8]| said.windows(line.len()).any(|part| part == line);
    if !holds(WORDS) {
        return Vec::new();
    }
    let is_named = |path: &&WorkspacePath| holds(&[WORDS, path.as_bytes(), b"\n"].concat());
    paths.iter().filter(is_named).cloned().collect()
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
    use std::ffi::OsStr;
    use std::fs::{self, File, Permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::checkpoint_store::git_program::find_git;
    use crate::checkpoint_store::index_file::IndexFile;
    use crate::checkpoint_store::store_folder::prepare_store;
    use crate::checkpoint_store::store_git::StoreGit;

    /// A scratch folder for one test, with a store in its `store` and git on its workspace `work`.
    fn scratch(name: &str) -> (PathBuf, WorkspaceGit) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("index-update-{name}-{}", std::process::id()));
        let (work, store) = (root.join("work"), root.join("store"));
        for folder in [&work, &store] {
            fs::create_dir_all(folder).expect("the build's folder is writable");
        }
        let lock = File::create(store.join("lock")).expect("the store is writable");
        let git = StoreGit::new(find_git().expect("git is installed"), store, lock);
        prepare_store(&git).expect("the store can be made");
        let work = work.canonicalize().expect("the workspace was just made");
        let git = WorkspaceGit::new(git, work).expect("the ignore files are read");
        (root, git)
    }

    #[test]
    fn a_store_that_cannot_be_written_is_a_failure_and_no_files_fault() {
        if nix::unistd::geteuid().is_root() {
            // Root can write into every folder.
            return;
        }
        let (root, git) = scratch("closed");
        fs::write(root.join("work/a"), "a").unwrap();
        let objects = root.join("store/objects");
        fs::set_permissions(&objects, Permissions::from_mode(0o500)).unwrap();
        let file = ToStore {
            path: WorkspacePath::new("a").unwrap(),
            mode: None,
            bytes: 1,
        };
        let stored = store_files(&git, &[file], &mut |_| ());
        fs::set_permissions(&objects, Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert!(
            matches!(&stored, Err(CheckpointFailure::GitFailed { .. })),
            "{stored:?}"
        );
    }

    #[test]
    fn a_git_that_ends_without_a_word_still_leaves_a_reason() {
        let (root, git) = scratch("silent");
        let store = root.join("store");
        let lock = File::open(store.join("lock")).unwrap();
        let silent = StoreGit::new("/usr/bin/false".into(), store, lock);
        let git = WorkspaceGit::new(silent, git.workspace().to_owned()).unwrap();
        let dropped = drop_paths(&git, &[WorkspacePath::new("a").unwrap()]);
        fs::remove_dir_all(&root).unwrap();
        let problem = "updating the store's index failed: git ended with exit status: 1";
        assert_eq!(dropped, Err(failure(problem)));
    }

    #[test]
    fn a_path_git_refuses_is_named_and_the_others_are_stored() {
        let (root, git) = scratch("refused");
        let (work, store) = (root.join("work"), root.join("store"));
        fs::create_dir(work.join("real")).unwrap();
        for name in ["a", "real/odd\x01\tname\n", "z"] {
            fs::write(work.join(name), name).unwrap();
        }
        symlink("real", work.join("link")).unwrap();

        let path = |text: &str| WorkspacePath::new(text).unwrap();
        // As if the folder turned into a link, and a file vanished, after they were looked at.
        let odd = path("link/odd\x01\tname\n");
        let named_as_git = path(".GIT/x");
        fs::create_dir(work.join(".GIT")).unwrap();
        fs::write(work.join(".GIT/x"), "x").unwrap();
        let paths = ["a", "gone", "link/odd\x01\tname\n", ".GIT/x", "z"];
        let files = paths.map(|name| ToStore {
            path: path(name),
            mode: None,
            bytes: 1,
        });
        let mut stored = 0;
        let left_out = store_files(&git, &files, &mut |count| stored = count);
        let index = IndexFile::read(&store);
        fs::remove_dir_all(&root).unwrap();
        let expected = [
            (named_as_git, LeftOutReason::GitName),
            (odd, LeftOutReason::Unreadable),
        ];
        assert_eq!(
            left_out,
            Ok(expected
                .map(|(path, reason)| LeftOut { path, reason })
                .to_vec())
        );
        assert_eq!(stored, 5);
        let index = index.unwrap();
        assert_eq!(index.files(), 2);
        assert_eq!((index.size(b"a"), index.size(b"z")), (Some(1), Some(1)));
    }

    #[test]
    fn many_files_still_share_a_pack_when_git_refuses_one_of_them() {
        let (root, git) = scratch("refused-many");
        let (work, store) = (root.join("work"), root.join("store"));
        fs::create_dir(work.join("real")).unwrap();
        symlink("real", work.join("link")).unwrap();
        let mut names: Vec<_> = (0..FILES_FOR_A_PACK).map(|n| format!("a{n}")).collect();
        names.push("link/x".to_owned());
        for name in &names {
            fs::write(work.join(name), "alike").unwrap();
        }
        let files: Vec<_> = names
            .iter()
            .map(|name| ToStore {
                path: WorkspacePath::new(name.as_str()).unwrap(),
                mode: None,
                bytes: 5,
            })
            .collect();
        let left_out = store_files(&git, &files, &mut |_| ());
        let index = IndexFile::read(&store);
        let packs: Vec<_> = fs::read_dir(store.join("objects/pack"))
            .unwrap()
            .map(|file| file.unwrap().path().extension().map(OsStr::to_owned))
            .collect();
        fs::remove_dir_all(&root).unwrap();
        let refused = LeftOut {
            path: WorkspacePath::new("link/x").unwrap(),
            reason: LeftOutReason::Unreadable,
        };
        assert_eq!(left_out, Ok(vec![refused]));
        assert_eq!(index.unwrap().files(), FILES_FOR_A_PACK as u64);
        // One pack, and nothing that the first try left.
        let whole = packs.iter().flatten().filter(|end| *end == "pack").count();
        assert_eq!((whole, packs.contains(&None)), (1, false), "{packs:?}");
    }

    #[test]
    fn a_batch_ends_at_its_limit_on_files_or_bytes_and_holds_one_at_least() {
        let files = |count: usize, bytes: u64| {
            let file = ToStore {
                path: WorkspacePath::new("a").unwrap(),
                mode: None,
                bytes,
            };
            vec![file; count]
        };
        assert_eq!(next_batch(&files(FILES_AT_ONCE + 1, 0)), FILES_AT_ONCE);
        assert_eq!(next_batch(&files(3, BYTES_AT_ONCE / 2)), 2);
        assert_eq!(next_batch(&files(2, BYTES_AT_ONCE + 1)), 1);
        assert_eq!(next_batch(&files(3, 1)), 3);
    }

    #[test]
    fn a_store_that_cannot_be_written_is_told_apart_from_a_file_that_cannot_be_read() {
        let store = "error: insufficient permission for adding an object to repository database x\n\
                     error: a: failed to insert into database\nfatal: Unable to process path a\n";
        assert!(is_the_stores(store));
        let file = "error: read error while indexing a: Input/output error\n\
                    error: a: failed to insert into database\nfatal: Unable to process path a\n";
        assert!(!is_the_stores(file));
        let closed = "error: open(\"a\"): Permission denied\nerror: unable to index file 'a'\n\
                      fatal: Unable to process path a\n";
        assert!(!is_the_stores(closed));
    }
}
