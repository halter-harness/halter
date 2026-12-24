//! Drops the snapshots of sessions that ended long ago, and packs the store.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::serve_job::{StorePaths, locked_git, take_lock};
use crate::checkpoint_store::snapshot::{failure, read_commit};
use crate::checkpoint_store::store_folder::{
    PROGRAM_REFERENCES, SESSION_REFERENCES, remove_leftovers, write_whole,
};
use crate::checkpoint_store::store_git::{StoreGit, output_of, why_it_failed};
use crate::checkpoint_store::store_lock::StoreLock;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;

/// The store's file with the time of its last sweep, in seconds.
const SWEPT_FILE: &str = "swept";

/// How long after a sweep the next one is due.
const BETWEEN_SWEEPS: SignedDuration = SignedDuration::from_hours(24);

/// How many loose objects a packed store may hold before it is packed again.
const LOOSE_OBJECTS: usize = 10_000;

/// The store's file that is there from the moment it needs packing until that is done.
const TO_PACK_FILE: &str = "to-pack";

/// What a tidying did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Tidied {
    /// How many sessions lost their snapshots.
    pub dropped_sessions: usize,
    /// Whether the store was packed.
    pub packed: bool,
}

/// Drops the snapshots of every session that took its last one more than `keep_days` ago, at
/// most once a day, and packs the store when it needs it: when it has never been packed, when
/// snapshots were dropped, when a snapshot stored many files at once in packs of their own, and
/// when it holds more than 10,000 loose objects. Packing also removes what no snapshot holds.
///
/// Other sessions go on taking snapshots beside it. It holds the store's lock only at its start
/// and at its end, and not while it packs, which takes minutes for a large store. While another
/// session tidies the store, this does nothing. Killed part way, it has lost no snapshot that
/// is to stay, and the next one does the rest.
pub async fn tidy(
    paths: &StorePaths,
    keep_days: u32,
    clock: &impl Clock,
) -> Result<Tidied, CheckpointFailure> {
    let keep = SignedDuration::from_hours(24 * i64::from(keep_days));
    let tidying = StoreLock::try_take_tidying(&paths.store);
    let Some(tidying) = tidying.map_err(|error| cannot_pack(&error))? else {
        return Ok(Tidied::default());
    };
    let (dropped_sessions, packed) = {
        let lock = take_lock(paths, clock).await?;
        let git = locked_git(paths, &lock).map_err(|error| failure(&error.to_string()))?;
        let dropped = sweep(&git, keep, clock.now())?;
        (
            dropped,
            start_packing(&paths.store).map_err(|error| cannot_pack(&error))?,
        )
    };
    if packed {
        // Git gets this lock in place of the store's, and keeps it even when Halter dies.
        let git = locked_git(paths, &tidying).map_err(|error| failure(&error.to_string()))?;
        let pack = write_pack(&git)?;
        let lock = take_lock(paths, clock).await?;
        let git = locked_git(paths, &lock).map_err(|error| failure(&error.to_string()))?;
        remove_what_it_replaces(&git, pack.as_deref())?;
    }
    Ok(Tidied {
        dropped_sessions,
        packed,
    })
}

/// Drops the sessions that are too old, unless the last sweep was less than a day before `now`.
/// Returns how many those were.
fn sweep(git: &StoreGit, keep: SignedDuration, now: Timestamp) -> Result<usize, CheckpointFailure> {
    let swept_file = git.store().join(SWEPT_FILE);
    let last = fs::read_to_string(&swept_file)
        .ok()
        .and_then(|text| Timestamp::from_second(text.trim().parse().ok()?).ok());
    // A time still to come is from a clock that was wrong.
    if last.is_some_and(|last| last <= now && now.duration_since(last) < BETWEEN_SWEEPS) {
        return Ok(0);
    }
    remove_leftovers(git.store())?;
    let old = old_references(git, keep, now)?;
    if !old.is_empty() {
        // Written first. Once the references are gone, nothing else tells that their files are
        // still there.
        note_packing(git.store()).map_err(|error| cannot_pack(&error))?;
        delete_references(git, &old)?;
    }
    write_whole(&swept_file, now.as_second().to_string().as_bytes())
        .map_err(|error| failure(&format!("noting the time of the sweep failed: {error}")))?;
    let sessions = old.iter().filter(|it| it.starts_with(SESSION_REFERENCES));
    Ok(sessions.count())
}

