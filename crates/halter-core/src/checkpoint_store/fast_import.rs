//! Writes contents and one snapshot into the store through a single `git fast-import`.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use jiff::Timestamp;

use crate::checkpoint_store::large_folders::LargeFolder;
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::store_git::{StoreGit, why_it_failed};
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// Up to how many objects git gives each a file of its own, since a store with many packs is slow
/// to read. More stay in one pack.
pub(crate) const OBJECTS_FOR_A_PACK: usize = 100;

/// Contents that the store has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Contents {
    /// Those just given to git, by the number it was given for them.
    Given(usize),
    /// Those the store had before, by their id.
    Stored(String),
}

/// How many answers are asked for before the first is read. Git stops reading when nobody takes its
/// answers, and a pipe holds a few hundred of them.
const ASKED_AT_ONCE: usize = 200;

/// How many files of one folder have the folder moved while they are put into it. Git finds a file's
/// folder three times for a move and once for each file without one.
const FILES_FOR_A_MOVE: usize = 8;

/// How git tells a stored file's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoredAs {
    File,
    Program,
    Link,
}

impl StoredAs {
    /// Git's own word for it.
    pub(crate) fn mode(self) -> &'static str {
        match self {
            StoredAs::File => "100644",
            StoredAs::Program => "100755",
            StoredAs::Link => "120000",
        }
    }
}

/// One file or link of a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredFile {
    pub(crate) path: WorkspacePath,
    pub(crate) stored_as: StoredAs,
    pub(crate) contents: Contents,
}

/// A snapshot to write: the files of an earlier one with some of them replaced.
pub(crate) struct NewSnapshot<'a> {
    /// The session's reference, which then names it.
    pub(crate) reference: &'a str,
    /// The session's snapshot before it.
    pub(crate) parent: Option<&'a str>,
    /// The top folder of the earlier snapshot.
    pub(crate) tree: &'a str,
    /// The paths taken out of it, with all below them.
    pub(crate) removed: &'a BTreeSet<WorkspacePath>,
    /// The folders whose new lists the store has already, for these removed paths and files.
    pub(crate) large_folders: &'a [LargeFolder],
    /// The files put in after that.
    pub(crate) files: &'a [StoredFile],
    /// A name that nothing in the top folder has, neither before nor after.
    pub(crate) free_name: &'a str,
    pub(crate) message: &'a str,
    pub(crate) taken: Timestamp,
}

/// A written snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) id: String,
    /// The id of its top folder.
    pub(crate) tree: String,
}

/// A git that takes contents and a snapshot. It moves a reference only when it ends well, after
/// everything is flushed to disk.
pub(crate) struct FastImport {
    git: Child,
    orders: BufWriter<ChildStdin>,
    answers: BufReader<ChildStdout>,
    /// How many things have a number so far.
    numbered: usize,
}

/// Runs `work` with a git that takes contents, and waits for that git to end. Fails when either
/// does, and then no reference has moved.
pub(crate) fn import<T>(
    git: &StoreGit,
    work: impl FnOnce(&mut FastImport) -> io::Result<T>,
) -> Result<T, CheckpointFailure> {
    let cannot = |why: &str| failure(&format!("storing the changed files failed: {why}"));
    let started = FastImport::start(git);
    let mut import = started.map_err(|error| cannot(&error.to_string()))?;
    let worked = work(&mut import).and_then(|done| {
        // Without this word git takes the end of its input for a Halter that died.
        import.orders.write_all(b"done\n")?;
        import.orders.flush()?;
        Ok(done)
    });
    let FastImport { git, orders, .. } = import;
    // What is left in it is not sent: after a failure git must not take half an order for one.
    drop(orders.into_parts());
    let ended = git.wait_with_output();
    let ended = ended.map_err(|error| cannot(&error.to_string()))?;
    let git_is_gone = |error: &io::Error| {
        matches!(
            error.kind(),
            io::ErrorKind::BrokenPipe | io::ErrorKind::UnexpectedEof
        )
    };
    match worked {
        // Git fails after this too, but only since its input ends early.
        Err(error) if !git_is_gone(&error) => Err(cannot(&error.to_string())),
        _ if !ended.status.success() => Err(cannot(&why_it_failed(&ended))),
        worked => worked.map_err(|error| cannot(&error.to_string())),
    }
}

