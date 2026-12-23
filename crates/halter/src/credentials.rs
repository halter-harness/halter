//! The values of the credentials that MCP servers and the web search get: the ones in the
//! environment, else the ones the user stored.

use std::ffi::OsString;

use halter_core::key_store::{KeyOwner, KeyStore, KeyStoreError};
use halter_core::sandbox_setting::SandboxSetting;

use crate::stored_keys::stored_keys;

/// The value of the credential `name`, or none when it is neither set nor stored. A variable that is
/// set comes first, and an empty one counts as unset.
///
/// Reading what is `stored` blocks, and fails when the store can't be used.
pub(crate) fn credential(
    name: &str,
    stored: Option<&KeyStore>,
) -> Result<Option<OsString>, KeyStoreError> {
    let set = std::env::var_os(name).filter(|value| !value.is_empty());
    let (None, Some(stored)) = (&set, stored) else {
        return Ok(set);
    };
    let key = stored.key_of(&KeyOwner::Name(name.to_owned()))?;
    Ok(key.map(|key| key.expose().into()))
}

/// The store for the credentials of servers and of the web search. Only sessions in Halter's own
/// sandbox have either, and their commands can't read it.
pub(crate) fn stored_credentials() -> Option<KeyStore> {
    stored_keys(SandboxSetting::Os)
}

/// Halter's own environment, in which each of the credentials `names` has its value. One that can't
/// be read is left out, and whoever needs it says so.
pub(crate) fn environment_with(
    names: &[String],
    stored: Option<&KeyStore>,
) -> Vec<(OsString, OsString)> {
    let mut environment: Vec<_> = std::env::vars_os().collect();
    for name in names {
        if let Ok(Some(value)) = credential(name, stored) {
            environment.retain(|(set, _)| set != name.as_str());
            environment.push((name.into(), value));
        }
    }
    environment
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A name that no test run has set.
    pub(crate) const NEVER_SET: &str = "HALTER_TEST_CREDENTIAL_THAT_IS_NEVER_SET";

    /// Runs `check` on a store of its own in which `NEVER_SET` and `PATH`, which every test run has
    /// set, have the value `stored`.
    pub(crate) fn with_stored(test: &str, stored: &str, check: impl FnOnce(&KeyStore)) {
        let home = std::env::temp_dir().join(format!("halter-{test}-{}", std::process::id()));
        let store = KeyStore::in_a_file(&home);
        for name in [NEVER_SET, "PATH"] {
            let owner = KeyOwner::Name(name.to_owned());
            store.replace(&owner, stored).unwrap();
        }
        check(&store);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_variable_that_is_set_comes_before_what_is_stored() {
        with_stored("credential", "made-up-credential", |store| {
            let path = std::env::var_os("PATH");
            assert_eq!(credential("PATH", Some(store)).unwrap(), path);
            assert_eq!(credential("PATH", None).unwrap(), path);
            let stored = Some("made-up-credential".into());
            assert_eq!(credential(NEVER_SET, Some(store)).unwrap(), stored);
            assert_eq!(credential(NEVER_SET, None).unwrap(), None);
            let other = "HALTER_TEST_NOT_STORED_EITHER";
            assert_eq!(credential(other, Some(store)).unwrap(), None);

            let names = [NEVER_SET, "PATH", other].map(str::to_owned);
            let mut expected: Vec<_> = std::env::vars_os().collect();
            expected.push((NEVER_SET.into(), "made-up-credential".into()));
            let mut environment = environment_with(&names, Some(store));
            expected.sort();
            environment.sort();
            assert_eq!(environment, expected);
        });
    }
}
