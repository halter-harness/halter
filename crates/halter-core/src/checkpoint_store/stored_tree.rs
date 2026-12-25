//! Looks single paths up in a snapshot, without reading the rest of it.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::checkpoint_store::fast_import::StoredFile;
use crate::checkpoint_store::letter_case::{is_one_name, listed_name, names_in};
use crate::checkpoint_store::names_alike::loose_part;
use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoints::CheckpointFailure;
use crate::sha256::hex;
use crate::workspace_path::WorkspacePath;

/// How many bytes an id takes in a stored folder.
const ID_BYTES: usize = 20;

/// The folders of one snapshot, each read when it is first asked for.
pub(crate) struct StoredTree<'a, 'store> {
    reader: &'a mut ObjectReader<'store>,
    /// The id of the snapshot's top folder.
    top: String,
    folders: HashMap<String, Folder>,
    /// The names in the workspace's folders, each listed when it is first asked for.
    on_disk: HashMap<PathBuf, BTreeSet<OsString>>,
}

/// One name in a stored folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) name: Vec<u8>,
    /// Git's word for what it is.
    pub(crate) mode: String,
    pub(crate) id: String,
}

impl Entry {
    /// The mode of a folder.
    pub(crate) const FOLDER: &str = "40000";

    fn is_folder(&self) -> bool {
        self.mode == Entry::FOLDER
    }
}

/// A stored folder in which a name is found without a look at all the others.
struct Folder {
    entries: Vec<Entry>,
    by_name: HashMap<Vec<u8>, usize>,
    /// The entries whose names a disk may take for one, by what those have in common. Made when it is
    /// first asked for.
    alike: OnceCell<HashMap<Vec<u8>, Vec<usize>>>,
}

impl Folder {
    fn new(entries: Vec<Entry>) -> Folder {
        let names = entries.iter().map(|entry| entry.name.clone());
        Folder {
            by_name: names.zip(0..).collect(),
            alike: OnceCell::new(),
            entries,
        }
    }

    fn named(&self, name: &OsStr) -> Option<&Entry> {
        let at = self.by_name.get(name.as_bytes())?;
        Some(&self.entries[*at])
    }

    /// The entries whose names a disk may take for `name`, in the order in which they are stored.
    fn like(&self, name: &OsStr) -> impl Iterator<Item = &Entry> + Clone {
        let alike = self.alike.get_or_init(|| {
            let mut alike: HashMap<Vec<u8>, Vec<usize>> = HashMap::new();
            for (at, entry) in self.entries.iter().enumerate() {
                alike.entry(loose_part(&entry.name)).or_default().push(at);
            }
            alike
        });
        let found = alike.get(&loose_part(name.as_bytes()));
        found.into_iter().flatten().map(|at| &self.entries[*at])
    }
}

impl<'a, 'store> StoredTree<'a, 'store> {
    pub(crate) fn new(reader: &'a mut ObjectReader<'store>, top: &str) -> Self {
        StoredTree {
            reader,
            top: top.to_owned(),
            folders: HashMap::new(),
            on_disk: HashMap::new(),
        }
    }

    /// Whether the snapshot holds a file or a link at `path`.
    pub(crate) fn holds(&mut self, path: &WorkspacePath) -> Result<bool, CheckpointFailure> {
        Ok(self.contents_at(path)?.is_some())
    }

