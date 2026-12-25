//! Keeps what each stored file looked like when it was read, so that one that still looks the same
//! is not read again.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry::{Occupied, Vacant};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::mem;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

use jiff::{SignedDuration, Timestamp};
use sha2::{Digest, Sha256};

use crate::checkpoint_store::store_folder::write_whole;
use crate::sha256::hex;
use crate::workspace_path::WorkspacePath;

/// The store's file with the ledger.
const LEDGER_FILE: &str = "file-ledger";

/// How long a file has to have been left alone before its look counts. The time of a change is only
/// as fine as the disk keeps it, so a second change can come within the same moment.
const SETTLED_AFTER: SignedDuration = SignedDuration::from_secs(2);

/// How many entries may be out of date, beside as many as there are files, before the ledger is
/// written anew.
pub(crate) const SPARE_ENTRIES: usize = 10_000;

/// How many bytes of a block's checksum are kept.
const CHECK_BYTES: usize = 8;

/// The id of stored contents, as bytes.
type ContentsId = [u8; 20];

/// One file in the ledger.
type Entry = (WorkspacePath, (FileLook, ContentsId));

/// Stands for the contents of a file whose name and look are all that is kept.
pub(crate) const NO_CONTENTS: &str = "0000000000000000000000000000000000000000";

/// What the disk says of a file without a look at its contents. No program can set the time of its
/// last change of any kind back, so a file with the same look has the same contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileLook {
    bytes: u64,
    /// The file's number on its disk.
    number: u64,
    /// When its contents last changed, and when anything about it did, in nanoseconds since 1970.
    modified: i64,
    changed: i64,
}

impl FileLook {
    pub(crate) fn of(file: &Metadata) -> FileLook {
        let nanoseconds = |seconds: i64, rest| seconds.saturating_mul(1_000_000_000) + rest;
        FileLook {
            bytes: file.len(),
            number: file.ino(),
            modified: nanoseconds(file.mtime(), file.mtime_nsec()),
            changed: nanoseconds(file.ctime(), file.ctime_nsec()),
        }
    }

    /// The file's number on its disk, the same under each of its names.
    pub(crate) fn number(&self) -> u64 {
        self.number
    }

    /// Whether the file had been left alone for a while at `now`.
    pub(crate) fn is_settled(&self, now: Timestamp) -> bool {
        let last = i128::from(self.changed.max(self.modified));
        last + SETTLED_AFTER.as_nanos() <= now.as_nanosecond()
    }
}

/// The ledger of one store.
///
/// The file only grows by whole blocks, each with its checksum. What a killed Halter left half
/// written at its end is written over, and those files are read once more. The caller holds the
/// store's lock for every call that says nothing else.
pub(crate) struct FileLedger {
    place: PathBuf,
    /// The file as far as it has been read. Another Halter can put a new one in its place.
    file: Option<File>,
    read_to: u64,
    /// How many entries that part of the file has.
    entries: usize,
    /// In the order of the paths, which is close to the order in the file. That makes reading a
    /// million of them several times as fast as in a hash map.
    stored: BTreeMap<WorkspacePath, (FileLook, ContentsId)>,
    /// The entries that a later one with another file number replaced, as far back as the file
    /// still tells.
    replaced: Vec<(WorkspacePath, FileLook)>,
}

impl FileLedger {
    /// The ledger of the store in the folder `store`. Nothing is read before
    /// [`FileLedger::catch_up`].
    pub(crate) fn new(store: &Path) -> FileLedger {
        FileLedger::in_file(store, LEDGER_FILE)
    }

    /// The ledger that the store in the folder `store` keeps in its file `name`.
    pub(crate) fn in_file(store: &Path, name: &str) -> FileLedger {
        FileLedger {
            place: store.join(name),
            file: None,
            read_to: 0,
            entries: 0,
            stored: BTreeMap::new(),
            replaced: Vec::new(),
        }
    }

