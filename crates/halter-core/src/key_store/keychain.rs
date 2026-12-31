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
use security_framework::base::Error as SystemError;
use security_framework::item::{ItemClass, ItemSearchOptions};
use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};

/// The name the Keychain Access app shows for the entry.
const SERVICE: &str = "Halter API keys";

/// What macOS answers when the user has no Keychain at all, its `errSecNoDefaultKeychain`.
const NO_KEYCHAIN: i32 = -25307;

/// What the entry of the Halter whose home folder is `home` holds, or none when it has none. A
/// user without a Keychain has none either.
pub(super) fn read(home: &Path) -> Result<Option<Vec<u8>>, String> {
    match entry(home).and_then(|entry| entry.get_secret()) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(Error::NoEntry) => Ok(None),
        Err(Error::PlatformFailure(cause)) if is_no_keychain(&*cause) => Ok(None),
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

/// When the entry changed last, in the words of macOS and to the second, or none when there is no
/// entry or macOS does not say. What the entry holds is not read, so macOS asks the user nothing.
pub(super) fn last_change(home: &Path) -> Option<String> {
    let keychain = SecKeychain::default_for_domain(SecPreferencesDomain::User).ok()?;
    let mut entry = ItemSearchOptions::new();
    entry
        .keychains(&[keychain])
        .class(ItemClass::generic_password())
        .service(SERVICE)
        .account(&home.to_string_lossy())
        .load_attributes(true);
    let found = entry.search().ok()?;
    found.first()?.simplify_dict()?.remove("mdat")
}

/// The entry of one home folder, so a Halter with another home has other keys.
fn entry(home: &Path) -> Result<Entry, Error> {
    Cred::build(MacKeychainDomain::User, SERVICE, &home.to_string_lossy())
}

fn is_no_keychain(cause: &(dyn std::error::Error + 'static)) -> bool {
    let answer = cause.downcast_ref::<SystemError>();
    answer.is_some_and(|answer| answer.code() == NO_KEYCHAIN)
}

/// What went wrong, in words that hold nothing of the entry and end without a full stop.
fn problem(error: &Error) -> String {
    match error {
        Error::PlatformFailure(cause) | Error::NoStorageAccess(cause) => {
            cause.to_string().trim_end_matches('.').to_owned()
        }
        _ => "the Keychain gave an answer Halter does not know".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answer_that_there_is_no_keychain_counts_as_no_entry() {
        let denied = -128;
        assert!(is_no_keychain(&SystemError::from_code(NO_KEYCHAIN)));
        assert!(!is_no_keychain(&SystemError::from_code(denied)));
        assert!(!is_no_keychain(&std::io::Error::other("something else")));
    }
}
