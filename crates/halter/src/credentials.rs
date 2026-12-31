//! The values of the credentials that MCP servers and the web search get: the ones in the
//! environment, else the ones the user stored.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::sync::{Arc, OnceLock};

use halter_core::key_store::{KeyStore, StoredKey};
use halter_core::sandbox_setting::SandboxSetting;

use crate::stored_keys::stored_keys;

/// The credentials of one session's servers and web search.
///
/// What is stored is read once, at the first look for a credential that is not set. Every clone
/// shares what was read, so the values that a session hides in what it shows are the ones its
/// servers get, whatever is stored later. It also has macOS ask about the store once at most.
/// That look can block for as long as the user needs to answer macOS.
#[derive(Debug, Clone, Default)]
pub(crate) struct Credentials {
    store: Option<KeyStore>,
    stored: Arc<OnceLock<Result<BTreeMap<String, StoredKey>, String>>>,
}

impl Credentials {
    /// The ones of a session that is made now, with nothing read yet. Only sessions in Halter's own
    /// sandbox have servers or a web search, and their commands can't read the store.
    pub(crate) fn of_this_user() -> Credentials {
        Credentials::with_store(stored_keys(SandboxSetting::Os))
    }

    pub(crate) fn with_store(store: Option<KeyStore>) -> Credentials {
        Credentials {
            store,
            stored: Arc::default(),
        }
    }

    /// Where credentials are stored, or none where Halter has no home folder.
    pub(crate) fn store(&self) -> Option<&KeyStore> {
        self.store.as_ref()
    }

    /// The value of the credential `name`, or none when it is neither set nor stored. A variable
    /// that is set comes first, and an empty one counts as unset. Fails with the reason when the
    /// store can't be read.
    pub(crate) fn value(&self, name: &str) -> Result<Option<OsString>, String> {
        let set = std::env::var_os(name).filter(|value| !value.is_empty());
        let (None, Some(store)) = (&set, &self.store) else {
            return Ok(set);
        };
        let read = || store.named_keys().map_err(|error| error.to_string());
        match self.stored.get_or_init(read) {
            Ok(stored) => Ok(stored.get(name).map(|key| key.expose().into())),
            Err(why) => Err(why.clone()),
        }
    }

    /// Halter's own environment, in which each of the credentials `names` has its value. One that
    /// has none, or can't be read, is left out. No server that needs it starts then.
    pub(crate) fn environment(&self, names: &[String]) -> Vec<(OsString, OsString)> {
        let mut environment: Vec<_> = std::env::vars_os().collect();
        for name in names {
            if let Ok(Some(value)) = self.value(name) {
                environment.retain(|(set, _)| set != name.as_str());
                environment.push((name.into(), value));
            }
        }
        environment
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::key_store::KeyOwner;

    use super::*;

    /// A name that no test run has set.
    pub(crate) const NEVER_SET: &str = "HALTER_TEST_CREDENTIAL_THAT_IS_NEVER_SET";

    /// Runs `check` with a store of its own in which `NEVER_SET` and `PATH`, which every test run
    /// has set, have the value `stored`.
    pub(crate) fn with_stored(
        test: &str,
        stored: &str,
        check: impl FnOnce(&Credentials, &KeyStore),
    ) {
        let home = std::env::temp_dir().join(format!("halter-{test}-{}", std::process::id()));
        let store = KeyStore::in_a_file(&home);
        for name in [NEVER_SET, "PATH"] {
            store.replace(&owner(name), stored).unwrap();
        }
        check(&Credentials::with_store(Some(store.clone())), &store);
        std::fs::remove_dir_all(home).unwrap();
    }

    fn owner(name: &str) -> KeyOwner {
        KeyOwner::Name(name.to_owned())
    }

    #[test]
    fn a_variable_that_is_set_comes_before_what_is_stored() {
        let none = Credentials::default();
        with_stored("credential", "made-up-credential", |credentials, _| {
            let path = std::env::var_os("PATH");
            assert_eq!(credentials.value("PATH").unwrap(), path);
            assert_eq!(none.value("PATH").unwrap(), path);
            let stored = Some("made-up-credential".into());
            assert_eq!(credentials.value(NEVER_SET).unwrap(), stored);
            assert_eq!(none.value(NEVER_SET).unwrap(), None);
            let other = "HALTER_TEST_NOT_STORED_EITHER";
            assert_eq!(credentials.value(other).unwrap(), None);

            let names = [NEVER_SET, "PATH", other].map(str::to_owned);
            let mut expected: Vec<_> = std::env::vars_os().collect();
            expected.push((NEVER_SET.into(), "made-up-credential".into()));
            let mut environment = credentials.environment(&names);
            expected.sort();
            environment.sort();
            assert_eq!(environment, expected);
        });
    }

    #[test]
    fn a_session_goes_on_with_the_value_that_was_stored_as_it_began() {
        with_stored("rotated", "made-up-before", |credentials, store| {
            let servers = credentials.clone();
            let before = Some("made-up-before".into());
            assert_eq!(credentials.value(NEVER_SET).unwrap(), before);
            store.replace(&owner(NEVER_SET), "made-up-after").unwrap();
            assert_eq!(servers.value(NEVER_SET).unwrap(), before);
        });
    }
}
