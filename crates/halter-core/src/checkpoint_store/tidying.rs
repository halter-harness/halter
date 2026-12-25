//! Drops the snapshots of sessions that ended long ago, and packs the store.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::marker_folder::remove_left_behind;
use crate::checkpoint_store::object_reader::{ObjectReader, is_object_id};
use crate::checkpoint_store::pack_joining::{ToJoin, has_new_packs, note_joined};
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

/// What that file holds when only new objects need packing. Else everything does.
const NEW_ONES: &str = "new";

/// What of the store needs packing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToPack {
    /// What was stored since the last packing.
    New,
    /// Everything, and what no snapshot holds goes.
    Everything,
}

/// What a tidying did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Tidied {
    /// How many sessions lost their snapshots.
    pub dropped_sessions: usize,
    /// Whether the store was packed.
    pub packed: bool,
}

/// Drops the snapshots of every session that took its last one more than `keep_days` ago, at
/// most once a day, and packs the store when it needs it: when it has never been packed, when a
/// snapshot stored many files at once in packs of their own, when it holds more than 10,000 loose
/// objects, and when snapshots were dropped. Only in that last case does it read the whole store,
/// and remove what no snapshot holds. Otherwise it costs time for the files that are new.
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
    let (dropped_sessions, to_pack) = {
        let lock = take_lock(paths, clock).await?;
        let git = locked_git(paths, &lock).map_err(|error| failure(&error.to_string()))?;
        let dropped = sweep(&git, keep, clock.now())?;
        (
            dropped,
            start_packing(&paths.store).map_err(|error| cannot_pack(&error))?,
        )
    };
    if let Some(to_pack) = to_pack {
        let joined = match join_new(paths, &tidying, clock).await {
            Ok(lock) => Some(lock),
            // Something in the store that git can't read stops this, and not the packing of what
            // the snapshots hold.
            Err(CheckpointFailure::GitFailed { .. }) => None,
            Err(failure) => return Err(failure),
        };
        let loose = loose_objects(&paths.store.join("objects"));
        let are_few = loose.is_ok_and(|loose| loose.len() <= LOOSE_OBJECTS);
        if to_pack == ToPack::New && joined.is_some() && are_few {
            note_what_is_left(&paths.store)?;
        } else {
            // What was not joined can hold files that no one compared with each other yet.
            let how = joined.as_ref().map_or(&["--no-reuse-delta"][..], |_| &[]);
            drop(joined);
            pack_everything(paths, how, &tidying, clock).await?;
        }
    }
    Ok(Tidied {
        dropped_sessions,
        packed: to_pack.is_some(),
    })
}

/// Packs the new objects, whether a snapshot holds them or not. Returns the store's lock, so that
/// nothing new comes before the caller has noted what is done.
async fn join_new(
    paths: &StorePaths,
    tidying: &StoreLock,
    clock: &impl Clock,
) -> Result<StoreLock, CheckpointFailure> {
    // Git gets this lock in place of the store's, and keeps it even when Halter dies.
    let git = locked_git(paths, tidying).map_err(|error| failure(&error.to_string()))?;
    let loose = loose_objects(&paths.store.join("objects"));
    let mut loose = loose.map_err(|error| cannot_pack(&error))?;
    let joining = ToJoin::of(&paths.store, loose.len()).map_err(|error| cannot_pack(&error))?;
    let pack = joining
        .write_pack(&git)
        .map_err(|error| cannot_pack(&error))?;
    if let Some(id) = &pack {
        remove_loose_copies(&git, id)?;
    }
    let lock = take_lock(paths, clock).await?;
    let replaced = joining.replace_with(&paths.store, pack.as_deref());
    replaced.map_err(|error| cannot_pack(&error))?;
    loose.retain(|_, file| file.exists());
    remove_unreadable(&git, &loose)?;
    Ok(lock)
}

/// Removes those of the `loose` objects that git can't read, which is why no pack took them. A
/// snapshot with the same contents would find the file there and count on it.
///
/// The caller holds the store's lock.
fn remove_unreadable(
    git: &StoreGit,
    loose: &HashMap<String, PathBuf>,
) -> Result<(), CheckpointFailure> {
    let mut reader = ObjectReader::start(git)?;
    for (id, file) in loose {
        let found = is_object_id(id).then(|| reader.ask_for(id));
        if matches!(found, Some(Ok(Some(_)))) {
            continue;
        }
        // One that cannot be removed must not keep the rest from being tidied.
        let _ = fs::remove_file(file);
        if matches!(found, Some(Err(_))) {
            // Git answers nothing more after it.
            reader = ObjectReader::start(git)?;
        }
    }
    Ok(())
}

