//! Does one job on a checkpoint store, in the process that Halter starts for it.
//!
//! Halter's main process never runs git on the store. It starts the halter binary's snapshot
//! mode, in a sandbox when the session has one, and the mode runs every git command of one job
//! there. So all of them share one start of the sandbox. A job that writes holds the store's lock
//! from start to end, and one that only reads takes none.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::changed_files::ToSnapshot;
use crate::checkpoint_store::contents_at::contents_at;
use crate::checkpoint_store::difference::{SnapshotPair, compare};
use crate::checkpoint_store::git_program::usable_version;
use crate::checkpoint_store::ignore_rules::are_ignored;
use crate::checkpoint_store::names_alike::names_alike;
use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::snapshot::{SnapshotProgress, failure, take_snapshot};
use crate::checkpoint_store::sorting::Coverage;
use crate::checkpoint_store::store_folder::prepare_store;
use crate::checkpoint_store::store_git::StoreGit;
use crate::checkpoint_store::store_lock::{LockError, StoreLock};
use crate::checkpoint_store::store_summary::{files_in, summarize};
use crate::checkpoint_store::tidying::{cannot_pack, join_small_packs, remove_half_packs, tidy};
use crate::checkpoint_store::workspace_copy::{
    CopiedGroup, GroupSize, WorkspaceCopy, take_snapshot_on_copy,
};
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::{CheckpointFailure, KEPT_FREE};
use crate::clock::Clock;
use crate::free_bytes::free_bytes;
use crate::workspace_path::WorkspacePath;

/// How long the copy leaves the store to others between two groups. Whoever waits for the store
/// asks for it at least once in that time.
const BETWEEN_GROUPS: Duration = Duration::from_millis(40);

/// How long a copy leaves the store alone after a snapshot for a command, and at most between two
/// groups, so that it goes on also while commands never stop.
///
/// A command takes one before it runs and one after it, and the next command often follows. Each
/// would wait for a group that had just begun. After a command that runs longer than this, that wait
/// is short beside the command. A command is noted a moment before it asks for the store, so that it
/// finds the store free.
const LONGEST_PAUSE: Duration = Duration::from_secs(1);

/// How long the copy waits to look at the disk again when it is nearly full.
const UNTIL_THE_NEXT_LOOK: Duration = Duration::from_secs(30);

/// The name of the halter binary's mode that does a job.
pub const SNAPSHOT_MODE: &str = "snapshot-entry";

/// What the process works with, given on its command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePaths {
    /// The git program.
    pub git: PathBuf,
    /// The store's folder, which exists.
    pub store: PathBuf,
    /// The workspace.
    pub workspace: PathBuf,
}

