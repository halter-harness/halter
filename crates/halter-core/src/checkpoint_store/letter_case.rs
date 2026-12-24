//! Finds out whether the workspace's disk tells `Readme` from `README`.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::checkpoint_store::names_alike::loose_part;

/// Whether file names in `workspace` ignore letter case, as they do on a Mac's default disk.
///
/// It looks one existing name up in the other case and writes nothing. The store can lie on
/// another disk, so git's own answer, which it finds when it makes the store, may be wrong for
/// the workspace. A workspace whose names have no letters is judged by its own name.
pub fn ignores_letter_case(workspace: &Path) -> bool {
    let judge = |folder: &Path, names: &BTreeSet<OsString>| {
        judged_by_names(names, |listed, other| {
            same_file(&folder.join(listed), &folder.join(other))
        })
    };
    let by_its_own_name = || {
        let name = BTreeSet::from([workspace.file_name()?.to_owned()]);
        judge(workspace.parent()?, &name)
    };
    judge(workspace, &names_in(workspace))
        .or_else(by_its_own_name)
        .unwrap_or(false)
}

/// The name among `names`, which `folder` lists, that the disk takes for `name`. None when there is
/// none, as when nothing is there.
pub(crate) fn listed_name<'a>(
    folder: &Path,
    names: &'a BTreeSet<OsString>,
    name: &OsStr,
) -> Option<&'a OsStr> {
    if let Some(same) = names.get(name) {
        return Some(same);
    }
    let loose = loose_part(name.as_bytes());
    let is_it = |listed: &&OsString| {
        // Another link to the same file is another name.
        loose_part(listed.as_bytes()) == loose
            && same_file(&folder.join(listed), &folder.join(name)).unwrap_or(false)
    };
    names.iter().find(is_it).map(OsString::as_os_str)
}

/// Whether `name` and `other` are two spellings of one name in `folder`, or none when nothing is
/// at `name`. Two links to one file are two names, and the folder lists both.
pub(crate) fn is_one_name(folder: &Path, name: &OsStr, other: &OsStr) -> Option<bool> {
    let is_one_file = same_file(&folder.join(name), &folder.join(other))?;
    let are_both_listed = || {
        let names = names_in(folder);
        names.contains(name) && names.contains(other)
    };
    Some(is_one_file && !are_both_listed())
}

/// Whether the disk that lists `names` in one folder ignores letter case, or none when no name
/// can tell. `is_same_file` says whether a listed name and another one lead to one file.
fn judged_by_names(
    names: &BTreeSet<OsString>,
    is_same_file: impl Fn(&OsStr, &OsStr) -> Option<bool>,
) -> Option<bool> {
    names.iter().find_map(|name| {
        let swapped = swapped_case(name)?;
        if names.contains(&swapped) {
            // Two names, even when they are links to one file.
            return Some(false);
        }
        is_same_file(name, &swapped)
    })
}

/// The names `folder` lists, or none of them when it cannot be read.
pub(crate) fn names_in(folder: &Path) -> BTreeSet<OsString> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.file_name()))
        .collect()
}

/// `name` with each ASCII letter in its other case, or none when it has no such letter.
fn swapped_case(name: &OsStr) -> Option<OsString> {
    let swapped: Vec<u8> = name
        .as_bytes()
        .iter()
        .map(|&byte| {
            if byte.is_ascii_lowercase() {
                byte.to_ascii_uppercase()
            } else {
                byte.to_ascii_lowercase()
            }
        })
        .collect();
    (swapped != name.as_bytes()).then(|| OsString::from_vec(swapped))
}

/// Whether the two names lead to one file on disk. A link is looked at itself. None when the
/// first name leads to nothing, as when its file was removed since it was listed.
pub(crate) fn same_file(listed: &Path, other: &Path) -> Option<bool> {
    let listed = fs::symlink_metadata(listed).ok()?;
    let is_same = fs::symlink_metadata(other)
        .is_ok_and(|other| (listed.dev(), listed.ino()) == (other.dev(), other.ino()));
    Some(is_same)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swapping_changes_letters_and_nothing_else() {
        assert_eq!(
            swapped_case("Read-me_1.MD".as_ref()),
            Some("rEAD-ME_1.md".into())
        );
        assert_eq!(swapped_case("1234-5".as_ref()), None);
    }

    /// What a folder with these names says on a disk that ignores letter case, where the file
    /// `gone` was removed after it was listed.
    fn judged(names: &[&str]) -> Option<bool> {
        let names = names.iter().map(OsString::from).collect();
        judged_by_names(&names, |listed, other| {
            assert!(names.contains(listed) && !names.contains(other));
            (listed != "gone").then(|| listed.eq_ignore_ascii_case(other))
        })
    }

    #[test]
    fn the_first_name_that_can_tell_decides() {
        assert_eq!(judged(&["1234", "Readme"]), Some(true));
        assert_eq!(judged(&["gone", "readme"]), Some(true));
        assert_eq!(judged(&["1234", "gone"]), None);
        assert_eq!(judged(&["README", "readme"]), Some(false));
    }

    #[test]
    fn a_name_is_found_as_the_folder_lists_it() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("listed-name-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("key"), "").unwrap();
        fs::write(folder.join("note"), "").unwrap();
        // The first is another link to the same file. The second is what a disk that ignores letter
        // case makes of `key`.
        fs::hard_link(folder.join("key"), folder.join("backup")).unwrap();
        #[cfg(target_os = "linux")]
        fs::hard_link(folder.join("key"), folder.join("KEY")).unwrap();
        let names = ["backup", "key", "note"].map(OsString::from).into();
        let listed = |name: &str| listed_name(&folder, &names, name.as_ref());
        assert_eq!(listed("KEY"), Some("key".as_ref()));
        assert_eq!(listed("backup"), Some("backup".as_ref()));
        assert_eq!(listed("gone"), None);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_folder_is_judged_by_the_names_it_lists() {
        let names = names_in(Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(names.contains(OsStr::new("Cargo.toml")), "{names:?}");
    }

    #[test]
    fn a_name_that_is_gone_says_nothing_about_the_disk() {
        let here = Path::new("/");
        assert_eq!(same_file(Path::new("/nonexistent"), here), None);
        assert_eq!(same_file(here, Path::new("/nonexistent")), Some(false));
        assert_eq!(same_file(here, here), Some(true));
    }
}