/// Joins the store's small packs into one that still counts as new for [`tidy`], since each git that
/// reads the store opens every pack in it. It does nothing when the new pack can take more than the
/// `room` on the disk, in bytes.
///
/// It holds the store's lock only at its end. While another session tidies the store, this does
/// nothing. Killed part way, it has lost nothing.
pub(crate) async fn join_small_packs(
    paths: &StorePaths,
    room: u64,
    clock: &impl Clock,
) -> Result<(), CheckpointFailure> {
    let tidying = StoreLock::try_take_tidying(&paths.store);
    let Some(tidying) = tidying.map_err(|error| cannot_pack(&error))? else {
        return Ok(());
    };
    let git = locked_git(paths, &tidying).map_err(|error| failure(&error.to_string()))?;
    let joining = ToJoin::small_ones(&paths.store).map_err(|error| cannot_pack(&error))?;
    let bytes = joining.bytes(&paths.store);
    if bytes.map_err(|error| cannot_pack(&error))? > room {
        return Ok(());
    }
    let pack = joining.write_pack_quickly(&git);
    let _lock = take_lock(paths, clock).await?;
    let joined = pack
        .and_then(|pack| joining.remove_joined(&paths.store, pack.as_deref()))
        .map_err(|error| cannot_pack(&error));
    if joined.is_err() {
        // What git had written of the pack can be large.
        let folder = paths.store.join("objects/pack");
        PackFiles::list(&folder)
            .and_then(|packs| packs.remove_left_behind(&folder))
            .map_err(|error| cannot_pack(&error))?;
    }
    joined
}

/// Packs what the snapshots hold into one pack, `how` git is told to, and removes the rest.
async fn pack_everything(
    paths: &StorePaths,
    how: &[&str],
    tidying: &StoreLock,
    clock: &impl Clock,
) -> Result<(), CheckpointFailure> {
    let git = locked_git(paths, tidying).map_err(|error| failure(&error.to_string()))?;
    let pack = write_pack(&git, how)?;
    let lock = take_lock(paths, clock).await?;
    let git = locked_git(paths, &lock).map_err(|error| failure(&error.to_string()))?;
    remove_what_it_replaces(&git, pack.as_deref())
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
        note_packing_of_everything(git.store()).map_err(|error| cannot_pack(&error))?;
        delete_references(git, &old)?;
    }
    remove_left_behind(git.store(), now)
        .map_err(|error| failure(&format!("removing old markers failed: {error}")))?;
    write_whole(&swept_file, now.as_second().to_string().as_bytes())
        .map_err(|error| failure(&format!("noting the time of the sweep failed: {error}")))?;
    let sessions = old.iter().filter(|it| it.starts_with(SESSION_REFERENCES));
    Ok(sessions.count())
}

/// The references of the sessions and the programs whose last snapshot is older than `keep`, or is
/// no longer in the store, since git packs no store with such a reference.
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

/// What of the store needs packing, or none when nothing does. When something does, this notes it,
/// so a packing that is killed is done again, and removes what a killed one left.
///
/// The caller holds the store's lock and the one of tidying, so no git is writing a pack.
fn start_packing(store: &Path) -> io::Result<Option<ToPack>> {
    let objects = store.join("objects");
    let packs = PackFiles::list(&objects.join("pack"))?;
    let most = if packs.whole { LOOSE_OBJECTS } else { 0 };
    let to_pack = match noted(store)? {
        Some(to_pack) => to_pack,
        None if loose_objects(&objects)?.len() > most => ToPack::New,
        None => return Ok(None),
    };
    note_packing(store)?;
    packs.remove_left_behind(&objects.join("pack"))?;
    Ok(Some(to_pack))
}

/// What the store's note says of what needs packing.
fn noted(store: &Path) -> io::Result<Option<ToPack>> {
    match fs::read_to_string(store.join(TO_PACK_FILE)) {
        Ok(text) if text == NEW_ONES => Ok(Some(ToPack::New)),
        Ok(_) => Ok(Some(ToPack::Everything)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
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

/// Has the next tidying pack what is new in the store.
pub(crate) fn note_packing(store: &Path) -> io::Result<()> {
    if noted(store)?.is_some() {
        return Ok(());
    }
    write_whole(&store.join(TO_PACK_FILE), NEW_ONES.as_bytes())
}

fn note_packing_of_everything(store: &Path) -> io::Result<()> {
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
            .collect::<io::Result<HashSet<String>>>()?;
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
/// or where it was. `how` holds more arguments for git. Returns the name of the pack without an
/// ending, or none when they hold nothing.
fn write_pack(git: &StoreGit, how: &[&str]) -> Result<Option<String>, CheckpointFailure> {
    let written = output_of(
        PACKING,
        git.command().map(|mut command| {
            command
                .args([
                    "pack-objects",
                    "--quiet",
                    "--non-empty",
                    "--delta-base-offset",
                ])
                // The index too: the next snapshot counts on what it holds.
                .args(["--all", "--indexed-objects"])
                .args(how)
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
    Ok(Some(format!("pack-{id}")))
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
            command.args(pack.map(|pack| format!("--keep-pack={pack}.pack")));
            command
        }),
    )?;
    remove_loose_that_nothing_holds(git)?;
    note_joined(git.store(), pack).map_err(|error| cannot_pack(&error))?;
    note_what_is_left(git.store())
}

/// Notes that the store is packed, or that packs came while it was, which the next tidying joins.
/// The caller holds the store's lock.
fn note_what_is_left(store: &Path) -> Result<(), CheckpointFailure> {
    let note = store.join(TO_PACK_FILE);
    let noted = has_new_packs(store).and_then(|has_new| {
        if has_new {
            write_whole(&note, NEW_ONES.as_bytes())
        } else {
            fs::remove_file(note)
        }
    });
    noted.map_err(|error| cannot_pack(&error))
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