/// A job on a store, given as JSON on standard input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "job", rename_all = "snake_case")]
pub enum StoreJob {
    /// Checks git's version and makes the store, or opens the one that is there. A store that
    /// another process has locked is left to that one. The answer is the version, or a
    /// [`StoreError`].
    Open,
    /// Takes a snapshot of the workspace. The answer is its id, or a [`CheckpointFailure`].
    Snapshot {
        /// The session it is for.
        session: String,
        /// What it covers.
        coverage: Coverage,
    },
    /// Copies the workspace group by group, and lets go of the store's lock between two. Each line
    /// before the answer is a [`CopyProgress`]. The answer comes once the copy is whole, and says
    /// nothing, or is a [`CheckpointFailure`].
    Copy {
        /// The running program it is for.
        program: String,
        /// What it covers.
        coverage: Coverage,
    },
    /// Takes a snapshot of what changed on top of a program's copy. The answer is its id, or none
    /// when the copy has to be made first, or a [`CheckpointFailure`].
    SnapshotOnCopy {
        /// The session it is for.
        session: String,
        /// The running program with the copy.
        program: String,
        /// What it looks at.
        paths: ToSnapshot,
        /// What it covers, the same as for the copy.
        coverage: Coverage,
        /// How many bytes the disk has to have free.
        least_free: u64,
    },
    /// Drops the snapshots of old sessions, and packs the store when it needs it. The answer is
    /// what was done, a [`Tidied`](super::tidying::Tidied), or a [`CheckpointFailure`].
    Tidy {
        /// How many days a session's snapshots are kept after its last one.
        keep_days: u32,
    },
    /// Compares each pair of snapshots. The answer is a
    /// [`Difference`](super::difference::Difference) for each pair, or none for one of which the
    /// store no longer has both snapshots, or a [`CheckpointFailure`].
    Compare {
        /// The pairs.
        pairs: Vec<SnapshotPair>,
    },
    /// Reads the notes of snapshots. The answer is a
    /// [`SnapshotNote`](super::snapshot_note::SnapshotNote) for each, or none for one the store
    /// no longer has, or a [`CheckpointFailure`].
    Notes {
        /// The ids of the snapshots.
        snapshots: Vec<String>,
    },
    /// Looks at the whole store from a snapshot. The answer is a
    /// [`StoreSummary`](super::store_summary::StoreSummary), or none when the store no longer has
    /// the snapshot, or a [`CheckpointFailure`].
    Summary {
        /// The id of the snapshot.
        snapshot: String,
    },
    /// Lists the files that a snapshot holds. The answer is their paths, or a [`CheckpointFailure`].
    Files {
        /// The id of the snapshot.
        snapshot: String,
    },
    /// Finds what snapshots hold at some paths. The answer has a list for each snapshot, with the id of
    /// the contents at each path or none where there is no file, and none for a snapshot that the store
    /// no longer has, or is a [`CheckpointFailure`].
    ContentsAt {
        /// The ids of the snapshots.
        snapshots: Vec<String>,
        /// The paths.
        paths: Vec<WorkspacePath>,
    },
    /// Finds the paths in a snapshot that a disk may take for other paths. The answer is a list
    /// of paths for each of those given, or a [`CheckpointFailure`].
    NamesAlike {
        /// The id of the snapshot.
        snapshot: String,
        /// The paths to find others for.
        paths: Vec<WorkspacePath>,
    },
    /// Asks the workspace's ignore rules, as they are now, for paths. The answer says for each one
    /// whether a rule names it, or is a [`CheckpointFailure`].
    Ignored {
        /// The paths.
        paths: Vec<WorkspacePath>,
    },
    /// Reads stored contents by their ids. For each there is a [`ContentsLine`], with the
    /// contents themselves after it. There is no other answer.
    Read {
        /// The ids, in the order the contents are wanted.
        contents: Vec<String>,
    },
}

/// The line before each of the contents that a [`StoreJob::Read`] gives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentsLine {
    /// They are the next bytes, this many of them.
    Bytes(usize),
    /// The store no longer has them.
    Missing,
    /// The store cannot be read. Nothing follows.
    Failed(CheckpointFailure),
}

/// How a copy of the workspace goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyProgress {
    /// One more group is stored.
    Copied(CopiedGroup),
    /// The disk has less than [`KEPT_FREE`], so the copy waits.
    LowDisk {
        /// How many bytes it has.
        free: u64,
    },
}

/// One line that the process writes to its standard output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobLine<A, P = SnapshotProgress> {
    /// The job goes on. Only a long snapshot and a copy say so.
    Progress(P),
    /// The answer, on the last line.
    Answer(A),
}

