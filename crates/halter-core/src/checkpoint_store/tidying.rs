//! Drops the snapshots of sessions that ended long ago, and packs the store.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Stdio;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::store_folder::{SESSION_REFERENCES, remove_left_locks, write_whole};
use crate::checkpoint_store::store_git::{StoreGit, output_of};
use crate::checkpoints::CheckpointFailure;

/// The store's file with the time of its last sweep, in seconds.
const SWEPT_FILE: &str = "swept";

/// How long after a sweep the next one is due.
const BETWEEN_SWEEPS: SignedDuration = SignedDuration::from_hours(24);

/// How many loose objects a packed store may hold before it is packed again.
const LOOSE_OBJECTS: usize = 10_000;

/// The file that one packing locks while it runs, so two sessions never pack at once.
const PACKING_LOCK: &str = "packing.lock";

/// The files git keeps while it packs. One that a killed git left would stop the next.
const GIT_PACKING_FILES: [&str; 2] = ["gc.pid", "gc.pid.lock"];

/// What a tidying did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Tidied {
    /// How many sessions lost their snapshots.
    pub dropped_sessions: usize,
    /// Whether the store was packed.
    pub packed: bool,
}

/// Drops the snapshots of every session whose last one is older than `keep`, and returns how
/// many sessions that were. It does nothing when the last sweep was less than a day before `now`.
///
/// The caller holds the store's lock. Killed part way, it leaves the sessions it did not come
/// to for the next sweep. The files that only a dropped snapshot held go when the store is
/// packed, two days later at the earliest.
pub fn sweep(
    git: &StoreGit,
    keep: SignedDuration,
    now: Timestamp,
) -> Result<usize, CheckpointFailure> {
    let swept_file = git.store().join(SWEPT_FILE);
    let last = fs::read_to_string(&swept_file)
        .ok()
        .and_then(|text| Timestamp::from_second(text.trim().parse().ok()?).ok());
    // A time still to come is from a clock that was wrong.
    if last.is_some_and(|last| last <= now && now.duration_since(last) < BETWEEN_SWEEPS) {
        return Ok(0);
    }
    remove_left_locks(git.store())?;
    let listed = output_of(
        "listing the sessions with snapshots",
        git.command().map(|mut command| {
            command
                .args(["for-each-ref", "--format=%(committerdate:unix) %(refname)"])
                .arg(SESSION_REFERENCES);
            command
        }),
    )?;
    let listed = String::from_utf8_lossy(&listed);
    let old: Vec<&str> = listed
        .lines()
        .filter_map(|line| {
            let (seconds, reference) = line.split_once(' ')?;
            let taken = Timestamp::from_second(seconds.parse().ok()?).ok()?;
            (now.duration_since(taken) > keep).then_some(reference)
        })
        .collect();
    if !old.is_empty() {
        delete_references(git, &old)?;
    }
    write_whole(&swept_file, now.as_second().to_string().as_bytes())
        .map_err(|error| failure(&format!("noting the time of the sweep failed: {error}")))?;
    Ok(old.len())
}

fn delete_references(git: &StoreGit, references: &[&str]) -> Result<(), CheckpointFailure> {
    let job = "dropping old snapshots";
    let cannot = |error: io::Error| failure(&format!("{job} failed: {error}"));
    let mut child = git
        .command()
        .and_then(|mut command| {
            command
                .args(["update-ref", "--stdin"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
        })
        .map_err(cannot)?;
    let lines: String = references
        .iter()
        .flat_map(|reference| ["delete ", reference, "\n"])
        .collect();
    // Git deletes nothing, and so says nothing, before it has read every line.
    let sent = child
        .stdin
        .take()
        .map_or(Ok(()), |mut input| input.write_all(lines.as_bytes()));
    let ended = child.wait_with_output().map_err(cannot)?;
    if !ended.status.success() {
        let said = String::from_utf8_lossy(&ended.stderr);
        return Err(failure(&format!("{job} failed: {}", said.trim())));
    }
    sent.map_err(cannot)
}

/// Packs the store at `store` with the git at `program` when it holds something and has never been packed, or when it holds more than
/// 10,000 loose objects. Returns whether it did. It also removes what no snapshot holds
/// any more and nothing has written for two days.
///
/// The caller does not hold the store's lock, since a large store takes minutes: other sessions
/// go on taking snapshots, and the two days keep what they are writing. While another session
/// packs the store, this does nothing. Killed part way, it leaves the store as it was.
pub fn pack(program: &Path, store: &Path) -> Result<bool, CheckpointFailure> {
    let cannot = |error: io::Error| failure(&format!("packing the store failed: {error}"));
    if !needs_packing(store).map_err(cannot)? {
        return Ok(false);
    }
    let Some(lock) = packing_lock(store).map_err(cannot)? else {
        return Ok(false);
    };
    // Git gets the lock in place of the store's, and keeps it even when Halter dies.
    let git = StoreGit::new(program.to_owned(), store.to_owned(), lock);
    for file in GIT_PACKING_FILES {
        match fs::remove_file(store.join(file)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(cannot(error)),
            _ => {}
        }
    }
    output_of(
        "packing the store",
        git.command().map(|mut command| {
            command.args(["gc", "--quiet", "--prune=2.days.ago"]);
            command
        }),
    )?;
    Ok(true)
}

/// The lock of a packing, or none while another one runs.
fn packing_lock(store: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(store.join(PACKING_LOCK))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn needs_packing(store: &Path) -> io::Result<bool> {
    let objects = store.join("objects");
    let has_pack = fs::read_dir(objects.join("pack"))?
        .filter_map(Result::ok)
        .any(|entry| {
            Path::new(&entry.file_name())
                .extension()
                .is_some_and(|end| end == "pack")
        });
    let mut loose = 0;
    for folder in fs::read_dir(objects)? {
        let folder = folder?;
        // The loose objects lie in folders named by the first two digits of their ids.
        if folder.file_name().len() == 2 {
            loose += fs::read_dir(folder.path())?.count();
        }
    }
    Ok(loose > if has_pack { LOOSE_OBJECTS } else { 0 })
}
