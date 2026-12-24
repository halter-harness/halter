//! Joins the store's new packs and loose objects into one pack, and leaves its large packs alone.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::Stdio;

use crate::checkpoint_store::store_folder::write_whole;
use crate::checkpoint_store::store_git::{StoreGit, why_it_failed};

/// The store's file with the names of the packs whose files are stored as their differences.
/// The others are left by snapshots of many files, which store each one whole.
const JOINED_FILE: &str = "joined-packs";

/// A pack with fewer objects than this is small. The copy of a workspace leaves one with a few
/// hundred to a few thousand for each group of files.
const SMALL_PACK: u64 = 20_000;

/// How many objects a pack holds, by its name without an ending.
type Packs = BTreeMap<String, u64>;

/// The packs a joining takes together, and the ones it leaves.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ToJoin {
    joined: Vec<String>,
    left: Vec<String>,
}

impl ToJoin {
    /// Takes every new pack, and of the others those that are not twice as large as all that is
    /// taken before them. So a store never has many packs, and an object is written again only
    /// when the pack around it has grown a lot.
    fn choose(packs: Packs, joined_before: &[String], loose: usize) -> ToJoin {
        let (old, new): (Packs, Packs) = packs
            .into_iter()
            .partition(|(name, _)| joined_before.contains(name));
        let mut taken = loose as u64 + new.values().sum::<u64>();
        let mut joined: Vec<String> = new.into_keys().collect();
        let mut left = Vec::new();
        let mut old: Vec<_> = old.into_iter().collect();
        old.sort_by_key(|(_, objects)| *objects);
        for (name, objects) in old {
            if left.is_empty() && objects < 2 * taken {
                taken += objects;
                joined.push(name);
            } else {
                left.push(name);
            }
        }
        ToJoin { joined, left }
    }

    /// What there is to join in `store`, which has this many `loose` objects. The caller holds the
    /// store's lock.
    pub(crate) fn of(store: &Path, loose: usize) -> io::Result<ToJoin> {
        let packs = whole_packs(store)?;
        Ok(ToJoin::choose(packs, &joined_before(store)?, loose))
    }

    /// Takes the small new packs in `store` alone.
    pub(crate) fn small_ones(store: &Path) -> io::Result<ToJoin> {
        let packs = whole_packs(store)?;
        Ok(ToJoin::choose_small(packs, &joined_before(store)?))
    }

    fn choose_small(packs: Packs, joined_before: &[String]) -> ToJoin {
        let is_small = |(name, objects): &(String, u64)| {
            *objects < SMALL_PACK && !joined_before.contains(name)
        };
        let (small, others): (Packs, Packs) = packs.into_iter().partition(is_small);
        ToJoin {
            joined: small.into_keys().collect(),
            left: others.into_keys().collect(),
        }
    }

    /// Writes one pack with what the packs to join and the loose objects hold, held by a snapshot
    /// or not. Nothing is removed. Returns the id of the pack, or none when they hold nothing.
    pub(crate) fn write_pack(&self, git: &StoreGit) -> io::Result<Option<String>> {
        // Snapshots leave files uncompressed against each other in their packs, and git takes
        // what is in one pack for as small as it gets.
        self.pack_with(git, &["--no-reuse-delta", "--unpacked"])
    }

    /// Writes one pack with what the packs to join hold, as it is in them. That is quick, and saves
    /// no space.
    pub(crate) fn write_pack_quickly(&self, git: &StoreGit) -> io::Result<Option<String>> {
        self.pack_with(git, &["--window=0"])
    }

