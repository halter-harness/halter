//! The API keys and credentials the user pasted, kept where no command of the model can read them.

mod key_file;
#[cfg(target_os = "macos")]
mod keychain;

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::file_lock::FileLock;
use crate::key_address::KeyAddress;
use crate::private_file::make_private_folder;

/// The version of the stored form that this build reads and writes.
const KEYS_VERSION: u32 = 1;

/// An address-map key that can't be a server origin or an environment variable.
const GITHUB_SIGN_IN: &str = "halter:github-sign-in";

/// What a message calls the Keychain.
#[cfg(target_os = "macos")]
const KEYCHAIN: &str = "the macOS Keychain";

/// A key or credential from the store. Its `Debug` output does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredKey(String);

impl StoredKey {
    /// The key itself, to be sent to its owner and to nobody else.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for StoredKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("StoredKey(hidden)")
    }
}

/// Whom a stored key belongs to. Only the same owner gets it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyOwner {
    /// The server at an address, such as a model provider's.
    Address(KeyAddress),
    /// Something that has no address, such as an MCP server that runs as a program, by the name
    /// the policy file gives its credential.
    Name(String),
    /// Halter's own GitHub sign-in, never a named credential or a key for a model endpoint.
    GitHub,
}

impl fmt::Display for KeyOwner {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyOwner::Address(address) => address.fmt(formatter),
            KeyOwner::Name(name) => formatter.write_str(name),
            KeyOwner::GitHub => formatter.write_str("GitHub sign-in"),
        }
    }
}

/// Why the store could not be used. No message holds a key.
#[derive(Debug, Error)]
pub enum KeyStoreError {
    /// The owner has another key already, which is still there.
    #[error("another key is already stored for {0}")]
    OtherKeyStored(KeyOwner),
    /// The key changed or was removed before an update could be written.
    #[error("the stored key for {0} changed while it was in use")]
    Changed(KeyOwner),
    /// Another Halter is changing the store at this moment.
    #[error("another Halter is changing the stored keys, so try again in a moment")]
    InUse,
    /// Other users of the machine may read or change the key file, so it is not used.
    #[error(
        "other users of this machine can open {}, which holds API keys: run `chmod 600` on it",
        .0.display()
    )]
    OpenToOthers(PathBuf),
    /// The key file is a link. No sandbox hides the file it leads to, so it is not used.
    #[error(
        "{} is a link, and commands could read the file it leads to: move that file here",
        .0.display()
    )]
    IsALink(PathBuf),
    /// The store holds something this build does not read. Nothing was changed.
    #[error("the stored API keys in {0} are damaged or from a newer Halter")]
    NotValid(String),
    /// The store could not be read.
    #[error("cannot read the stored API keys in {place}: {problem}")]
    Unreadable {
        /// Where the keys are.
        place: String,
        /// What the operating system said.
        problem: String,
    },
    /// The store could not be written, and what it held is still there. Only when the very last
    /// step failed, the flush of the home folder, does it hold the new key, and a power cut may
    /// undo that.
    #[error("cannot store the API key in {place}: {problem}")]
    NotWritten {
        /// Where the keys are.
        place: String,
        /// What the operating system said.
        problem: String,
    },
}

/// Where the keys of one Halter home folder are kept.
///
/// All of them are one entry, so macOS asks about them once. Every call reads the store afresh
/// and blocks until it is done. On macOS that can take as long as the user needs to answer the
/// system's own question, which comes when another build of Halter made the entry.
#[derive(Debug, Clone)]
pub struct KeyStore {
    home: PathBuf,
    place: Place,
}

#[derive(Debug, Clone, Copy)]
enum Place {
    /// A file in the home folder that only the user can read.
    File,
    /// The user's login Keychain.
    #[cfg(target_os = "macos")]
    Keychain,
}

/// Everything the store holds. It has no `Debug` output, which would show the keys.
#[derive(Serialize, Deserialize)]
// A field that this build does not know would be lost at the next write.
#[serde(deny_unknown_fields)]
struct Keys {
    version: u32,
    addresses: BTreeMap<String, String>,
    names: BTreeMap<String, String>,
}

/// Each place that holds keys of the Halter whose home folder is `home`, named for a message.
/// Looking gives no key out, so macOS asks the user nothing.
///
/// A file that can't be looked at is named too, since a command may know a way.
pub fn places_with_keys(home: &Path) -> Vec<String> {
    let files = key_file::files_with_keys(home);
    let places = files.iter().map(|file| file.display().to_string());
    #[cfg(target_os = "macos")]
    let places = places.chain(keychain::has_entry(home).then(|| KEYCHAIN.to_owned()));
    places.collect()
}

impl KeyStore {
    /// The store this system offers to the Halter whose home folder is `home`: the Keychain on
    /// macOS, and a file in `home` elsewhere. Nothing is read or made until it is used.
    pub fn of_this_system(home: &Path) -> KeyStore {
        KeyStore {
            home: home.to_owned(),
            #[cfg(target_os = "macos")]
            place: Place::Keychain,
            #[cfg(not(target_os = "macos"))]
            place: Place::File,
        }
    }

    /// The store that keeps its keys in a file in `home` on every system.
    pub fn in_a_file(home: &Path) -> KeyStore {
        KeyStore {
            home: home.to_owned(),
            place: Place::File,
        }
    }

    /// The key stored for exactly `owner`, or none.
    pub fn key_of(&self, owner: &KeyOwner) -> Result<Option<StoredKey>, KeyStoreError> {
        Ok(self.read()?.of(owner).cloned().map(StoredKey))
    }

