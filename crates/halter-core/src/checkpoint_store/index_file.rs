//! Reads the store's index, the file in which git keeps what the workspace held at the last
//! snapshot.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

/// How long an entry's fixed part is: ten numbers of 4 bytes, the contents' SHA-1 and 2 bytes of
/// flags. The name follows it.
const FIXED_BYTES: usize = 62;

/// Where the file's size stands in the fixed part, as 4 bytes.
const SIZE_AT: usize = 36;

/// How many bytes hold what the disk said of the file: its times, its number, its kind, its owner
/// and its size.
const STATUS_BYTES: usize = 40;

/// How long the file's own start is: its mark, its version and how many entries it has.
const HEADER_BYTES: usize = 12;

/// The files a store holds from its last snapshot, sorted by the bytes of their names.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct IndexFile {
    entries: Vec<Entry>,
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    name: Vec<u8>,
    size: u32,
    /// What the disk said of the file when git last looked at it.
    status: [u8; STATUS_BYTES],
}

impl IndexFile {
    /// Reads the index of `store`. A store with no index yet holds no files.
    ///
    /// Fails when the file cannot be read or is not an index as Halter has git write it.
    pub(crate) fn read(store: &Path) -> io::Result<IndexFile> {
        match fs::read(store.join("index")) {
            Ok(bytes) => entries_in(&bytes)
                .map(|entries| IndexFile { entries })
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "the store's index is damaged")
                }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(IndexFile::default()),
            Err(error) => Err(error),
        }
    }

    /// How many files the store holds.
    pub(crate) fn files(&self) -> u64 {
        self.entries.len() as u64
    }

    /// How many bytes the files hold.
    pub(crate) fn bytes(&self) -> u64 {
        self.entries.iter().map(|entry| u64::from(entry.size)).sum()
    }

    /// How many bytes the stored file named `path` holds, or none when the store has no such
    /// file.
    pub(crate) fn size(&self, path: &[u8]) -> Option<u64> {
        self.entries
            .binary_search_by(|entry| entry.name.as_slice().cmp(path))
            .ok()
            .map(|at| u64::from(self.entries[at].size))
    }

    /// The `names` the store does not hold. With `ignore_case`, a name that differs from a
    /// stored one only in letter case is that file, as it is for git.
    pub(crate) fn not_stored(&self, mut names: Vec<Vec<u8>>, ignore_case: bool) -> Vec<Vec<u8>> {
        if ignore_case {
            let stored = self.entries.iter();
            let stored: HashSet<Vec<u8>> = stored
                .map(|entry| entry.name.to_ascii_lowercase())
                .collect();
            names.retain(|name| !stored.contains(&name.to_ascii_lowercase()));
        } else {
            names.retain(|name| self.size(name).is_none());
        }
        names
    }

    /// The files that git found the same as in `earlier`, an index with the same files, although
    /// something else about them had changed, such as their permission bits. Git does not see a
    /// change of those alone in the second in which it last looked at the file.
    pub(crate) fn touched_since(&self, earlier: &IndexFile) -> impl Iterator<Item = &[u8]> {
        self.entries
            .iter()
            .zip(&earlier.entries)
            .filter(|(now, then)| now.status != then.status)
            .map(|(now, _)| now.name.as_slice())
    }

    /// The files the store holds in `folder`, a path without a `/` at its end.
    pub(crate) fn inside(&self, folder: &[u8]) -> impl Iterator<Item = &[u8]> {
        let start = [folder, b"/"].concat();
        let first = self
            .entries
            .partition_point(|entry| entry.name.as_slice() < start.as_slice());
        self.entries[first..]
            .iter()
            .map(|entry| entry.name.as_slice())
            .take_while(move |name| name.starts_with(&start))
    }
}

/// The entries in an index of version 2, the only one Halter has git write. None when
/// the bytes are not one.
fn entries_in(bytes: &[u8]) -> Option<Vec<Entry>> {
    let number = |at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    if !bytes.starts_with(b"DIRC") || number(4)? != 2 {
        return None;
    }
    let count = usize::try_from(number(8)?).ok()?;
    // A damaged count cannot make this reserve more than the file could hold.
    let mut entries = Vec::with_capacity(count.min(bytes.len() / FIXED_BYTES));
    let mut at = HEADER_BYTES;
    for _ in 0..count {
        let name_and_rest = bytes.get(at + FIXED_BYTES..)?;
        let length = name_and_rest.iter().position(|&byte| byte == 0)?;
        entries.push(Entry {
            name: name_and_rest[..length].to_vec(),
            size: number(at + SIZE_AT)?,
            status: bytes.get(at..at + STATUS_BYTES)?.try_into().ok()?,
        });
        // One to eight zero bytes end an entry, so that the next starts at a multiple of eight.
        at += (FIXED_BYTES + length + 8) & !7;
    }
    Some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An index with these names and sizes, as git lays it out.
    fn index(files: &[(&str, u32)]) -> Vec<u8> {
        let mut bytes = b"DIRC\0\0\0\x02".to_vec();
        bytes.extend(u32::try_from(files.len()).unwrap().to_be_bytes());
        for (name, size) in files {
            let start = bytes.len();
            bytes.extend([0; SIZE_AT]);
            bytes.extend(size.to_be_bytes());
            bytes.resize(start + FIXED_BYTES, 0);
            bytes.extend(name.as_bytes());
            bytes.push(0);
            while !(bytes.len() - start).is_multiple_of(8) {
                bytes.push(0);
            }
        }
        bytes
    }

    fn read(files: &[(&str, u32)]) -> IndexFile {
        IndexFile {
            entries: entries_in(&index(files)).unwrap(),
        }
    }

    #[test]
    fn files_are_counted_and_found_whatever_their_names_length() {
        let index = read(&[("a", 1), ("ab", 20), ("abcdefgh/i", 300), ("b/c", 4)]);
        assert_eq!((index.files(), index.bytes()), (4, 325));
        assert_eq!(index.size(b"ab"), Some(20));
        assert_eq!(index.size(b"abcdefgh/i"), Some(300));
        assert_eq!(index.size(b"abc"), None);
        assert_eq!(index.size(b"b"), None);
    }

    #[test]
    fn a_folder_holds_the_names_below_it_and_no_others() {
        let index = read(&[("a-b", 0), ("a/x", 0), ("a/y/z", 0), ("a0", 0), ("b", 0)]);
        let inside: Vec<&[u8]> = index.inside(b"a").collect();
        assert_eq!(inside, [&b"a/x"[..], b"a/y/z"]);
        assert_eq!(index.inside(b"b").count(), 0);
    }

    #[test]
    fn bytes_that_are_no_index_are_refused() {
        let whole = index(&[("a", 1), ("b", 2)]);
        for end in [0, 4, 11, 40, whole.len() - 20] {
            assert_eq!(entries_in(&whole[..end]), None, "{end}");
        }
        let mut newer = whole.clone();
        newer[7] = 4;
        assert_eq!(entries_in(&newer), None);
        let mut endless = whole;
        endless[8] = 0xff;
        assert_eq!(entries_in(&endless), None);
    }

    #[test]
    fn a_name_in_other_letters_is_the_stored_file_only_where_case_does_not_count() {
        let index = read(&[("Read.md", 1)]);
        let names = || vec![b"Read.md".to_vec(), b"READ.md".to_vec(), b"new".to_vec()];
        let apart = [b"READ.md".to_vec(), b"new".to_vec()];
        assert_eq!(index.not_stored(names(), false), apart);
        assert_eq!(index.not_stored(names(), true), [b"new".to_vec()]);
    }
}