    fn pack_with(&self, git: &StoreGit, how: &[&str]) -> io::Result<Option<String>> {
        let mut child = git
            .command()?
            .args(["pack-objects", "--quiet", "--non-empty"])
            .args(["--delta-base-offset", "--stdin-packs"])
            .args(how)
            .arg(git.store().join("objects/pack/pack"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let joined = self.joined.iter().map(|name| format!("{name}.pack\n"));
        let left = self.left.iter().map(|name| format!("^{name}.pack\n"));
        let lines: String = joined.chain(left).collect();
        // Git writes nothing before it has read every line.
        let sent = child
            .stdin
            .take()
            .map_or(Ok(()), |mut input| input.write_all(lines.as_bytes()));
        let ended = child.wait_with_output()?;
        if !ended.status.success() {
            return Err(io::Error::other(why_it_failed(&ended)));
        }
        sent?;
        let id = String::from_utf8_lossy(&ended.stdout).trim().to_owned();
        Ok((!id.is_empty()).then_some(id))
    }

    /// Removes the packs whose objects the pack `id` holds now, and notes that this one is done.
    /// The caller holds the store's lock.
    pub(crate) fn replace_with(self, store: &Path, id: Option<&str>) -> io::Result<()> {
        self.remove_joined(store, id)?;
        let name = id.map(|id| format!("pack-{id}"));
        let done = self.left.into_iter().chain(name).collect::<Vec<_>>();
        write_whole(&store.join(JOINED_FILE), done.join("\n").as_bytes())
    }

    /// How many bytes the packs to join have in `store`.
    pub(crate) fn bytes(&self, store: &Path) -> io::Result<u64> {
        let folder = store.join("objects/pack");
        let packs = self.joined.iter();
        let sizes = packs.map(|name| Ok(fs::metadata(folder.join(format!("{name}.pack")))?.len()));
        sizes.sum()
    }

    /// Removes the packs whose objects the pack `id` holds now. Fails and removes nothing when that
    /// one is not there. The caller holds the store's lock.
    pub(crate) fn remove_joined(&self, store: &Path, id: Option<&str>) -> io::Result<()> {
        let name = id.map(|id| format!("pack-{id}"));
        let folder = store.join("objects/pack");
        let is_there = name
            .iter()
            .any(|name| folder.join(format!("{name}.idx")).exists());
        if !self.joined.is_empty() && !is_there {
            return Err(io::Error::other("git wrote no pack"));
        }
        for old in &self.joined {
            if Some(old) == name.as_ref() {
                continue;
            }
            // Without its index a pack is no longer one, and a killed joining leaves the rest to
            // the next tidying.
            for ending in ["idx", "rev", "pack"] {
                remove_if_there(&folder.join(format!("{old}.{ending}")))?;
            }
        }
        Ok(())
    }
}

/// Notes that of the packs of `store` this `pack` alone has its files stored as differences. The
/// caller holds the store's lock.
pub(crate) fn note_joined(store: &Path, pack: Option<&str>) -> io::Result<()> {
    write_whole(
        &store.join(JOINED_FILE),
        pack.unwrap_or_default().as_bytes(),
    )
}

/// Whether `store` has a pack that no joining took yet.
pub(crate) fn has_new_packs(store: &Path) -> io::Result<bool> {
    let before = joined_before(store)?;
    let packs = whole_packs(store)?;
    Ok(packs.keys().any(|name| !before.contains(name)))
}

fn joined_before(store: &Path) -> io::Result<Vec<String>> {
    match fs::read_to_string(store.join(JOINED_FILE)) {
        Ok(names) => Ok(names.lines().map(str::to_owned).collect()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// The packs that git can use, which are those with an index.
fn whole_packs(store: &Path) -> io::Result<Packs> {
    let mut packs = Packs::new();
    for file in fs::read_dir(store.join("objects/pack"))? {
        let file = file?.path();
        let name = file.file_stem().map(|name| name.to_string_lossy());
        let is_index = file.extension().is_some_and(|ending| ending == "idx");
        if let Some(name) = name
            && is_index
            && name.starts_with("pack-")
            && file.with_extension("pack").exists()
        {
            packs.insert(name.into_owned(), objects_in(&file)?);
        }
    }
    Ok(packs)
}

/// How many objects the pack with this index holds.
fn objects_in(index: &Path) -> io::Result<u64> {
    // After 8 bytes come 256 counts of 4 bytes each. The last one is of all objects.
    let mut index = File::open(index)?;
    index.seek(SeekFrom::Start(8 + 255 * 4))?;
    let mut count = [0; 4];
    index.read_exact(&mut count)?;
    Ok(u32::from_be_bytes(count).into())
}

fn remove_if_there(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_packs_are_joined_and_a_large_old_one_is_left_until_they_add_up() {
        let packs = |sizes: &[(&str, u64)]| -> Packs {
            let sizes = sizes.iter();
            sizes
                .map(|(name, objects)| ((*name).to_owned(), *objects))
                .collect()
        };
        let old = ["large", "small", "middle"].map(str::to_owned);
        let sizes = [("large", 1_000), ("middle", 80), ("small", 19), ("new", 7)];
        let chosen = |loose| {
            let ToJoin { joined, left } = ToJoin::choose(packs(&sizes), &old, loose);
            (joined.join(" "), left.join(" "))
        };
        let expected = |joined: &str, left: &str| (joined.to_owned(), left.to_owned());
        assert_eq!(chosen(0), expected("new", "small middle large"));
        assert_eq!(chosen(3), expected("new small", "middle large"));
        assert_eq!(chosen(15), expected("new small middle", "large"));
        assert_eq!(chosen(395), expected("new small middle large", ""));
        // A new one is taken however large it is.
        let ToJoin { joined, .. } = ToJoin::choose(packs(&sizes), &[], 0);
        assert_eq!(joined, ["large", "middle", "new", "small"]);
    }

    #[test]
    fn a_quick_joining_takes_only_new_packs_that_are_small() {
        let sizes = [("large", SMALL_PACK), ("new", SMALL_PACK - 1), ("old", 1)];
        let packs = sizes.map(|(name, objects)| (name.to_owned(), objects));
        let ToJoin { joined, left } = ToJoin::choose_small(packs.into(), &["old".to_owned()]);
        assert_eq!(joined, ["new"]);
        assert_eq!(left, ["large", "old"]);
    }

    #[test]
    fn a_file_that_is_not_there_is_no_failure_and_one_that_cannot_be_used_is() {
        let folder = format!("halter-pack-joining-{}", std::process::id());
        let store = std::env::temp_dir().join(folder);
        fs::create_dir_all(&store).unwrap();
        let file = store.join(JOINED_FILE);
        assert_eq!(joined_before(&store).unwrap(), Vec::<String>::new());
        remove_if_there(&file).unwrap();
        // A folder can be neither read nor removed as a file.
        fs::create_dir(&file).unwrap();
        joined_before(&store).unwrap_err();
        remove_if_there(&file).unwrap_err();
        fs::remove_dir_all(&store).unwrap();
    }
}
