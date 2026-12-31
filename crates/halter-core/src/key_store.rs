//! The API keys and credentials the user pasted, kept where no command of the model can read them.

mod key_file;
#[cfg(any(target_os = "macos", test))]
mod key_names;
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

/// The flat store is also read and round-tripped by builds without named accounts.
const KEYS_VERSION: u32 = 1;
const NESTED_VERSION: u32 = 2;

// Neither prefix can be a KeyAddress or an owner looked up by an older build.
const ACCOUNT: &str = "halter:model-account:";
const RETIRED: &str = "halter:retired-model-account:";

/// The name of the key that an address has when none was given.
pub const DEFAULT_NAME: &str = "default";

/// An address-map key that can't be a server origin or an environment variable.
const GITHUB_SIGN_IN: &str = "halter:github-sign-in";

/// What a message calls the Keychain.
#[cfg(target_os = "macos")]
const KEYCHAIN: &str = "the macOS Keychain";

/// The names of the keys stored for each address.
type Accounts = Vec<(KeyAddress, Vec<String>)>;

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
    /// The named key is not there.
    #[error("no key named {name} is stored for {owner}")]
    NoSuchKey {
        /// The address or credential name.
        owner: KeyOwner,
        /// The account name.
        name: String,
    },
    /// The key changed or was removed before an update could be written.
    #[error("the stored key for {0} changed while it was in use")]
    Changed(KeyOwner),
    /// The spelling is not available for a new account.
    #[error("use 1 to 40 letters, digits, hyphens or underscores; default is reserved")]
    InvalidAccountName,
    /// An earlier account used this name. Recorded sessions must not pick up a different key.
    #[error("this account name was used before; choose a different name")]
    RetiredAccount,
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
/// system's own question, which comes when another build of Halter made the entry. Only
/// [`KeyStore::accounts`] and a look for the key of an address that has none do without it, once
/// Halter knows the names of the keys.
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

/// Only the version field, read first so a malformed document never quotes a key in an error.
#[derive(Deserialize)]
struct VersionOnly {
    version: u32,
}

/// Everything the store holds. It has no `Debug` output, which would show the keys.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Keys {
    version: u32,
    #[serde(
        deserialize_with = "deserialize_addresses",
        serialize_with = "serialize_addresses"
    )]
    addresses: BTreeMap<String, BTreeMap<String, String>>,
    names: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Addresses {
    Flat(BTreeMap<String, String>),
    Nested(BTreeMap<String, BTreeMap<String, String>>),
}

fn deserialize_addresses<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, BTreeMap<String, String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let flat = match Addresses::deserialize(deserializer)? {
        Addresses::Flat(flat) => flat,
        Addresses::Nested(nested) => return Ok(nested),
    };
    let mut addresses = BTreeMap::<String, BTreeMap<String, String>>::new();
    for (id, key) in flat {
        let (address, name) = match id.strip_prefix(ACCOUNT) {
            Some(named) => named
                .split_once('|')
                .ok_or_else(|| serde::de::Error::custom("invalid stored account address"))?,
            None => (id.as_str(), DEFAULT_NAME),
        };
        if addresses
            .entry(address.to_owned())
            .or_default()
            .insert(name.to_owned(), key)
            .is_some()
        {
            return Err(serde::de::Error::custom("duplicate stored account"));
        }
    }
    Ok(addresses)
}

fn serialize_addresses<S>(
    addresses: &BTreeMap<String, BTreeMap<String, String>>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    // Old readers preserve unknown address strings on write. Named keys must not go into `names`,
    // which is also a source of credentials for tool servers.
    let flat: BTreeMap<_, _> = addresses
        .iter()
        .flat_map(|(address, keys)| {
            keys.iter().map(move |(name, key)| {
                let id = if name == DEFAULT_NAME {
                    address.clone()
                } else {
                    format!("{ACCOUNT}{address}|{name}")
                };
                (id, key)
            })
        })
        .collect();
    flat.serialize(serializer)
}