/// Reads one job from `input`, does it and writes its answer to `output`, both as JSON.
///
/// A failure of the job is part of its answer. This fails, with the reason, only when the job
/// cannot be read or the answer cannot be written.
pub async fn serve_job(
    paths: &StorePaths,
    clock: &impl Clock,
    input: &mut impl Read,
    output: &mut impl Write,
) -> Result<(), String> {
    let job: StoreJob = serde_json::from_reader(input)
        .map_err(|error| format!("the job cannot be read: {error}"))?;
    let reading = || StoreGit::reading(paths.git.clone(), paths.store.clone());
    match job {
        StoreJob::Open => {
            let answer = open(paths);
            write_answer(output, &JobLine::Answer(answer))
        }
        StoreJob::Snapshot { session, coverage } => {
            let answer = snapshot(paths, clock, &session, &coverage, output).await;
            write_answer(output, &JobLine::Answer(answer))
        }
        StoreJob::Copy { program, coverage } => {
            let answer = copy(
                paths,
                clock,
                (&program, &coverage),
                GroupSize::FIRST,
                free_bytes,
                PACKS_TO_JOIN,
                output,
            )
            .await;
            write_answer(output, &JobLine::Answer(answer))
        }
        StoreJob::SnapshotOnCopy {
            session,
            program,
            paths: changed,
            coverage,
            least_free,
        } => {
            let whose = (session.as_str(), program.as_str());
            let what = (&changed, &coverage);
            let answer = snapshot_on_copy(paths, clock, whose, what, least_free, output).await;
            write_answer(output, &JobLine::Answer(answer))
        }
        StoreJob::Tidy { keep_days } => {
            let answer = tidy(paths, keep_days, clock).await;
            write_answer(output, &JobLine::Answer(answer))
        }
        StoreJob::Compare { pairs } => {
            write_answer(output, &JobLine::Answer(compare(&reading(), &pairs)))
        }
        StoreJob::Notes { snapshots } => {
            let git = reading();
            let notes = ObjectReader::start(&git).and_then(|mut reader| {
                let notes = snapshots.iter().map(|id| reader.read_note(id));
                notes.collect::<Result<Vec<_>, _>>()
            });
            write_answer(output, &JobLine::Answer(notes))
        }
        StoreJob::Summary { snapshot } => {
            write_answer(output, &JobLine::Answer(summarize(&reading(), &snapshot)))
        }
        StoreJob::Files { snapshot } => {
            write_answer(output, &JobLine::Answer(files_in(&reading(), &snapshot)))
        }
        StoreJob::ContentsAt {
            snapshots,
            paths: asked,
        } => write_answer(
            output,
            &JobLine::Answer(contents_at(&reading(), &snapshots, &asked)),
        ),
        StoreJob::NamesAlike {
            snapshot,
            paths: names,
        } => {
            let git = reading();
            write_answer(
                output,
                &JobLine::Answer(names_alike(&git, &snapshot, &names)),
            )
        }
        StoreJob::Ignored { paths: asked } => {
            let git = reading();
            let answer = WorkspaceGit::new(git, paths.workspace.clone())
                .map_err(CheckpointFailure::from)
                .and_then(|git| are_ignored(&git, &asked));
            write_answer(output, &JobLine::Answer(answer))
        }
        StoreJob::Read { contents } => {
            let git = reading();
            write_contents(&git, &contents, output)
        }
    }
}

/// Takes the snapshot of what `changed` on top of a copy. `whose` names the session and the program
/// with the copy. None when the copy has to be made first.
async fn snapshot_on_copy(
    paths: &StorePaths,
    clock: &impl Clock,
    whose: (&str, &str),
    (changed, coverage): (&ToSnapshot, &Coverage),
    least_free: u64,
    output: &mut impl Write,
) -> Result<Option<String>, CheckpointFailure> {
    let free = free_on_disk(paths, free_bytes)?;
    if free < least_free {
        return Err(CheckpointFailure::LowDisk { free });
    }
    let lock = take_lock(paths, clock).await?;
    let git = workspace_git(paths, &lock)?;
    let now = clock.now();
    // Without the note, the next command only waits for a group of the copy.
    let _ = StoreLock::note_a_command(&paths.store, now);
    let mut report = |progress| {
        // It only informs. A Halter that has gone away is noticed when the answer is
        // written.
        let _ = write_line(output, &JobLine::<()>::Progress(progress));
    };
    let taken = take_snapshot_on_copy(&git, whose, changed, coverage, now, &mut report);
    if matches!(taken, Ok(None)) {
        // The command waits for the copy now. With the note, it only waits longer.
        let _ = StoreLock::forget_the_command(&paths.store);
    }
    taken
}

/// Writes each of the stored `contents` after its line, up to the first that cannot be read.
fn write_contents(
    git: &StoreGit,
    contents: &[String],
    output: &mut impl Write,
) -> Result<(), String> {
    let mut reader = match ObjectReader::start(git) {
        Ok(reader) => reader,
        Err(failure) => return write_line(output, &ContentsLine::Failed(failure)),
    };
    for id in contents {
        match reader.read(id) {
            Ok(Some(bytes)) => {
                write_line(output, &ContentsLine::Bytes(bytes.len()))?;
                output
                    .write_all(&bytes)
                    .and_then(|()| output.flush())
                    .map_err(|error| format!("the contents cannot be written: {error}"))?;
            }
            Ok(None) => write_line(output, &ContentsLine::Missing)?,
            Err(failure) => return write_line(output, &ContentsLine::Failed(failure)),
        }
    }
    Ok(())
}

