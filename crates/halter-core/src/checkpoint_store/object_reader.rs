//! Reads snapshots and stored contents back out of the store, by their ids.

use std::fs;
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use crate::checkpoint_store::snapshot::{StoredSnapshot, failure, has_no_note, read_commit};
use crate::checkpoint_store::snapshot_note::SnapshotNote;
use crate::checkpoint_store::store_git::StoreGit;
use crate::checkpoints::CheckpointFailure;

/// One git that reads any number of objects, one after the other.
///
/// Dropping it closes its input, which ends it.
pub(crate) struct ObjectReader<'a> {
    store: &'a StoreGit,
    git: Child,
    ids: ChildStdin,
    objects: BufReader<ChildStdout>,
}

impl ObjectReader<'_> {
    pub(crate) fn start(store: &StoreGit) -> Result<ObjectReader<'_>, CheckpointFailure> {
        let mut git = store
            .command()
            .and_then(|mut command| {
                command
                    .args(["cat-file", "--batch"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
            })
            .map_err(|error| cannot_read(&error))?;
        let piped = "git was started with its input and output on pipes";
        let ids = git.stdin.take().expect(piped);
        let objects = BufReader::new(git.stdout.take().expect(piped));
        Ok(ObjectReader {
            store,
            git,
            ids,
            objects,
        })
    }

    /// The contents of the object `id`, or none when the store has no such object. Fails when
    /// the store has it and git cannot read it.
    pub(crate) fn read(&mut self, id: &str) -> Result<Option<Vec<u8>>, CheckpointFailure> {
        // Git reads other words as well, such as the name of a branch.
        if !is_object_id(id) {
            return Ok(None);
        }
        let found = match self.ask_for(id) {
            Ok(None) => self.missing(id),
            found => found,
        };
        found.map_err(|error| cannot_read(&error))
    }

    /// What git answers when it is asked for the object `id`: its contents, or none when it calls
    /// the object missing. It answers nothing more after a failure.
    pub(crate) fn ask_for(&mut self, id: &str) -> Result<Option<Vec<u8>>, Error> {
        writeln!(self.ids, "{id}")?;
        let mut about = String::new();
        self.objects.read_line(&mut about)?;
        // Git answers with the id, the kind and the size, or with the id and "missing".
        let size = match about.trim_end().split(' ').collect::<Vec<_>>()[..] {
            [_, "missing"] => return Ok(None),
            [_, _, size] => size.parse::<usize>().ok(),
            _ => None,
        };
        let size = size.ok_or_else(|| Error::other(format!("git answered {about:?}")))?;
        let mut contents = vec![0; size];
        self.objects.read_exact(&mut contents)?;
        // A line break follows the contents.
        self.objects.read_exact(&mut [0])?;
        Ok(Some(contents))
    }

    /// What to answer when git calls the object `id` missing, which it also does with one that is
    /// damaged and with one it may not look for.
    fn missing(&self, id: &str) -> Result<Option<Vec<u8>>, Error> {
        let mut command = self.store.command()?;
        // It ends with 0 when the object is there, whatever it holds.
        let there = command.args(["cat-file", "-e", id]).output()?;
        if there.status.success() {
            return Err(Error::other(format!("the object {id} is damaged")));
        }
        if there.status.code() != Some(1) {
            let said = String::from_utf8_lossy(&there.stderr);
            return Err(Error::other(format!(
                "git ended with {}: {said}",
                there.status
            )));
        }
        // It ends with 1 too when it is kept out of a folder where the object can be.
        let objects = self.store.store().join("objects");
        let (folder, name) = id.split_at(2);
        let looked_for = fs::metadata(objects.join(folder).join(name)).map(drop);
        let packs = fs::read_dir(objects.join("pack")).map(drop);
        for looked in [looked_for, packs] {
            match looked {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(None)
    }

    /// The note of the snapshot `id`, or none when the store no longer has it.
    pub(crate) fn read_note(
        &mut self,
        id: &str,
    ) -> Result<Option<SnapshotNote>, CheckpointFailure> {
        let snapshot = self.read_snapshot(id)?;
        snapshot.map(|snapshot| snapshot.note()).transpose()
    }

    /// The snapshot `id`, or none when the store no longer has it.
    pub(crate) fn read_snapshot(
        &mut self,
        id: &str,
    ) -> Result<Option<StoredSnapshot>, CheckpointFailure> {
        let Some(commit) = self.read(id)? else {
            return Ok(None);
        };
        let snapshot = read_commit(id.to_owned(), &String::from_utf8_lossy(&commit));
        snapshot.map(Some).ok_or_else(|| has_no_note(id))
    }
}

impl Drop for ObjectReader<'_> {
    fn drop(&mut self) {
        // Both fail only for a git that has ended already.
        let _ = self.git.kill();
        let _ = self.git.wait();
    }
}

fn cannot_read(error: &Error) -> CheckpointFailure {
    failure(&format!("reading the checkpoint store failed: {error}"))
}

/// Whether `text` is the full id of a git object.
pub(crate) fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}