    /// Whether [`FileLedger::catch_up`] has read it. Nothing can be added before.
    pub(crate) fn is_read(&self) -> bool {
        self.file.is_some()
    }

    /// How many bytes its file has, whether they are read or not.
    pub(crate) fn bytes(&self) -> io::Result<u64> {
        match fs::metadata(&self.place) {
            Ok(file) => Ok(file.len()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(0),
            Err(error) => Err(error),
        }
    }

    /// Reads what has been added since the last call. This one may be called without the store's
    /// lock: a block that someone is still writing is left for the next call.
    pub(crate) fn catch_up(&mut self) -> io::Result<()> {
        let there = match fs::metadata(&self.place) {
            Ok(there) => Some((there.dev(), there.ino())),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let known = self.file.as_ref().map(File::metadata).transpose()?;
        if there.is_none() || known.map(|known| (known.dev(), known.ino())) != there {
            *self = FileLedger {
                place: mem::take(&mut self.place),
                file: None,
                read_to: 0,
                entries: 0,
                stored: BTreeMap::new(),
                replaced: Vec::new(),
            };
            self.file = Some(
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&self.place)?,
            );
        }
        let file = self
            .file
            .as_mut()
            .expect("it was opened above or by an earlier call");
        let mut added = Vec::new();
        file.seek(SeekFrom::Start(self.read_to))?;
        file.read_to_end(&mut added)?;
        let mut rest = added.as_slice();
        while let Some((block, after)) = next_block(rest) {
            let Some(entries) = entries_in(block) else {
                break;
            };
            self.take_in(entries);
            self.read_to += (rest.len() - after.len()) as u64;
            rest = after;
        }
        Ok(())
    }

    fn take_in(&mut self, entries: Vec<Entry>) {
        self.entries += entries.len();
        for (path, entry) in entries {
            match self.stored.entry(path) {
                Occupied(mut known) => {
                    let before = known.get().0;
                    if before.number != entry.0.number {
                        self.replaced.push((known.key().clone(), before));
                    }
                    known.insert(entry);
                }
                Vacant(new) => {
                    new.insert(entry);
                }
            }
        }
    }

    /// Every file with how it looked when it was last stored, and also with how others looked that
    /// it replaced.
    pub(crate) fn all_looks(&self) -> impl Iterator<Item = (&WorkspacePath, &FileLook)> {
        let replaced = self.replaced.iter().map(|(path, look)| (path, look));
        replaced.chain(self.looks())
    }

    /// Every file with how it looked when it was last stored.
    pub(crate) fn looks(&self) -> impl Iterator<Item = (&WorkspacePath, &FileLook)> {
        self.stored.iter().map(|(path, (look, _))| (path, look))
    }

    /// How the file at `path` looked when it was last stored.
    pub(crate) fn last_look_of(&self, path: &WorkspacePath) -> Option<&FileLook> {
        self.stored.get(path).map(|(look, _)| look)
    }

    /// The id of what the file at `path` held when it was last stored, however it looks now.
    pub(crate) fn last_contents_of(&self, path: &WorkspacePath) -> Option<String> {
        let (_, id) = self.stored.get(path)?;
        id_of_contents(id)
    }

    /// The id of what the file at `path` holds, when it looks as it did when that was stored.
    pub(crate) fn contents_of(&self, path: &WorkspacePath, look: &FileLook) -> Option<String> {
        let (known, id) = self.stored.get(path)?;
        (known == look).then(|| id_of_contents(id))?
    }

    /// As [`FileLedger::append`]. Writes the file anew when most of it is out of date.
    pub(crate) fn add(
        &mut self,
        files: Vec<(WorkspacePath, FileLook, String)>,
        now: Timestamp,
    ) -> io::Result<()> {
        self.append(files, now)?;
        if self.entries > 2 * self.stored.len() + SPARE_ENTRIES {
            self.write_anew()?;
        }
        Ok(())
    }

    /// Adds files whose contents the store has by now or is about to have, each with its look and the id of its
    /// contents, as it was read at `now` or later.
    pub(crate) fn append(
        &mut self,
        files: Vec<(WorkspacePath, FileLook, String)>,
        now: Timestamp,
    ) -> io::Result<()> {
        let settled = files
            .into_iter()
            .filter(|(_, look, _)| look.is_settled(now));
        let entries: Vec<_> = settled
            .filter_map(|(path, look, id)| Some((path, (look, id_bytes(&id)?))))
            .collect();
        if entries.is_empty() {
            return Ok(());
        }
        let block = block_of(&entries);
        let file = self
            .file
            .as_ref()
            .expect("the ledger is read before anything is added");
        file.set_len(self.read_to)?;
        file.write_all_at(&block, self.read_to)?;
        self.read_to += block.len() as u64;
        self.take_in(entries);
        Ok(())
    }

    /// Forgets the contents of the files at `paths`, as when the store turns out not to have them.
    /// How each looked is still known.
    pub(crate) fn forget_contents_of(&mut self, paths: Vec<WorkspacePath>) -> io::Result<()> {
        let without = |path: WorkspacePath| {
            let look = *self.last_look_of(&path)?;
            Some((path, look, NO_CONTENTS.to_owned()))
        };
        let forgotten = paths.into_iter().filter_map(without).collect();
        // They were settled when they were added.
        self.add(forgotten, Timestamp::MAX)
    }

    /// Has the file hold these `looks` and nothing else, without contents.
    pub(crate) fn keep_only(&mut self, looks: Vec<(WorkspacePath, FileLook)>) -> io::Result<()> {
        let without = |(path, look)| (path, (look, ContentsId::default()));
        self.write_whole_file(&looks.into_iter().map(without).collect::<Vec<_>>())
    }

    fn write_anew(&mut self) -> io::Result<()> {
        let entries: Vec<_> = mem::take(&mut self.stored).into_iter().collect();
        self.write_whole_file(&entries)
    }

    fn write_whole_file(&mut self, entries: &[Entry]) -> io::Result<()> {
        write_whole(&self.place, &block_of(entries))?;
        // The next call finds a new file in the place of its own.
        self.catch_up()
    }
}

/// `entries` as one block of the file.
fn block_of(entries: &[Entry]) -> Vec<u8> {
    if entries.is_empty() {
        return Vec::new();
    }
    let mut held = Vec::new();
    for (path, (look, id)) in entries {
        let bytes = path.as_bytes();
        held.extend(length_of(bytes));
        held.extend(bytes);
        for number in [
            look.bytes.to_le_bytes(),
            look.number.to_le_bytes(),
            look.modified.to_le_bytes(),
            look.changed.to_le_bytes(),
        ] {
            held.extend(number);
        }
        held.extend(id);
    }
    let start = [&length_of(&held)[..], &checksum(&held)].concat();
    [start, held].concat()
}

/// The first whole block in `bytes` and what follows it, or none when there is none.
fn next_block(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = bytes.split_first_chunk::<4>()?;
    let (check, rest) = rest.split_first_chunk::<CHECK_BYTES>()?;
    let length = u32::from_le_bytes(*length) as usize;
    let (held, after) = rest.split_at_checked(length)?;
    (length > 0 && checksum(held) == *check).then_some((held, after))
}

fn entries_in(mut held: &[u8]) -> Option<Vec<Entry>> {
    let mut entries = Vec::new();
    while let Some((length, rest)) = held.split_first_chunk::<4>() {
        let (path, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
        let (bytes, rest) = rest.split_first_chunk()?;
        let (number, rest) = rest.split_first_chunk()?;
        let (modified, rest) = rest.split_first_chunk()?;
        let (changed, rest) = rest.split_first_chunk()?;
        let (id, rest) = rest.split_first_chunk()?;
        let look = FileLook {
            bytes: u64::from_le_bytes(*bytes),
            number: u64::from_le_bytes(*number),
            modified: i64::from_le_bytes(*modified),
            changed: i64::from_le_bytes(*changed),
        };
        entries.push((WorkspacePath::new(path)?, (look, *id)));
        held = rest;
    }
    held.is_empty().then_some(entries)
}

fn length_of(bytes: &[u8]) -> [u8; 4] {
    let length = u32::try_from(bytes.len());
    length
        .expect("one part of a workspace has less than 4 GiB of names")
        .to_le_bytes()
}

fn checksum(bytes: &[u8]) -> [u8; CHECK_BYTES] {
    let whole = Sha256::digest(bytes);
    let mut check = [0; CHECK_BYTES];
    check.copy_from_slice(&whole[..CHECK_BYTES]);
    check
}

/// The hex digits of `id`, or none when it stands for no contents.
fn id_of_contents(id: &ContentsId) -> Option<String> {
    Some(hex(id)).filter(|id| id != NO_CONTENTS)
}

/// The bytes that the 40 hex digits of `id` stand for.
fn id_bytes(id: &str) -> Option<ContentsId> {
    let mut bytes = [0; 20];
    if id.len() != 2 * bytes.len() {
        return None;
    }
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(id.get(2 * at..2 * at + 2)?, 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    const LATER: Timestamp = Timestamp::MAX;

    fn path(name: &str) -> WorkspacePath {
        WorkspacePath::new(name).expect("the name is sound")
    }

    /// A made-up look, told apart by the file's size.
    fn look(bytes: u64) -> FileLook {
        FileLook {
            bytes,
            number: 7,
            modified: -5,
            changed: 1_000_000_000,
        }
    }

    fn file(name: &str, bytes: u64) -> (WorkspacePath, FileLook, String) {
        (path(name), look(bytes), format!("{bytes:040x}"))
    }

    /// The ledger of a new scratch folder, and that folder.
    fn ledger(name: &str) -> (FileLedger, PathBuf) {
        let store = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("{name}-{}", std::process::id()));
        fs::create_dir_all(&store).expect("the scratch folder is writable");
        let mut ledger = FileLedger::new(&store);
        ledger.catch_up().expect("the scratch folder is writable");
        (ledger, store)
    }

    #[test]
    fn a_file_is_known_as_it_looked_and_by_every_other_reader() {
        let (mut one, store) = ledger("ledger-readers");
        let mut other = FileLedger::new(&store);
        other.catch_up().unwrap();
        one.add(vec![file("a", 1), file("b\n", 0xab)], LATER)
            .unwrap();
        other.catch_up().unwrap();
        other.add(vec![file("a", 2)], LATER).unwrap();
        one.catch_up().unwrap();
        for ledger in [&one, &other] {
            assert_eq!(ledger.contents_of(&path("a"), &look(1)), None);
            let id = ledger.contents_of(&path("a"), &look(2));
            assert_eq!(id, Some(format!("{:040x}", 2)));
            let id = ledger.contents_of(&path("b\n"), &look(0xab));
            assert_eq!(id, Some(format!("{:040x}", 0xab)));
        }
        // What one forgets the other does too, but not which file the name led to.
        one.forget_contents_of(vec![path("a"), path("never there")])
            .unwrap();
        other.catch_up().unwrap();
        for ledger in [&one, &other] {
            assert_eq!(ledger.last_contents_of(&path("a")), None);
            assert_eq!(ledger.contents_of(&path("a"), &look(2)), None);
            assert_eq!(ledger.last_look_of(&path("a")), Some(&look(2)));
            assert!(ledger.last_contents_of(&path("b\n")).is_some());
            assert_eq!(ledger.looks().count(), 2);
        }
        fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn a_file_that_changed_within_two_seconds_is_not_kept() {
        let (mut ledger, store) = ledger("ledger-settled");
        let at = |second| Timestamp::from_second(second).unwrap();
        ledger.add(vec![file("a", 1)], at(2)).unwrap();
        assert_eq!(ledger.last_contents_of(&path("a")), None);
        ledger.add(vec![file("a", 1)], at(3)).unwrap();
        assert!(ledger.last_contents_of(&path("a")).is_some());
        let modified_later = FileLook {
            modified: 2_000_000_000,
            ..look(2)
        };
        let id = format!("{:040x}", 2);
        ledger
            .add(vec![(path("b"), modified_later, id)], at(3))
            .unwrap();
        assert_eq!(ledger.last_contents_of(&path("b")), None);
        fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn what_was_cut_off_is_written_over() {
        let (mut ledger, store) = ledger("ledger-cut");
        ledger.add(vec![file("a", 1)], LATER).unwrap();
        let first = fs::read(&ledger.place).unwrap();
        ledger.add(vec![file("b", 2), file("c", 3)], LATER).unwrap();
        let both = fs::read(&ledger.place).unwrap();
        for end in first.len()..both.len() {
            fs::write(&ledger.place, &both[..end]).unwrap();
            let mut reader = FileLedger::new(&store);
            reader.catch_up().unwrap();
            assert!(reader.last_contents_of(&path("a")).is_some(), "{end}");
            assert_eq!(reader.last_contents_of(&path("b")), None, "{end}");
            reader.add(vec![file("d", 4)], LATER).unwrap();
            let mut next = FileLedger::new(&store);
            next.catch_up().unwrap();
            assert!(next.last_contents_of(&path("d")).is_some(), "{end}");
        }
        fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn a_damaged_part_and_what_follows_it_are_not_believed() {
        let (mut ledger, store) = ledger("ledger-damaged");
        ledger.add(vec![file("a", 1)], LATER).unwrap();
        let first = fs::metadata(&ledger.place).unwrap().len();
        ledger.add(vec![file("b", 2)], LATER).unwrap();
        let mut held = fs::read(&ledger.place).unwrap();
        // The last digit of an id, which would be as good as any other.
        *held.last_mut().unwrap() ^= 1;
        fs::write(&ledger.place, &held).unwrap();
        let mut reader = FileLedger::new(&store);
        reader.catch_up().unwrap();
        assert!(reader.last_contents_of(&path("a")).is_some());
        assert_eq!(reader.last_contents_of(&path("b")), None);
        assert_eq!(reader.read_to, first);
        fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn a_look_has_the_time_to_the_nanosecond() {
        let (ledger, store) = ledger("ledger-look");
        let modified = UNIX_EPOCH + Duration::new(1_799_582_400, 123_456_789);
        ledger
            .file
            .as_ref()
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let look = FileLook::of(&fs::metadata(&ledger.place).unwrap());
        assert_eq!(look.modified, 1_799_582_400_123_456_789);
        fs::remove_dir_all(&store).unwrap();
    }

    #[test]
    fn entries_out_of_date_go_when_they_are_many() {
        let (mut ledger, store) = ledger("ledger-spare");
        let round = |bytes| {
            (0..1_000)
                .map(|name| file(&name.to_string(), bytes))
                .collect()
        };
        ledger.add(round(1), LATER).unwrap();
        let one_round = fs::metadata(&ledger.place).unwrap().len();
        let rounds = |ledger: &FileLedger| {
            let size = fs::metadata(&ledger.place).unwrap().len();
            size / one_round
        };
        for bytes in 2..=12 {
            if bytes == 6 {
                ledger = FileLedger::new(&store);
                ledger.catch_up().unwrap();
            }
            ledger.add(round(bytes), LATER).unwrap();
            assert_eq!(rounds(&ledger), bytes);
        }
        ledger.add(round(13), LATER).unwrap();
        assert_eq!(rounds(&ledger), 1);
        let mut reader = FileLedger::new(&store);
        reader.catch_up().unwrap();
        for name in 0..1_000 {
            let id = reader.contents_of(&path(&name.to_string()), &look(13));
            assert!(id.is_some(), "{name}");
        }
        fs::remove_dir_all(&store).unwrap();
    }
}