    /// The id of the contents that the snapshot holds at `path`, or none when it has no file or link
    /// there.
    pub(crate) fn contents_at(
        &mut self,
        path: &WorkspacePath,
    ) -> Result<Option<String>, CheckpointFailure> {
        let mut folder = self.top.clone();
        let mut parts = path.parts().peekable();
        while let Some(part) = parts.next() {
            match self.folder(&folder)?.named(part) {
                Some(entry) if parts.peek().is_none() => {
                    return Ok((!entry.is_folder()).then(|| entry.id.clone()));
                }
                Some(entry) if entry.is_folder() => folder = entry.id.clone(),
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    /// What the snapshot holds in the folder at `path`, or in its top folder for none. Nothing when
    /// it has no folder there.
    pub(crate) fn names_in(
        &mut self,
        path: Option<&WorkspacePath>,
    ) -> Result<&[Entry], CheckpointFailure> {
        let mut folder = self.top.clone();
        for part in path.into_iter().flat_map(WorkspacePath::parts) {
            match self.folder(&folder)?.named(part) {
                Some(entry) if entry.is_folder() => folder = entry.id.clone(),
                _ => return Ok(&[]),
            }
        }
        Ok(&self.folder(&folder)?.entries)
    }

    /// A name that nothing in the top folder has, also once `files` are put in.
    pub(crate) fn free_name(&mut self, files: &[StoredFile]) -> io::Result<String> {
        let stored = self.names_in(None);
        let stored = stored.map_err(|failure| io::Error::other(failure.to_string()))?;
        let stored = stored.iter().map(|entry| entry.name.len());
        let new = files.iter().filter_map(|file| file.path.parts().next());
        let longest = stored.chain(new.map(OsStr::len)).max();
        Ok("x".repeat(longest.unwrap_or(0) + 1))
    }

    /// The names the snapshot may hold under which the disk of `workspace`, which ignores letter
    /// case, finds what is at `path`.
    ///
    /// The last one is always `path` itself, with each part spelled as the snapshot holds it, or
    /// else as the disk lists it, or as it is where neither has one. The disk also takes an
    /// accented letter in either of its two forms, and only for a name that is there does it tell
    /// which two it takes for one. So before it stand the stored names that are gone and may have
    /// been the same.
    pub(crate) fn spelled_as_stored(
        &mut self,
        path: &WorkspacePath,
        workspace: &Path,
    ) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
        let mut names = Vec::new();
        let mut on_disk = std::mem::take(&mut self.on_disk);
        let mut folder = Some(self.top.clone());
        let mut spelled: Option<WorkspacePath> = None;
        for part in path.parts() {
            let stored = match &folder {
                Some(id) => Some(self.folder(id)?),
                None => None,
            };
            let mut found = stored.and_then(|stored| stored.named(part));
            let like = stored.into_iter().flat_map(|stored| stored.like(part));
            let is_alike = |entry: &&Entry| entry.name.eq_ignore_ascii_case(part.as_bytes());
            found = found.or_else(|| like.clone().find(is_alike));
            let mut listed = None;
            if found.is_none() {
                let place = spelled.as_ref().map_or(Path::new(""), |it| it.as_path());
                let place = workspace.join(place);
                for entry in like {
                    let name = OsStr::from_bytes(&entry.name);
                    match is_one_name(&place, name, part) {
                        Some(true) => found = Some(entry),
                        Some(false) => {}
                        None => names.push(WorkspacePath::below(spelled.as_ref(), name)),
                    }
                }
                if found.is_none() {
                    let on_disk = on_disk.entry(place.clone());
                    let on_disk = on_disk.or_insert_with(|| names_in(&place));
                    listed = listed_name(&place, on_disk, part);
                }
            }
            let stored = found.map(|entry| OsStr::from_bytes(&entry.name));
            let name = stored.or(listed).unwrap_or(part);
            spelled = Some(WorkspacePath::below(spelled.as_ref(), name));
            folder = found
                .filter(|entry| entry.is_folder())
                .map(|entry| entry.id.clone());
        }
        self.on_disk = on_disk;
        names.extend(spelled);
        Ok(names)
    }

    fn folder(&mut self, id: &str) -> Result<&Folder, CheckpointFailure> {
        if !self.folders.contains_key(id) {
            let bytes = self.reader.read(id)?;
            let entries = bytes.as_deref().and_then(entries_in);
            let entries = entries.ok_or_else(|| {
                failure(&format!(
                    "the checkpoint store's folder {id} is missing or damaged"
                ))
            })?;
            self.folders.insert(id.to_owned(), Folder::new(entries));
        }
        Ok(&self.folders[id])
    }
}

/// The names in a folder as git stores one: for each its mode, a space, the name, a zero byte and
/// the bytes of its id.
fn entries_in(mut bytes: &[u8]) -> Option<Vec<Entry>> {
    let mut entries = Vec::new();
    while !bytes.is_empty() {
        let space = bytes.iter().position(|&byte| byte == b' ')?;
        let end = space + bytes[space..].iter().position(|&byte| byte == 0)?;
        let id = bytes.get(end + 1..=end + ID_BYTES)?;
        entries.push(Entry {
            name: bytes[space + 1..end].to_vec(),
            mode: String::from_utf8_lossy(&bytes[..space]).into_owned(),
            id: hex(id),
        });
        bytes = &bytes[end + 1 + ID_BYTES..];
    }
    Some(entries)
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::path::Path;

    use jiff::Timestamp;

    use super::*;
    use crate::checkpoint_store::fast_import::{NewSnapshot, StoredAs, StoredFile, import};
    use crate::checkpoint_store::git_program::find_git;
    use crate::checkpoint_store::store_folder::prepare_store;
    use crate::checkpoint_store::store_git::StoreGit;

    /// The id git gives a folder with nothing in it.
    const EMPTY: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

    /// Runs `test` with the stored tree that holds files of these names and the store's folder,
    /// which is removed afterwards.
    fn with_tree(name: &str, names: &[&str], test: impl FnOnce(&mut StoredTree<'_, '_>, &Path)) {
        let store = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("{name}-{}", std::process::id()));
        fs::create_dir_all(&store).expect("the scratch folder is writable");
        let lock = File::create(store.join("lock")).expect("the scratch folder is writable");
        let git = StoreGit::new(find_git().expect("there is a git"), store.clone(), lock);
        prepare_store(&git).expect("the store can be made");
        let written = import(&git, |import| {
            let contents = import.store(b"x")?;
            let files: Vec<_> = names
                .iter()
                .map(|name| StoredFile {
                    path: path(name),
                    stored_as: StoredAs::File,
                    contents: contents.clone(),
                })
                .collect();
            import.write(&NewSnapshot {
                reference: "refs/sessions/a",
                parent: None,
                tree: EMPTY,
                removed: &[].into(),
                large_folders: &[],
                files: &files,
                free_name: "free",
                message: "",
                taken: Timestamp::UNIX_EPOCH,
            })
        });
        let written = written.expect("the store takes the files");
        let mut reader = ObjectReader::start(&git).expect("git starts");
        test(&mut StoredTree::new(&mut reader, &written.tree), &store);
        fs::remove_dir_all(&store).expect("the scratch folder is writable");
    }

    fn path(name: &str) -> WorkspacePath {
        WorkspacePath::new(name).expect("the name is sound")
    }

    fn spelled(tree: &mut StoredTree<'_, '_>, name: &str, workspace: &Path) -> String {
        let names = tree.spelled_as_stored(&path(name), workspace);
        let names = names.expect("the store can be read");
        let names: Vec<_> = names.iter().map(ToString::to_string).collect();
        names.join(" ")
    }

    #[test]
    fn a_path_is_found_and_spelled_as_the_store_holds_it() {
        let names = ["Src/Main", "Src/main", "Src/Deep/a", "b", "cafe\u{301}/a"];
        with_tree("stored-tree", &names, |tree, store| {
            let held = ["Src/Main", "Src/Deep/a", "b", "Src", "src/Main", "b/x", "c"];
            let held = held.map(|name| tree.holds(&path(name)).unwrap());
            assert_eq!(held, [true, true, true, false, false, false, false]);
            let mut spelled = |name: &str| spelled(tree, name, store);
            assert_eq!(spelled("src/main"), "Src/main");
            assert_eq!(spelled("SRC/MAIN"), "Src/Main");
            assert_eq!(spelled("src/deep/New/a"), "Src/Deep/New/a");
            assert_eq!(spelled("B/src"), "b/src");
            // With nothing on the disk it can be either.
            assert_eq!(spelled("caf\u{e9}/a"), "cafe\u{301} caf\u{e9}/a");
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_accent_in_another_form_is_another_name_where_the_disk_lists_both() {
        let names = ["e\u{301}-linked", "e\u{301}-there"];
        with_tree("stored-accents", &names, |tree, store| {
            for name in ["e\u{301}-there", "\u{e9}-linked"] {
                fs::write(store.join(name), "").unwrap();
            }
            let link = store.join("e\u{301}-linked");
            fs::hard_link(store.join("\u{e9}-linked"), link).unwrap();
            assert_eq!(spelled(tree, "\u{e9}-there", store), "\u{e9}-there");
            assert_eq!(spelled(tree, "\u{e9}-linked", store), "\u{e9}-linked");
        });
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_path_is_spelled_as_the_disk_lists_it_where_the_store_has_none() {
        with_tree("stored-new", &["e\u{301}-there"], |tree, store| {
            fs::write(store.join("e\u{301}-there"), "").unwrap();
            fs::create_dir(store.join("New")).unwrap();
            fs::write(store.join("New/File"), "").unwrap();
            assert_eq!(spelled(tree, "\u{e9}-there", store), "e\u{301}-there");
            assert_eq!(spelled(tree, "new/file", store), "New/File");
            assert_eq!(spelled(tree, "new/gone", store), "New/gone");
        });
    }

    #[test]
    fn a_stored_folder_cut_short_is_told_as_damaged() {
        let whole = [
            b"40000 a b\0".as_slice(),
            &[1; 20],
            b"100644 c\0",
            &[0xab; 20],
        ]
        .concat();
        let entries = entries_in(&whole).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            (&entries[0].name[..], entries[0].is_folder()),
            (&b"a b"[..], true)
        );
        assert_eq!(
            (&entries[1].name[..], entries[1].is_folder()),
            (&b"c"[..], false)
        );
        assert_eq!(entries[1].id, "ab".repeat(20));
        for end in [3, 7, 20, whole.len() - 1] {
            assert_eq!(entries_in(&whole[..end]), None, "{end}");
        }
    }
}