    /// Every key whose owner is a name, by that name.
    pub fn named_keys(&self) -> Result<BTreeMap<String, StoredKey>, KeyStoreError> {
        let names = self.read()?.names.into_iter();
        Ok(names.map(|(name, key)| (name, StoredKey(key))).collect())
    }

    /// Those of `owners` that have a key, from one look at the store.
    pub fn with_a_key(&self, owners: Vec<KeyOwner>) -> Result<Vec<KeyOwner>, KeyStoreError> {
        let keys = self.read()?;
        Ok(owners
            .into_iter()
            .filter(|owner| keys.of(owner).is_some())
            .collect())
    }

    /// Stores `key` for `owner`, which must have no other key yet. One that is the same is fine.
    ///
    /// A kill part way or a full disk leaves the store as it was.
    pub fn add(&self, owner: &KeyOwner, key: &str) -> Result<(), KeyStoreError> {
        self.change(|keys| match keys.of(owner) {
            Some(old) if old != key => Err(KeyStoreError::OtherKeyStored(owner.clone())),
            _ => {
                keys.put(owner, key);
                Ok(())
            }
        })
    }

    /// Stores `key` for `owner` in the place of any other. Call it once the user has said yes to
    /// losing the old one.
    ///
    /// A kill part way or a full disk leaves the store as it was.
    pub fn replace(&self, owner: &KeyOwner, key: &str) -> Result<(), KeyStoreError> {
        self.change(|keys| {
            keys.put(owner, key);
            Ok(())
        })
    }

    /// Replaces or removes `owner`'s key only if it is still `previous`, or still absent when
    /// `previous` is `None`. The comparison and write use one lock so a late refresh can't bring
    /// back a forgotten sign-in or replace a newer one.
    pub fn replace_if(
        &self,
        owner: &KeyOwner,
        previous: Option<&StoredKey>,
        key: Option<&str>,
    ) -> Result<(), KeyStoreError> {
        self.change(|keys| {
            let previous = previous.map(StoredKey::expose);
            if keys.of(owner).map(String::as_str) != previous {
                return Err(KeyStoreError::Changed(owner.clone()));
            }
            if let Some(key) = key {
                keys.put(owner, key);
            } else {
                keys.remove(owner);
            }
            Ok(())
        })
    }

    /// Reads the store, lets `make` change it, and writes it, while no other Halter does so.
    fn change(
        &self,
        make: impl FnOnce(&mut Keys) -> Result<(), KeyStoreError>,
    ) -> Result<(), KeyStoreError> {
        let not_written = |error: io::Error| self.not_written(error.to_string());
        make_private_folder(&self.home).map_err(not_written)?;
        let _lock = FileLock::try_take(&self.home.join("keys.lock"))
            .map_err(not_written)?
            .ok_or(KeyStoreError::InUse)?;
        let mut keys = self.read()?;
        make(&mut keys)?;
        let bytes =
            serde_json::to_vec(&keys).map_err(|error| self.not_written(error.to_string()))?;
        match self.place {
            Place::File => key_file::write(&self.home, &bytes).map_err(not_written),
            #[cfg(target_os = "macos")]
            Place::Keychain => {
                keychain::write(&self.home, &bytes).map_err(|problem| self.not_written(problem))
            }
        }
    }

    fn read(&self) -> Result<Keys, KeyStoreError> {
        let bytes = match self.place {
            Place::File => key_file::read(&self.home)?,
            #[cfg(target_os = "macos")]
            Place::Keychain => {
                keychain::read(&self.home).map_err(|problem| KeyStoreError::Unreadable {
                    place: self.place_name(),
                    problem,
                })?
            }
        };
        let Some(bytes) = bytes else {
            return Ok(Keys {
                version: KEYS_VERSION,
                addresses: BTreeMap::new(),
                names: BTreeMap::new(),
            });
        };
        // What serde says about a wrong value quotes it, and here a value is a key.
        serde_json::from_slice::<Keys>(&bytes)
            .ok()
            .filter(|keys| keys.version == KEYS_VERSION)
            .ok_or_else(|| KeyStoreError::NotValid(self.place_name()))
    }

    fn not_written(&self, problem: String) -> KeyStoreError {
        KeyStoreError::NotWritten {
            place: self.place_name(),
            problem,
        }
    }

    /// Halter's home folder, where the store has its lock and, on Linux, its file.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// What a message calls the place where the keys are.
    pub fn place_name(&self) -> String {
        match self.place {
            Place::File => key_file::key_file(&self.home).display().to_string(),
            #[cfg(target_os = "macos")]
            Place::Keychain => KEYCHAIN.to_owned(),
        }
    }
}

impl KeyOwner {
    fn in_store(&self) -> (&str, bool) {
        match self {
            KeyOwner::Address(address) => (address.as_str(), false),
            KeyOwner::Name(name) => (name, true),
            // Older builds preserve unknown address entries, but only address owners look them up.
            KeyOwner::GitHub => (GITHUB_SIGN_IN, false),
        }
    }
}

impl Keys {
    fn of(&self, owner: &KeyOwner) -> Option<&String> {
        let (key, named) = owner.in_store();
        let entries = if named { &self.names } else { &self.addresses };
        entries.get(key)
    }

    fn put(&mut self, owner: &KeyOwner, value: &str) {
        let (entries, key) = self.entry_for(owner);
        entries.insert(key.to_owned(), value.to_owned());
    }

    fn remove(&mut self, owner: &KeyOwner) {
        let (entries, key) = self.entry_for(owner);
        entries.remove(key);
    }

    fn entry_for<'a>(&mut self, owner: &'a KeyOwner) -> (&mut BTreeMap<String, String>, &'a str) {
        let (key, named) = owner.in_store();
        let entries = if named {
            &mut self.names
        } else {
            &mut self.addresses
        };
        (entries, key)
    }
}