/// As [`write_line`], for the last line.
fn write_answer<A: Serialize>(output: &mut impl Write, answer: &JobLine<A>) -> Result<(), String> {
    write_line(output, answer)
}

fn write_line(output: &mut impl Write, line: &impl Serialize) -> Result<(), String> {
    serde_json::to_writer(&mut *output, line)
        .map_err(std::io::Error::from)
        .and_then(|()| output.write_all(b"\n"))
        .and_then(|()| output.flush())
        .map_err(|error| format!("the answer cannot be written: {error}"))
}

fn open(paths: &StorePaths) -> Result<String, StoreError> {
    let version = usable_version(&paths.git)?;
    let failed = |problem: String| StoreError::Failed { problem };
    let lock = StoreLock::try_take(&paths.store)
        .map_err(|error| failed(LockError::from(error).to_string()))?;
    // Whoever holds it has made the store ready or is doing so, and may keep it for the minutes
    // a first snapshot takes. The snapshots of this session wait for their turn.
    let Some(lock) = lock else {
        return Ok(version);
    };
    let git = locked_git(paths, &lock).map_err(|error| failed(error.to_string()))?;
    prepare_store(&git)?;
    Ok(version)
}

async fn snapshot(
    paths: &StorePaths,
    clock: &impl Clock,
    session: &str,
    coverage: &Coverage,
    output: &mut impl Write,
) -> Result<String, CheckpointFailure> {
    let lock = take_lock(paths, clock).await?;
    let git = workspace_git(paths, &lock)?;
    take_snapshot(&git, session, coverage, clock.now(), &mut |progress| {
        // It only informs. A Halter that has gone away is noticed when the answer is written.
        let _ = write_line(output, &JobLine::<()>::Progress(progress));
    })
}

/// How many groups of a copy leave a pack of their own before these are joined.
const PACKS_TO_JOIN: usize = 100;

/// Copies the workspace to its end, while `free_bytes` says that the store's disk has room. The
/// first group is at most as large as `enough`, and the next ones as large as is quick on this
/// machine. The packs that they leave are joined each time there are `packs_to_join`.
async fn copy(
    paths: &StorePaths,
    clock: &impl Clock,
    (program, coverage): (&str, &Coverage),
    mut enough: GroupSize,
    free_bytes: impl Fn(&Path) -> io::Result<u64>,
    packs_to_join: usize,
    output: &mut impl Write,
) -> Result<(), CheckpointFailure> {
    let mut packs = 0;
    let mut copy = WorkspaceCopy::new(&paths.store, program, coverage, enough);
    loop {
        let free = free_on_disk(paths, &free_bytes)?;
        let progress = if free < KEPT_FREE {
            // What a killed git had written of a pack can be what fills the disk.
            let _lock = take_lock(paths, clock).await?;
            remove_half_packs(&paths.store).map_err(|error| cannot_pack(&error))?;
            CopyProgress::LowDisk { free }
        } else {
            let lock = take_lock(paths, clock).await?;
            let git = workspace_git(paths, &lock)?;
            let began = clock.now();
            let group = copy.add_group(&git, began)?;
            // One that was over before it began, by a clock that was set back, counts as quick.
            let took = clock.now().duration_since(began);
            enough = enough.after(took.try_into().unwrap_or_default());
            copy.go_on_with(enough);
            CopyProgress::Copied(group)
        };
        // Whoever started this can be gone, and then nobody would end it.
        write_line(output, &JobLine::<(), _>::Progress(progress))
            .map_err(|problem| failure(&problem))?;
        match progress {
            CopyProgress::Copied(group) if group.is_whole => return Ok(()),
            CopyProgress::Copied(group) => {
                copy.read_ledger()?;
                packs += usize::from(group.read > 0);
                if packs >= packs_to_join {
                    packs = 0;
                    // Until the tidying after the copy joins them, they only cost time.
                    let room = free.saturating_sub(KEPT_FREE);
                    let _ = join_small_packs(paths, room, clock).await;
                }
                clock.sleep(BETWEEN_GROUPS).await;
                let mut waited = BETWEEN_GROUPS;
                while waited < LONGEST_PAUSE && is_busy(paths, clock) {
                    clock.sleep(BETWEEN_GROUPS).await;
                    waited += BETWEEN_GROUPS;
                }
            }
            CopyProgress::LowDisk { .. } => clock.sleep(UNTIL_THE_NEXT_LOOK).await,
        }
    }
}

