//! A copy of the names of the keys in the Keychain, so that listing them asks the user nothing.
//!
//! macOS ties the keys to the build of Halter that stored them and asks for the user's password
//! when another build reads them. Anyone may see when the entry last changed, and the copy
//! counts only as long as that is the change it was made from.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Accounts;
use crate::key_address::KeyAddress;
use crate::private_file::replace_private_file;

/// What the file holds, which is no key.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Names {
    /// When the entry changed last, in the words of macOS.
    entry_changed: String,
    addresses: BTreeMap<String, Vec<String>>,
}

fn names_file(home: &Path) -> PathBuf {
    home.join("key-names.json")
}

/// The names in `home` of the keys in an entry that changed last at `entry_changed`, or none when
/// there is no copy of just that entry that can be read.
pub(super) fn read(home: &Path, entry_changed: &str) -> Option<Accounts> {
    let bytes = fs::read(names_file(home)).ok()?;
    let names: Names = serde_json::from_slice(&bytes).ok()?;
    if names.entry_changed != entry_changed {
        return None;
    }
    let mut accounts = Vec::new();
    for (address, names) in names.addresses {
        accounts.push((KeyAddress::of(&address).ok()?, names));
    }
    Some(accounts)
}

/// Keeps `accounts` in `home` as the names of the keys in the entry that changed last at
/// `entry_changed`. A kill part way leaves the copy that was there.
pub(super) fn write(home: &Path, entry_changed: &str, accounts: &Accounts) -> io::Result<()> {
    let names = Names {
        entry_changed: entry_changed.to_owned(),
        addresses: accounts
            .iter()
            .map(|(address, names)| (address.as_str().to_owned(), names.clone()))
            .collect(),
    };
    // Two processes can write at once, so each has a file of its own.
    let beside = home.join(format!("key-names.json.{}", std::process::id()));
    replace_private_file(&names_file(home), &beside, &serde_json::to_vec(&names)?)
}

/// Takes the copy in `home` away. It is fine when there is none.
pub(super) fn remove(home: &Path) -> io::Result<()> {
    match fs::remove_file(names_file(home)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        Ok(()) | Err(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANGED: &str = "2026-01-02 03:04:05 +0000";

    /// A folder for one test, removed when dropped.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Home {
            let folder = format!("halter-key-names-{name}-{}", std::process::id());
            Home(std::env::temp_dir().join(folder))
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            // A folder left in the temporary folder harms nothing.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn accounts() -> Accounts {
        let at = |url: &str| KeyAddress::of(url).unwrap();
        let names = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
        vec![
            (at("https://a.example"), names(&["default", "work"])),
            (at("https://b.example"), names(&["home"])),
        ]
    }

    #[test]
    fn names_come_back_only_for_the_entry_they_were_copied_from() {
        let home = Home::new("same-entry");
        assert_eq!(read(&home.0, CHANGED), None);
        write(&home.0, CHANGED, &accounts()).unwrap();
        assert_eq!(read(&home.0, CHANGED), Some(accounts()));
        assert_eq!(read(&home.0, "2026-01-02 03:04:06 +0000"), None);
    }

    #[test]
    fn a_copy_that_was_removed_or_is_damaged_gives_no_names() {
        let home = Home::new("no-copy");
        remove(&home.0).unwrap();
        write(&home.0, CHANGED, &accounts()).unwrap();
        remove(&home.0).unwrap();
        assert_eq!(read(&home.0, CHANGED), None);
        let no_address =
            format!(r#"{{"entry_changed":"{CHANGED}","addresses":{{"nowhere":["work"]}}}}"#);
        for damaged in ["", "{", &no_address] {
            fs::write(names_file(&home.0), damaged).unwrap();
            assert_eq!(read(&home.0, CHANGED), None, "{damaged}");
        }
    }

    #[test]
    fn a_copy_that_cannot_be_removed_is_a_failure() {
        let home = Home::new("stuck");
        fs::create_dir_all(names_file(&home.0)).unwrap();
        assert!(remove(&home.0).is_err());
    }
}