/// The references of the sessions and the programs whose last snapshot is older than `keep`, or is no longer in
/// the store, since git packs no store with such a reference.
///
/// A session whose last snapshot is there and cannot be read stays, and does not stop the
/// others from being dropped.
fn old_references(
    git: &StoreGit,
    keep: SignedDuration,
    now: Timestamp,
) -> Result<Vec<String>, CheckpointFailure> {
    let listed = output_of(
        "listing the sessions with snapshots",
        git.command().map(|mut command| {
            command
                .args(["for-each-ref", "--format=%(objectname) %(refname)"])
                .args([SESSION_REFERENCES, PROGRAM_REFERENCES]);
            command
        }),
    )?;
    let mut reader = ObjectReader::start(git)?;
    let mut is_old = |id: &str| match reader.read(id) {
        Ok(Some(commit)) => read_commit(id.to_owned(), &String::from_utf8_lossy(&commit))
            .is_some_and(|last| now.duration_since(last.taken) > keep),
        Ok(None) => true,
        Err(_) => false,
    };
    let listed = String::from_utf8_lossy(&listed);
    Ok(listed
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(id, _)| is_old(id))
        .map(|(_, reference)| reference.to_owned())
        .collect())
}

fn delete_references(git: &StoreGit, references: &[String]) -> Result<(), CheckpointFailure> {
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
        let why = why_it_failed(&ended);
        return Err(failure(&format!("{job} failed: {why}")));
    }
    sent.map_err(cannot)
}

/// Whether the store needs packing. When it does, this notes it, so a packing that is killed is
/// done again, and removes what a killed one left.
///
/// The caller holds the store's lock and the one of tidying, so no git is writing a pack.
fn start_packing(store: &Path) -> io::Result<bool> {
    let objects = store.join("objects");
    let packs = PackFiles::list(&objects.join("pack"))?;
    let most = if packs.whole { LOOSE_OBJECTS } else { 0 };
    if !store.join(TO_PACK_FILE).exists() && loose_objects(&objects)?.len() <= most {
        return Ok(false);
    }
    note_packing(store)?;
    packs.remove_left_behind(&objects.join("pack"))?;
    Ok(true)
}

/// Removes the packs that a git left half written, which can be large. While a session tidies the
/// store it may be writing one, so then this leaves them to the next call.
///
/// The caller holds the store's lock.
pub(crate) fn remove_half_packs(store: &Path) -> io::Result<()> {
    let folder = store.join("objects/pack");
    if PackFiles::list(&folder)?.left_behind.is_empty() {
        return Ok(());
    }
    let Some(_tidying) = StoreLock::try_take_tidying(store)? else {
        return Ok(());
    };
    // What a tidying was writing at the first look can be whole now.
    PackFiles::list(&folder)?.remove_left_behind(&folder)
}

/// Has the next tidying pack the store.
pub(crate) fn note_packing(store: &Path) -> io::Result<()> {
    write_whole(&store.join(TO_PACK_FILE), b"")
}

/// The files in the store's folder of packs.
struct PackFiles {
    /// Whether there is a pack that git can use.
    whole: bool,
    /// The names of files that a killed git left half done.
    left_behind: Vec<String>,
}

impl PackFiles {
    fn list(folder: &Path) -> io::Result<PackFiles> {
        let names = fs::read_dir(folder)?
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect::<io::Result<Vec<String>>>()?;
        // Git writes a pack's index last, and does not see a pack without one. The names it
        // gives files until they are whole, `tmp_pack_x` and `.tmp-1-pack-x.pack`, have none
        // either.
        let left_behind = |name: &&String| {
            let pack = name.split('.').next().unwrap_or(name);
            !names.contains(&format!("{pack}.idx"))
        };
        let (left_behind, whole): (Vec<_>, Vec<_>) = names.iter().partition(left_behind);
        Ok(PackFiles {
            whole: !whole.is_empty(),
            left_behind: left_behind.into_iter().cloned().collect(),
        })
    }

    fn remove_left_behind(&self, folder: &Path) -> io::Result<()> {
        self.left_behind
            .iter()
            .try_for_each(|name| fs::remove_file(folder.join(name)))
    }
}

/// The files that hold one object each, by the ids that their places stand for. A file that git
/// has not finished has a name that is no id.
fn loose_objects(objects: &Path) -> io::Result<HashMap<String, PathBuf>> {
    let mut loose = HashMap::new();
    for folder in fs::read_dir(objects)? {
        let folder = folder?;
        // They lie in folders named by the first two digits of their ids.
        let start = folder.file_name().to_string_lossy().into_owned();
        if start.len() != 2 {
            continue;
        }
        for file in fs::read_dir(folder.path())? {
            let file = file?;
            let id = format!("{start}{}", file.file_name().to_string_lossy());
            loose.insert(id, file.path());
        }
    }
    Ok(loose)
}

