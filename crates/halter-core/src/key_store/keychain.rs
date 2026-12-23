//! The entry in the user's login Keychain that holds the stored keys on macOS.
//!
//! Halter makes the entry itself, through the system's own calls. macOS then ties it to Halter's
//! program and asks the user before another one may read it. An entry made with
//! `/usr/bin/security` would be open to every program that runs that tool.

use std::collections::HashMap;
use std::path::Path;

use apple_native_keyring_store::keychain::{Cred, MacKeychainDomain, Store};
use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};

/// The name the Keychain Access app shows for the entry.
const SERVICE: &str = "Halter API keys";

/// What the entry of the Halter whose home folder is `home` holds, or none when it has none.
pub(super) fn read(home: &Path) -> Result<Option<Vec<u8>>, String> {
    match entry(home).and_then(|entry| entry.get_secret()) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(problem(&error)),
    }
}

/// Replaces what the entry holds, and makes it when there is none.
pub(super) fn write(home: &Path, bytes: &[u8]) -> Result<(), String> {
    entry(home)
        .and_then(|entry| entry.set_secret(bytes))
        .map_err(|error| problem(&error))
}

/// Whether that entry is there. Only its name is read and not what it
/// holds, so macOS asks the user nothing.
pub(super) fn has_entry(home: &Path) -> bool {
    let account = home.to_string_lossy();
    let wanted = HashMap::from([("service", SERVICE), ("user", &*account)]);
    match Store::new().and_then(|store| store.search(&wanted)) {
        Ok(found) => !found.is_empty(),
        // With no Keychain to look in there is no entry either.
        Err(_) => false,
    }
}

/// The entry of one home folder, so a Halter with another home has other keys.
fn entry(home: &Path) -> Result<Entry, Error> {
    Cred::build(MacKeychainDomain::User, SERVICE, &home.to_string_lossy())
}

/// What went wrong, in words that hold nothing of the entry.
fn problem(error: &Error) -> String {
    match error {
        Error::PlatformFailure(cause) | Error::NoStorageAccess(cause) => cause.to_string(),
        _ => "the Keychain gave an answer Halter does not know".to_owned(),
    }
}