/// Whether `name` is available as the spelling of a new account, independent of the store.
pub fn valid_account_name(name: &str) -> bool {
    name != DEFAULT_NAME
        && (1..=40).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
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
        #[cfg(target_os = "macos")]
        if self.is_known_to_lack(owner) {
            return Ok(None);
        }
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
        self.read_and_change(|keys| match keys.of(owner) {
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
        self.read_and_change(|keys| {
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

    /// The key stored for `address` under `name`, or none.
    pub fn key_named(
        &self,
        address: &KeyAddress,
        name: &str,
    ) -> Result<Option<StoredKey>, KeyStoreError> {
        Ok(self.read()?.of_named(address, name).cloned().map(StoredKey))
    }

    /// Every stored account by exact address, with no key values. The names of one address are in
    /// alphabetical order.
    ///
    /// On macOS they come from a copy that Halter keeps in its home folder, and the system asks the
    /// user nothing. It can ask when there is no copy of the entry as it is now.
    pub fn accounts(&self) -> Result<Vec<(KeyAddress, Vec<String>)>, KeyStoreError> {
        #[cfg(target_os = "macos")]
        if let Place::Keychain = self.place {
            return self.accounts_in_the_keychain();
        }
        Ok(self.read()?.accounts())
    }

    #[cfg(target_os = "macos")]
    fn accounts_in_the_keychain(&self) -> Result<Accounts, KeyStoreError> {
        if let Some(known) = self.known_names() {
            return Ok(known);
        }
        let changed = keychain::last_change(&self.home);
        let accounts = self.read()?.accounts();
        // It takes no lock, so that a look never stops another Halter from storing a key. When the
        // entry changes meanwhile, this copy has the wrong time and does not count. The time has whole
        // seconds, so old names could stay only if this read falls between two changes of one second.
        if let Some(changed) = changed {
            // Without it macOS may ask at the next look, and nothing else is lost.
            let _ = key_names::write(&self.home, &changed, &accounts);
        }
        Ok(accounts)
    }

    /// The names of the keys in the Keychain as it is now, when Halter has a copy of them.
    #[cfg(target_os = "macos")]
    fn known_names(&self) -> Option<Accounts> {
        key_names::read(&self.home, &keychain::last_change(&self.home)?)
    }

    /// Whether the store has no key for `owner`, as far as that shows without a look at the keys.
    #[cfg(target_os = "macos")]
    fn is_known_to_lack(&self, owner: &KeyOwner) -> bool {
        let (Place::Keychain, KeyOwner::Address(address)) = (self.place, owner) else {
            return false;
        };
        self.known_names().is_some_and(|known| {
            !known
                .iter()
                .any(|(at, names)| at == address && names.iter().any(|name| name == DEFAULT_NAME))
        })
    }

    /// Stores `key` for `address` under `name`, which must have no other key yet for that
    /// address. One that is the same is fine. The name `default` is refused, since [`KeyStore::add`]
    /// stores that key.
    ///
    /// A kill part way or a full disk leaves the store as it was.
    pub fn add_named(
        &self,
        address: &KeyAddress,
        name: &str,
        key: &str,
    ) -> Result<(), KeyStoreError> {
        self.read_and_change(|keys| match keys.of_named(address, name) {
            Some(old) if old == key && name != DEFAULT_NAME => Ok(()),
            Some(_) => Err(KeyStoreError::OtherKeyStored(KeyOwner::Address(
                address.clone(),
            ))),
            None => {
                keys.check_new_name(address, name)?;
                keys.put_named(address, name, key);
                Ok(())
            }
        })
    }

    /// Removes the key stored for `address` under `name`. When no key remains for that address,
    /// the address is dropped from the store.
    pub fn remove_key(&self, address: &KeyAddress, name: &str) -> Result<(), KeyStoreError> {
        self.read_and_change(|keys| {
            if name == DEFAULT_NAME {
                return Err(KeyStoreError::InvalidAccountName);
            }
            if keys.of_named(address, name).is_some() {
                keys.retire(address, name);
                keys.remove_named(address, name);
            }
            Ok(())
        })
    }

    /// Renames the key for `address` from `old` to `new`. Fails when `new` is already taken.
    pub fn rename_key(
        &self,
        address: &KeyAddress,
        old: &str,
        new: &str,
    ) -> Result<(), KeyStoreError> {
        self.read_and_change(|keys| keys.rename_named(address, old, new))
    }

    /// Does what [`KeyStore::change`] does for a caller that has not read the store before.
    ///
    /// macOS may ask the user about the first read. Halter waits for that answer before it takes the
    /// lock, or another Halter could not store a renewed sign-in meanwhile and would lose it.
    fn read_and_change(
        &self,
        make: impl FnOnce(&mut Keys) -> Result<(), KeyStoreError>,
    ) -> Result<(), KeyStoreError> {
        self.read()?;
        self.change(make)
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
        keys.version = KEYS_VERSION;
        let bytes =
            serde_json::to_vec(&keys).map_err(|error| self.not_written(error.to_string()))?;
        match self.place {
            Place::File => key_file::write(&self.home, &bytes).map_err(not_written),
            #[cfg(target_os = "macos")]
            Place::Keychain => {
                // The copy goes first, so that a kill part way never leaves one that is wrong.
                key_names::remove(&self.home).map_err(not_written)?;
                keychain::write(&self.home, &bytes).map_err(|problem| self.not_written(problem))?;
                if let Some(changed) = keychain::last_change(&self.home) {
                    // Without it macOS may ask at the next look, and nothing else is lost.
                    let _ = key_names::write(&self.home, &changed, &keys.accounts());
                }
                Ok(())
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
        // Read the version first, so a malformed document never quotes a key in an error.
        let version: Option<VersionOnly> = serde_json::from_slice(&bytes).ok();
        let Some(version) = version else {
            return Err(KeyStoreError::NotValid(self.place_name()));
        };
        if !Keys::has_known_version(version.version) {
            return Err(KeyStoreError::NotValid(self.place_name()));
        }
        // The custom deserializer on `addresses` handles both v1 and v2 formats, regardless
        // of the version field. What serde says about a wrong value quotes it, and here a
        // value is a key.
        serde_json::from_slice::<Keys>(&bytes)
            .ok()
            .map(|mut keys| {
                keys.version = KEYS_VERSION;
                keys
            })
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
        if named {
            return self.names.get(key);
        }
        self.addresses
            .get(key)
            .and_then(|named| named.get(DEFAULT_NAME))
    }

    /// The key stored for `address` under `name`, or none.
    fn of_named(&self, address: &KeyAddress, name: &str) -> Option<&String> {
        self.addresses
            .get(address.as_str())
            .and_then(|named| named.get(name))
    }

    /// Every address that has at least one stored key.
    fn addresses(&self) -> Vec<KeyAddress> {
        self.addresses
            .keys()
            .filter_map(|s| KeyAddress::of(s).ok())
            .collect()
    }

    /// Every address that has a key, with the names of its keys.
    fn accounts(&self) -> Accounts {
        self.addresses()
            .into_iter()
            .map(|address| {
                let names = self.names_at(&address).into_iter().cloned().collect();
                (address, names)
            })
            .collect()
    }

    /// Every name that has a key for `address`.
    fn names_at(&self, address: &KeyAddress) -> Vec<&String> {
        let Some(named) = self.addresses.get(address.as_str()) else {
            return Vec::new();
        };
        named.keys().collect()
    }

    fn put(&mut self, owner: &KeyOwner, value: &str) {
        let (key, named) = owner.in_store();
        if named {
            self.names.insert(key.to_owned(), value.to_owned());
        } else {
            self.put_named_from_str(key, DEFAULT_NAME, value);
        }
    }

    /// Stores `value` for `address` under `name`.
    fn put_named(&mut self, address: &KeyAddress, name: &str, value: &str) {
        self.put_named_from_str(address.as_str(), name, value);
    }

    fn put_named_from_str(&mut self, address: &str, name: &str, value: &str) {
        self.addresses
            .entry(address.to_owned())
            .or_default()
            .insert(name.to_owned(), value.to_owned());
    }

    fn remove(&mut self, owner: &KeyOwner) {
        let (key, named) = owner.in_store();
        if named {
            self.names.remove(key);
        } else {
            self.remove_named_from_str(key, DEFAULT_NAME);
        }
    }

    /// Removes the key stored for `address` under `name`, and drops the address when no key
    /// remains.
    fn remove_named(&mut self, address: &KeyAddress, name: &str) {
        self.remove_named_from_str(address.as_str(), name);
    }

    fn remove_named_from_str(&mut self, address: &str, name: &str) {
        let had = self
            .addresses
            .get_mut(address)
            .map(|named| named.remove(name))
            .is_some_and(|removed| removed.is_some());
        if had {
            self.drop_if_empty(address);
        }
    }

    /// Drops an address whose last key was removed, or that has no keys.
    fn drop_if_empty(&mut self, address: &str) {
        if self.addresses.get(address).is_some_and(BTreeMap::is_empty) {
            self.addresses.remove(address);
        }
    }

    fn retired_id(address: &KeyAddress, name: &str) -> String {
        format!("{RETIRED}{address}|{name}")
    }

    fn check_new_name(&self, address: &KeyAddress, name: &str) -> Result<(), KeyStoreError> {
        if !valid_account_name(name) {
            return Err(KeyStoreError::InvalidAccountName);
        }
        if self
            .addresses
            .contains_key(&Self::retired_id(address, name))
        {
            return Err(KeyStoreError::RetiredAccount);
        }
        Ok(())
    }

    fn retire(&mut self, address: &KeyAddress, name: &str) {
        self.put_named_from_str(&Self::retired_id(address, name), DEFAULT_NAME, "");
    }

    /// Renames the key for `address` from `old` to `new`. Fails when `new` is taken.
    fn rename_named(
        &mut self,
        address: &KeyAddress,
        old: &str,
        new: &str,
    ) -> Result<(), KeyStoreError> {
        if old == DEFAULT_NAME {
            return Err(KeyStoreError::InvalidAccountName);
        }
        if old != new {
            self.check_new_name(address, new)?;
        }
        let named =
            self.addresses
                .get_mut(address.as_str())
                .ok_or_else(|| KeyStoreError::NoSuchKey {
                    owner: KeyOwner::Address(address.clone()),
                    name: old.to_owned(),
                })?;
        if old == new && named.contains_key(old) {
            return Ok(());
        }
        if named.contains_key(new) {
            return Err(KeyStoreError::OtherKeyStored(KeyOwner::Address(
                address.clone(),
            )));
        }
        let value = named.remove(old).ok_or_else(|| KeyStoreError::NoSuchKey {
            owner: KeyOwner::Address(address.clone()),
            name: old.to_owned(),
        })?;
        named.insert(new.to_owned(), value);
        self.retire(address, old);
        Ok(())
    }

    /// Whether the version field asks for a format this build reads.
    fn has_known_version(version: u32) -> bool {
        version == KEYS_VERSION || version == NESTED_VERSION
    }
}