/// Whether a command waited for the store so short ago that the next snapshot is likely to come soon.
fn is_busy(paths: &StorePaths, clock: &impl Clock) -> bool {
    // Without that time, the next command only waits for a group.
    StoreLock::last_command(&paths.store)
        .is_ok_and(|last| clock.now().duration_since(last).unsigned_abs() < LONGEST_PAUSE)
}

/// How many bytes `free_bytes` says are free on the store's disk.
fn free_on_disk(
    paths: &StorePaths,
    free_bytes: impl Fn(&Path) -> io::Result<u64>,
) -> Result<u64, CheckpointFailure> {
    free_bytes(&paths.store).map_err(|error| {
        failure(&format!(
            "asking how much room the disk has failed: {error}"
        ))
    })
}

/// Git for the workspace, which keeps a copy of `lock` for as long as it runs.
fn workspace_git(paths: &StorePaths, lock: &StoreLock) -> Result<WorkspaceGit, CheckpointFailure> {
    let git = locked_git(paths, lock).map_err(|error| failure(&error.to_string()))?;
    Ok(WorkspaceGit::new(git, paths.workspace.clone())?)
}

/// Takes the store's lock, or fails when another session holds it for too long.
pub(crate) async fn take_lock(
    paths: &StorePaths,
    clock: &impl Clock,
) -> Result<StoreLock, CheckpointFailure> {
    match StoreLock::take(&paths.store, clock).await {
        Ok(lock) => Ok(lock),
        Err(LockError::Busy) => Err(CheckpointFailure::LockBusy),
        Err(error @ LockError::Io(_)) => Err(failure(&error.to_string())),
    }
}