impl FastImport {
    fn start(git: &StoreGit) -> io::Result<FastImport> {
        let limit = format!("fastimport.unpackLimit={OBJECTS_FOR_A_PACK}");
        let mut git = git
            .command()?
            // On a disk that ignores letter case git would keep a name's old spelling.
            .args(["-c", "core.ignoreCase=false", "-c", &limit])
            // When git gathers what it writes for one flush, it does not say that a full disk kept
            // some of it out of the store.
            .args(["-c", "core.fsyncMethod=fsync"])
            // Looking for a likeness between contents costs more time than it saves room.
            .args(["fast-import", "--quiet", "--done", "--depth=0"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let piped = "git was started with its input and output on pipes";
        let orders = BufWriter::new(git.stdin.take().expect(piped));
        let answers = BufReader::new(git.stdout.take().expect(piped));
        Ok(FastImport {
            git,
            orders,
            answers,
            numbered: 0,
        })
    }

    /// Stores `bytes`.
    pub(crate) fn store(&mut self, bytes: &[u8]) -> io::Result<Contents> {
        self.numbered += 1;
        writeln!(self.orders, "blob\nmark :{}", self.numbered)?;
        self.data(bytes)?;
        Ok(Contents::Given(self.numbered))
    }

    /// The id of each of `contents`.
    pub(crate) fn ids_of(&mut self, contents: &[Contents]) -> io::Result<Vec<String>> {
        let mut ids = Vec::new();
        for some in contents.chunks(ASKED_AT_ONCE) {
            for contents in some {
                if let Contents::Given(number) = contents {
                    writeln!(self.orders, "get-mark :{number}")?;
                }
            }
            self.orders.flush()?;
            for contents in some {
                ids.push(match contents {
                    Contents::Given(_) => self.answer()?,
                    Contents::Stored(id) => id.clone(),
                });
            }
        }
        Ok(ids)
    }

    /// Writes `snapshot`.
    pub(crate) fn write(&mut self, snapshot: &NewSnapshot<'_>) -> io::Result<Written> {
        self.numbered += 1;
        let number = self.numbered;
        let taken = snapshot.taken.as_second();
        writeln!(self.orders, "commit {}\nmark :{number}", snapshot.reference)?;
        for who in ["author", "committer"] {
            writeln!(self.orders, "{who} Halter <> {taken} +0000")?;
        }
        self.data(snapshot.message.as_bytes())?;
        if let Some(parent) = snapshot.parent {
            writeln!(self.orders, "from {parent}")?;
        }
        writeln!(self.orders, "M 040000 {} \"\"", snapshot.tree)?;
        let large = snapshot.large_folders;
        let with_new_list: HashSet<_> = large.iter().map(|folder| folder.path.clone()).collect();
        let is_left = |path: &&WorkspacePath| {
            with_new_list.is_empty() || !with_new_list.contains(&path.folder())
        };
        // A new list says nothing of the changes further down, and it takes the place of all that is
        // there. So the orders go from the top down, and a folder goes before its new list comes.
        let mut orders: Vec<_> = large
            .iter()
            .map(|folder| (folder.path.as_ref(), Some(folder.id.as_str())))
            .collect();
        let removed = snapshot.removed.iter().filter(is_left);
        orders.extend(removed.map(|path| (Some(path), None)));
        orders.sort_unstable();
        for (path, new_list) in orders {
            match new_list {
                Some(id) => write!(self.orders, "M 040000 {id} ")?,
                None => self.orders.write_all(b"D ")?,
            }
            match path {
                Some(path) => self.path(path)?,
                None => self.orders.write_all(b"\"\"")?,
            }
            self.orders.write_all(b"\n")?;
        }
        let files: Vec<_> = snapshot.files.iter().collect();
        for files in files.chunk_by(|one, next| one.path.folder() == next.path.folder()) {
            if is_left(&&files[0].path) {
                self.put_into_folder(files, snapshot.free_name)?;
            }
        }
        // The empty line ends the snapshot, so that git can tell its ids.
        write!(self.orders, "\nls :{number} \"\"\nget-mark :{number}\n")?;
        self.orders.flush()?;
        // Git answers with the mode, the word `tree`, the id, a tab and the empty path.
        let about = self.answer()?;
        let tree = about.split([' ', '\t']).nth(2).unwrap_or_default();
        Ok(Written {
            tree: tree.to_owned(),
            id: self.answer()?,
        })
    }

    /// Puts `files`, which are all in one folder, into the snapshot being written.
    ///
    /// For each file git goes through the names beside its folder, and through those beside each
    /// folder above it, which takes long where one of them holds thousands of folders. So a folder
    /// that gets many files stands in the top folder under `free_name` until it has them, unless it
    /// is in the top folder anyway.
    fn put_into_folder(&mut self, files: &[&StoredFile], free_name: &str) -> io::Result<()> {
        let folder = files[0].path.folder();
        let is_moved =
            |folder: &WorkspacePath| files.len() >= FILES_FOR_A_MOVE && folder.folder().is_some();
        let Some(folder) = folder.filter(is_moved) else {
            return files.iter().try_for_each(|file| self.file(file, None));
        };
        let away = WorkspacePath::below(None, OsStr::new(free_name));
        // Git moves only what is there, and with its first file the folder is.
        self.file(files[0], None)?;
        self.rename(&folder, &away)?;
        for file in &files[1..] {
            self.file(file, Some(&away))?;
        }
        self.rename(&away, &folder)
    }

    /// Puts `file` into the snapshot being written, in its own folder or in the one given.
    fn file(&mut self, file: &StoredFile, folder: Option<&WorkspacePath>) -> io::Result<()> {
        let mode = file.stored_as.mode();
        match &file.contents {
            Contents::Given(number) => write!(self.orders, "M {mode} :{number} ")?,
            Contents::Stored(id) => write!(self.orders, "M {mode} {id} ")?,
        }
        match folder {
            Some(folder) => self.path(&folder.join(file.path.name()))?,
            None => self.path(&file.path)?,
        }
        self.orders.write_all(b"\n")
    }

    fn rename(&mut self, from: &WorkspacePath, to: &WorkspacePath) -> io::Result<()> {
        self.orders.write_all(b"R ")?;
        self.path(from)?;
        self.orders.write_all(b" ")?;
        self.path(to)?;
        self.orders.write_all(b"\n")
    }

    /// Has `reference` name the snapshot `id` once more, in place of the one just written.
    pub(crate) fn go_back(&mut self, reference: &str, id: &str) -> io::Result<()> {
        write!(self.orders, "reset {reference}\nfrom {id}\n\n")
    }

    fn data(&mut self, bytes: &[u8]) -> io::Result<()> {
        writeln!(self.orders, "data {}", bytes.len())?;
        self.orders.write_all(bytes)?;
        self.orders.write_all(b"\n")
    }

    /// Writes `path` in quotes. Git reads any other byte as it is.
    fn path(&mut self, path: &WorkspacePath) -> io::Result<()> {
        self.orders.write_all(b"\"")?;
        for &byte in path.as_bytes() {
            match byte {
                b'\n' => self.orders.write_all(b"\\n")?,
                b'"' | b'\\' => self.orders.write_all(&[b'\\', byte])?,
                _ => self.orders.write_all(&[byte])?,
            }
        }
        self.orders.write_all(b"\"")
    }

    fn answer(&mut self) -> io::Result<String> {
        let mut line = String::new();
        self.answers.read_line(&mut line)?;
        match line.strip_suffix('\n') {
            Some(answer) => Ok(answer.to_owned()),
            None => Err(io::ErrorKind::UnexpectedEof.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::Path;

    use super::*;
    use crate::checkpoint_store::git_program::find_git;
    use crate::checkpoint_store::store_folder::prepare_store;

    #[test]
    fn what_failed_is_told_and_not_that_git_got_no_more() {
        let store = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("fast-import-{}", std::process::id()));
        fs::create_dir_all(&store).unwrap();
        let lock = File::create(store.join("lock")).unwrap();
        let git = StoreGit::new(find_git().unwrap(), store.clone(), lock);
        prepare_store(&git).unwrap();
        let told = |work: fn(&mut FastImport) -> io::Result<()>| {
            import(&git, work).unwrap_err().to_string()
        };
        let own = told(|_| Err(io::Error::other("the workspace is gone")));
        assert!(own.ends_with("failed: the workspace is gone"), "{own}");
        // Git ends at an order that it does not know, and its answer never comes.
        let gits = told(|import| {
            import.orders.write_all(b"nonsense\n")?;
            import.orders.flush()?;
            import.answer().map(drop)
        });
        assert!(gits.contains("nonsense"), "{gits}");
        fs::remove_dir_all(&store).unwrap();
    }
}