/// Packs what the snapshots and the index hold now. Everything stays in the store, in this pack
/// or where it was. Returns the name of the pack, or none when they hold nothing.
fn write_pack(git: &StoreGit) -> Result<Option<String>, CheckpointFailure> {
    let written = output_of(
        PACKING,
        git.command().map(|mut command| {
            command
                .args([
                    "pack-objects",
                    "--quiet",
                    "--non-empty",
                    "--delta-base-offset",
                    // A snapshot of many files left them in packs uncompressed against each
                    // other, and git takes what is in one pack for as small as it gets.
                    "--no-reuse-delta",
                ])
                // The index too: the next snapshot counts on what it holds.
                .args(["--all", "--indexed-objects"])
                .arg(git.store().join("objects/pack/pack"));
            command
        }),
    )?;
    let id = String::from_utf8_lossy(&written).trim().to_owned();
    if id.is_empty() {
        return Ok(None);
    }
    // The files that are in the pack now go here already. That is slow when they are many, and
    // others would wait for it under the store's lock.
    remove_loose_copies(git, &id)?;
    Ok(Some(format!("pack-{id}.pack")))
}

/// Removes the file of each object that is also in the pack `id`, and leaves its folder.
///
/// `git prune-packed` removes the folder too when it is empty. A snapshot runs beside this, and
/// its git may be about to move a new file there. Git then loses the file, prints an error and
/// still reports success.
fn remove_loose_copies(git: &StoreGit, id: &str) -> Result<(), CheckpointFailure> {
    let objects = git.store().join("objects");
    let index = File::open(objects.join(format!("pack/pack-{id}.idx")));
    let index = index.map_err(|error| cannot_pack(&error))?;
    let listed = output_of(
        PACKING,
        git.command().map(|mut command| {
            command.arg("show-index").stdin(index);
            command
        }),
    )?;
    // Each line holds a place in the pack, the object's id and a checksum.
    let listed = String::from_utf8_lossy(&listed);
    let ids = listed
        .lines()
        .filter_map(|line| line.split(' ').nth(1)?.split_at_checked(2));
    for (folder, name) in ids {
        // Most have no file of their own. One that cannot be removed only takes up room, since
        // the pack holds it too, and it must not keep the rest from being tidied.
        let _ = fs::remove_file(objects.join(folder).join(name));
    }
    Ok(())
}

/// Removes everything that is in `pack` a second time and everything that nothing holds. What
/// snapshots stored since `pack` was started goes into a second, small pack.
///
/// The caller holds the store's lock. A snapshot that finds its files in the store writes
/// nothing, so without the lock it could rely on one that is about to be removed.
fn remove_what_it_replaces(git: &StoreGit, pack: Option<&str>) -> Result<(), CheckpointFailure> {
    output_of(
        PACKING,
        git.command().map(|mut command| {
            command.args(["repack", "-a", "-d", "--quiet", "--no-write-bitmap-index"]);
            command.args(pack.map(|pack| format!("--keep-pack={pack}")));
            command
        }),
    )?;
    remove_loose_that_nothing_holds(git)?;
    fs::remove_file(git.store().join(TO_PACK_FILE)).map_err(|error| cannot_pack(&error))
}

/// Removes each loose object that no snapshot holds and the index doesn't either, and with them
/// the files that a killed git had not finished.
///
/// `git prune` reads every loose object first in newer versions of git, and stops at one that
/// is damaged, such as the empty file that a power cut can leave. The store would then never be
/// tidied again. This only looks at what is held, and a damaged file goes like any other.
fn remove_loose_that_nothing_holds(git: &StoreGit) -> Result<(), CheckpointFailure> {
    let loose = loose_objects(&git.store().join("objects"));
    let mut loose = loose.map_err(|error| cannot_pack(&error))?;
    if loose.is_empty() {
        return Ok(());
    }
    let held = output_of(
        PACKING,
        git.command().map(|mut command| {
            command
                .args(["rev-list", "--objects", "--no-object-names"])
                .args(["--all", "--reflog", "--indexed-objects"]);
            command
        }),
    )?;
    for id in String::from_utf8_lossy(&held).lines() {
        loose.remove(id);
    }
    for file in loose.values() {
        // One that cannot be removed only takes up room, and must not keep the rest from being
        // tidied.
        let _ = fs::remove_file(file);
    }
    Ok(())
}

/// What failed, for the user.
const PACKING: &str = "packing the store";

pub(crate) fn cannot_pack(error: &io::Error) -> CheckpointFailure {
    failure(&format!("{PACKING} failed: {error}"))
}