/// The store's git, which keeps a copy of `lock` for as long as it runs.
pub(crate) fn locked_git(paths: &StorePaths, lock: &StoreLock) -> Result<StoreGit, LockError> {
    let copy = lock.file().try_clone()?;
    Ok(StoreGit::new(paths.git.clone(), paths.store.clone(), copy))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;

    use jiff::Timestamp;

    use super::*;
    use crate::checkpoint_store::git_program::find_git;
    use crate::checkpoint_store::sorting::SnapshotLimits;
    use crate::checkpoint_store::store_folder::make_store_folder;
    use crate::clock::ManualClock;

    static EVERYTHING: Coverage = Coverage {
        limits: SnapshotLimits::DEFAULT,
        hidden: Vec::new(),
    };

    const ONE_FILE: GroupSize = GroupSize {
        files: 1,
        bytes: 1_000,
    };

    /// A store and a workspace with files in three folders, in a new scratch folder.
    fn project(name: &str) -> StorePaths {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("{name}-{}", std::process::id()));
        let paths = StorePaths {
            git: find_git().expect("there is a git"),
            store: root.join("store"),
            workspace: root.join("work"),
        };
        for (folder, files) in [("a/deep", 1), ("a/more", 1), ("b", 2)] {
            let folder = paths.workspace.join(folder);
            fs::create_dir_all(&folder).expect("the scratch folder is writable");
            for number in 0..files {
                let file = folder.join(number.to_string());
                fs::write(file, "").expect("the scratch folder is writable");
            }
        }
        make_store_folder(&paths.store).expect("the scratch folder is writable");
        open(&paths).expect("the store can be made");
        paths
    }

    #[tokio::test]
    async fn a_path_is_ignored_by_a_rule_of_any_ignore_file_or_behind_a_link() {
        let paths = project("ignored-job");
        let write = |name: &str, text: &str| fs::write(paths.workspace.join(name), text).unwrap();
        write(".gitignore", "*.env\n/b\n!kept.env\n");
        write("a/.gitignore", "secret\n");
        std::os::unix::fs::symlink("a", paths.workspace.join("link")).unwrap();
        // Whether there is a file at a path makes no difference.
        let expected = [
            ("a/0", false),
            ("x.env", true),
            ("link/0", true),
            ("deep/er/x.env", true),
            ("kept.env", false),
            ("b/7", true),
            (":(top)a", false),
            ("a/secret", true),
            ("secret", false),
            ("link", false),
        ];
        let job = StoreJob::Ignored {
            paths: expected
                .iter()
                .map(|(path, _)| WorkspacePath::new(*path).unwrap())
                .collect(),
        };
        let mut output = Vec::new();
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let job = serde_json::to_vec(&job).unwrap();
        let mut job = job.as_slice();
        let served = serve_job(&paths, &clock, &mut job, &mut output);
        assert_eq!(served.await, Ok(()));
        let answer: JobLine<Result<Vec<bool>, CheckpointFailure>> =
            serde_json::from_slice(&output).unwrap();
        let ignored: Vec<bool> = expected.iter().map(|(_, ignored)| *ignored).collect();
        assert_eq!(answer, JobLine::Answer(Ok(ignored)));
        fs::remove_dir_all(paths.store.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_copy_waits_for_room_on_the_disk_and_lets_others_in_between_groups() {
        let paths = project("copy-job");
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let looks = Cell::new(0);
        let free = |_: &Path| {
            looks.set(looks.get() + 1);
            Ok(if looks.get() == 2 {
                KEPT_FREE - 1
            } else {
                KEPT_FREE
            })
        };
        let mut output = Vec::new();
        let copied = copy(
            &paths,
            &clock,
            ("one", &EVERYTHING),
            ONE_FILE,
            free,
            PACKS_TO_JOIN,
            &mut output,
        );
        let half = paths.store.join("objects/pack/tmp_pack_AbCdEf");
        let others = async {
            let is_free = || StoreLock::try_take(&paths.store).unwrap().is_some();
            let () = clock.sleep_begins(BETWEEN_GROUPS).await;
            fs::write(&half, "half").unwrap();
            clock.advance(BETWEEN_GROUPS);
            clock.advance_through_sleep(UNTIL_THE_NEXT_LOOK).await;
            assert!(is_free());
        };
        let (copied, ()) = tokio::join!(copied, others);
        assert_eq!(copied, Ok(()));
        assert!(!half.exists());
        let lines = output.split(|&byte| byte == b'\n');
        let lines = lines.filter(|line| !line.is_empty());
        let progress: Vec<_> = lines
            .map(|line| match serde_json::from_slice(line).unwrap() {
                JobLine::<(), CopyProgress>::Progress(progress) => progress,
                JobLine::Answer(()) => panic!("the job writes the answer"),
            })
            .collect();
        let group = |files, is_whole| {
            CopyProgress::Copied(CopiedGroup {
                files,
                read: files,
                has_begun: true,
                is_whole,
            })
        };
        let low = CopyProgress::LowDisk {
            free: KEPT_FREE - 1,
        };
        // The second group is larger, since the first took no time.
        assert_eq!(progress, [group(2, false), low, group(2, true)]);
        fs::remove_dir_all(paths.store.parent().unwrap()).unwrap();
    }

    /// Enough groups that no packs are joined, and enough free bytes on the disk.
    const PLENTY: (GroupSize, usize, u64) = (ONE_FILE, PACKS_TO_JOIN, 2 * KEPT_FREE);

    /// Runs the copy of `program` to its end with that many packs to join and free bytes.
    /// `at_pause` runs in each pause that it makes. Returns how many those were.
    async fn copy_with_pauses(
        paths: &StorePaths,
        clock: &ManualClock,
        program: &str,
        (enough, packs_to_join, free): (GroupSize, usize, u64),
        at_pause: impl Fn(u32),
    ) -> u32 {
        let mut output = Vec::new();
        let whose = (program, &EVERYTHING);
        let free = |_: &Path| Ok(free);
        let copied = copy(
            paths,
            clock,
            whose,
            enough,
            free,
            packs_to_join,
            &mut output,
        );
        let mut copied = std::pin::pin!(copied);
        let mut pauses = 0;
        loop {
            tokio::select! {
                biased;
                ended = &mut copied => {
                    ended.unwrap();
                    break pauses;
                }
                () = clock.sleep_begins(BETWEEN_GROUPS) => {}
            }
            pauses += 1;
            at_pause(pauses);
            clock.advance(BETWEEN_GROUPS);
        }
    }

    #[tokio::test]
    async fn a_copy_stays_out_of_the_way_of_commands_but_goes_on() {
        let paths = project("copy-commands");
        let clock = ManualClock::new("2100-01-01T00:00:00Z".parse().unwrap());
        let command = || StoreLock::note_a_command(&paths.store, clock.now()).unwrap();
        // As many as are enough for the second group, so that there is a third one.
        for number in 0..400 {
            fs::write(paths.workspace.join(format!("a/more/{number}")), "").unwrap();
        }
        fs::create_dir(paths.workspace.join("a/more/last")).unwrap();
        fs::write(paths.workspace.join("a/more/last/0"), "").unwrap();
        let quiet = copy_with_pauses(&paths, &clock, "quiet", PLENTY, |_| ());
        assert_eq!(quiet.await, 2);
        let early = |pause| (pause == 11).then(command).unwrap_or_default();
        command();
        let after_two = copy_with_pauses(&paths, &clock, "two", PLENTY, early);
        // The pause ends a second after it began, and the second one that long after the command.
        assert_eq!(
            BETWEEN_GROUPS * after_two.await,
            LONGEST_PAUSE + 10 * BETWEEN_GROUPS
        );
        command();
        StoreLock::forget_the_command(&paths.store).unwrap();
        let forgotten = copy_with_pauses(&paths, &clock, "forgotten", PLENTY, |_| ());
        assert_eq!(forgotten.await, 2);
        let busy = copy_with_pauses(&paths, &clock, "busy", PLENTY, |_| command());
        assert_eq!(BETWEEN_GROUPS * busy.await, 2 * LONGEST_PAUSE);
        fs::remove_dir_all(paths.store.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_copy_does_not_wait_for_a_command_that_waits_for_it() {
        let paths = project("copy-forgets");
        let now: Timestamp = "2100-01-01T00:00:00Z".parse().unwrap();
        let clock = ManualClock::new(now);
        let last_command = || StoreLock::last_command(&paths.store).unwrap();
        let job = StoreJob::SnapshotOnCopy {
            session: "session".to_owned(),
            program: "one".to_owned(),
            paths: ToSnapshot::default(),
            coverage: EVERYTHING.clone(),
            least_free: 0,
        };
        let job = serde_json::to_vec(&job).unwrap();
        let snapshot = async || {
            let mut output = Vec::new();
            let served = serve_job(&paths, &clock, &mut job.as_slice(), &mut output).await;
            served.unwrap();
            let answer: JobLine<Result<Option<String>, CheckpointFailure>> =
                serde_json::from_slice(&output).unwrap();
            let JobLine::Answer(taken) = answer else {
                panic!("a small snapshot tells of no progress");
            };
            taken.unwrap().is_some()
        };

        StoreLock::note_a_command(&paths.store, now).unwrap();
        assert!(!snapshot().await);
        assert!(last_command() < now);

        copy_with_pauses(&paths, &clock, "one", PLENTY, |_| ()).await;
        let now = clock.now();
        assert!(snapshot().await);
        assert_eq!(last_command(), now);
        fs::remove_dir_all(paths.store.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_long_list_of_read_files_is_read_between_two_groups() {
        let paths = project("copy-ledger");
        for number in 0..150 {
            fs::write(paths.workspace.join(format!("b/{number}")), "").unwrap();
        }
        fs::create_dir(paths.workspace.join("b/deep")).unwrap();
        fs::write(paths.workspace.join("b/deep/0"), "").unwrap();
        let hundred = GroupSize {
            files: 100,
            bytes: 1_000,
        };
        let plenty = (hundred, PLENTY.1, PLENTY.2);
        // Long after the files were made, so that the list has them.
        let clock = ManualClock::new("2100-01-01T00:00:00Z".parse().unwrap());
        copy_with_pauses(&paths, &clock, "one", plenty, |_| ()).await;
        let place = paths.store.join("file-ledger");
        let list = fs::File::options().write(true).open(&place).unwrap();
        list.set_len(5 * 1024 * 1024).unwrap();
        let empty = vec![0; 5 * 1024 * 1024];
        let empty_it = |pause| {
            if pause == 1 {
                fs::write(&place, &empty).unwrap();
            }
        };
        copy_with_pauses(&paths, &clock, "two", plenty, empty_it).await;
        // A copy that had not read the list by then would read the files, and add them to it.
        assert!(fs::read(&place).unwrap() == empty);
        fs::remove_dir_all(paths.store.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_copy_joins_the_small_packs_once_they_are_many() {
        let paths = project("copy-packs");
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let packs = || {
            let files = fs::read_dir(paths.store.join("objects/pack")).unwrap();
            let names = files.map(|file| file.unwrap().path());
            names
                .filter(|name| name.extension().unwrap() == "idx")
                .count()
        };
        // The first group of each copy finds a new folder, and the ledger knows the rest.
        let rounds = [
            ("0-d", 2, 2 * KEPT_FREE, 1),
            ("0-c", 2, 2 * KEPT_FREE, 2),
            // The disk has no room for a second copy of the packs.
            ("0-b", 1, KEPT_FREE + 1_000, 3),
            ("0-a", 1, 2 * KEPT_FREE, 1),
        ];
        for (folder, packs_to_join, free, left) in rounds {
            fs::create_dir(paths.workspace.join(folder)).unwrap();
            for number in 0..150 {
                let file = paths.workspace.join(folder).join(number.to_string());
                fs::write(file, format!("{folder} {number}")).unwrap();
            }
            copy_with_pauses(
                &paths,
                &clock,
                folder,
                (ONE_FILE, packs_to_join, free),
                |_| (),
            )
            .await;
            assert_eq!(packs(), left, "{folder}");
        }

        let lock = StoreLock::try_take(&paths.store).unwrap().unwrap();
        let mut check = locked_git(&paths, &lock).unwrap().command().unwrap();
        let checked = check.args(["fsck", "--full"]).output().unwrap();
        assert!(checked.status.success(), "{checked:?}");
        // The tidying still packs what is in it closely.
        assert!(!paths.store.join("joined-packs").exists());
        fs::remove_dir_all(paths.store.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_joining_that_fails_leaves_the_packs_and_no_half_one() {
        let mut paths = project("failed-joining");
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let folder = paths.store.join("objects/pack");
        let real = paths.git.clone();
        let packs = || {
            let files = fs::read_dir(&folder).unwrap();
            let mut names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
            names.sort();
            names
        };
        for number in 0..1_100 {
            fs::write(
                paths.workspace.join(format!("{number}")),
                format!("{number}"),
            )
            .unwrap();
        }
        let mut output = Vec::new();
        let taken = snapshot(&paths, &clock, "one", &EVERYTHING, &mut output);
        taken.await.unwrap();
        let before = packs();
        assert_ne!(before.len(), 0);

        // One git fails on a full disk, and the other claims that it wrote a pack.
        let full = "echo half > \"$GIT_DIR/objects/pack/tmp_pack_AbCdEf\"; exit 128";
        for says in [full, "exit 0"] {
            paths.git = paths.store.with_file_name("git");
            let script = format!(
                "#!/bin/sh\ncase \"$*\" in *pack-objects*) cat > /dev/null; {says};; esac\nexec '{}' \"$@\"\n",
                real.display()
            );
            let mut write = std::process::Command::new("/bin/sh");
            write.args(["-c", "printf %s \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh"]);
            assert!(
                write
                    .arg(script)
                    .arg(&paths.git)
                    .status()
                    .unwrap()
                    .success()
            );
            let joined = join_small_packs(&paths, u64::MAX, &clock).await;
            assert!(joined.is_err(), "{says}");
            assert_eq!(packs(), before, "{says}");
        }
        fs::remove_dir_all(paths.store.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_copy_ends_when_nobody_listens_any_more() {
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let paths = project("copy-unheard");
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let free = |_: &Path| Ok(0);
        let copied = copy(
            &paths,
            &clock,
            ("one", &EVERYTHING),
            ONE_FILE,
            free,
            PACKS_TO_JOIN,
            &mut Closed,
        )
        .await;
        assert!(copied.is_err(), "{copied:?}");
        fs::remove_dir_all(paths.store.parent().unwrap()).unwrap();
    }
}
