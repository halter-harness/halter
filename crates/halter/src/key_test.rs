//! The test of a pasted API key with its provider, before Halter stores it.

use std::time::Duration;

use halter_core::key_address::KeyAddress;
use halter_core::key_store::{KeyOwner, KeyStore};
use halter_models::{KeyVerdict, KnownProvider, check_key};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::pasted_key::PastedKey;

/// How long a provider gets to answer.
const WAIT: Duration = Duration::from_secs(15);

/// A provider that the user can give Halter a key for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyToAdd {
    pub(crate) provider: &'static KnownProvider,
    /// Whether Halter stores another key for it now, which a new one takes the place of.
    pub(crate) is_stored: bool,
}

/// A key that its provider is asked about. Dropping it stops the test, and nothing is stored.
pub(crate) struct KeyTest {
    of: KeyToAdd,
    key: PastedKey,
    test: JoinHandle<Result<KeyVerdict, String>>,
}

impl KeyTest {
    /// Asks the provider of `of` about `key` on `runtime`, with one free request.
    pub(crate) fn start(runtime: &Handle, of: KeyToAdd, key: PastedKey) -> KeyTest {
        let asked = key.clone();
        KeyTest::with(runtime, of, key, async move {
            let verdict = check_key(of.provider, asked.expose(), WAIT).await;
            verdict.map_err(|error| error.to_string())
        })
    }

    fn with(
        runtime: &Handle,
        of: KeyToAdd,
        key: PastedKey,
        test: impl Future<Output = Result<KeyVerdict, String>> + Send + 'static,
    ) -> KeyTest {
        KeyTest {
            of,
            key,
            test: runtime.spawn(test),
        }
    }

    /// A test that waits for its provider until it is dropped.
    #[cfg(test)]
    pub(crate) fn that_never_ends(runtime: &Handle) -> KeyTest {
        let of = KeyToAdd {
            provider: &halter_models::KNOWN_PROVIDERS[0],
            is_stored: false,
        };
        KeyTest::with(runtime, of, PastedKey::default(), std::future::pending())
    }

    /// The finished test of a new key that `provider` takes.
    #[cfg(test)]
    pub(crate) fn accepted(
        runtime: &tokio::runtime::Runtime,
        provider: &'static KnownProvider,
    ) -> KeyTest {
        let of = KeyToAdd {
            provider,
            is_stored: false,
        };
        let key = PastedKey::pasted("made-up-key");
        let taken = async { Ok(KeyVerdict::Accepted) };
        let test = KeyTest::with(runtime.handle(), of, key, taken);
        test.wait(runtime);
        test
    }

    /// Lets `runtime` go on with the test until it is done, which it does only while something of
    /// its own is waited for.
    #[cfg(test)]
    fn wait(&self, runtime: &tokio::runtime::Runtime) {
        runtime.block_on(async {
            while !self.is_done() {
                tokio::task::yield_now().await;
            }
        });
    }

    /// The provider the key is for.
    pub(crate) fn provider(&self) -> &'static KnownProvider {
        self.of.provider
    }

    pub(crate) fn is_done(&self) -> bool {
        self.test.is_finished()
    }

    /// Waits for the provider's answer, and puts a key that it takes in `store`. Fails with
    /// sentences for the user, and then nothing was stored. It waits on `runtime`, so it can't be
    /// called from there.
    pub(crate) fn finish(mut self, runtime: &Handle, store: &KeyStore) -> Result<(), String> {
        let KnownProvider {
            name,
            key_page,
            key_names,
            ..
        } = self.of.provider;
        let verdict = runtime
            .block_on(&mut self.test)
            .unwrap_or_else(|stopped| Err(stopped.to_string()));
        let why = match verdict {
            Ok(KeyVerdict::Accepted) => return self.store(store),
            Ok(KeyVerdict::Refused) => format!(
                "{name} rejected this key, so it was not saved. Check that you copied all of it."
            ),
            Ok(KeyVerdict::MayNotCallModels) => format!(
                "This key is not allowed to call models, so it was not saved. Allow it at \
                 {key_page}, or make another."
            ),
            // A key with few rights may call models and not list them, and another try changes
            // nothing.
            Ok(KeyVerdict::Unclear { status: 403 }) => format!(
                "{name} answered with status 403, so it was not saved: the key may lack a right \
                 that the test needs, such as listing models. Allow that at {key_page}, or put the \
                 key in {}.",
                key_names.first().unwrap_or(&"an environment variable")
            ),
            Ok(KeyVerdict::Unclear { status }) => format!(
                "{name} answered with status {status}, which says nothing about the key, so it was \
                 not saved. Try again in a moment."
            ),
            Ok(KeyVerdict::NoAnswer(failure)) => {
                format!("{name} could not be asked, so the key was not saved: {failure}.")
            }
            Err(why) => format!("The key could not be tested, so it was not saved: {why}."),
        };
        Err(why)
    }

    fn store(&self, store: &KeyStore) -> Result<(), String> {
        let stored = owner_of(self.of.provider)
            .ok_or_else(|| "its address can't be read".to_owned())
            .and_then(|owner| {
                let stored = if self.of.is_stored {
                    store.replace(&owner, self.key.expose())
                } else {
                    store.add(&owner, self.key.expose())
                };
                stored.map_err(|error| error.to_string())
            });
        stored.map_err(|why| {
            let name = self.of.provider.name;
            format!("{name} takes this key, but it was not saved: {why}.")
        })
    }
}

/// Whom a key for `provider` is stored for.
pub(crate) fn owner_of(provider: &KnownProvider) -> Option<KeyOwner> {
    KeyAddress::of(provider.base_url)
        .ok()
        .map(KeyOwner::Address)
}

impl Drop for KeyTest {
    fn drop(&mut self) {
        self.test.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use halter_core::model::ModelFailure;
    use halter_models::KNOWN_PROVIDERS;
    use tokio::runtime::{Builder, Runtime};
    use tokio::sync::oneshot;

    use super::*;

    /// A store in a folder of its own, removed when dropped.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Home {
            let name = format!("halter-key-test-{name}-{}", std::process::id());
            let home = std::env::temp_dir().join(name);
            // Left over only if an earlier run was killed; a missing folder is fine.
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(&home).unwrap();
            Home(home)
        }

        fn store(&self) -> KeyStore {
            KeyStore::in_a_file(&self.0)
        }

        fn key(&self) -> Option<String> {
            let key = self.store().key_of(&owner()).unwrap();
            key.map(|key| key.expose().to_owned())
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            // A folder that stays behind is in the system's own temporary folder.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn of(is_stored: bool) -> KeyToAdd {
        KeyToAdd {
            provider: &KNOWN_PROVIDERS[0],
            is_stored,
        }
    }

    fn owner() -> KeyOwner {
        owner_of(&KNOWN_PROVIDERS[0]).unwrap()
    }

    fn runtime() -> Runtime {
        Builder::new_current_thread().build().unwrap()
    }

    /// What becomes of the key `made-up-key` when the provider answers with `verdict`.
    fn finished(
        home: &Home,
        is_stored: bool,
        verdict: Result<KeyVerdict, String>,
    ) -> Result<(), String> {
        let runtime = runtime();
        let key = PastedKey::pasted("made-up-key");
        let test = KeyTest::with(runtime.handle(), of(is_stored), key, async { verdict });
        test.wait(&runtime);
        test.finish(runtime.handle(), &home.store())
    }

    #[test]
    fn a_key_that_the_provider_takes_is_stored_for_its_address() {
        let home = Home::new("accepted");
        assert_eq!(finished(&home, false, Ok(KeyVerdict::Accepted)), Ok(()));
        assert_eq!(home.key().as_deref(), Some("made-up-key"));
    }

    #[test]
    fn a_key_stored_before_is_replaced_only_when_the_user_saw_that_it_would_be() {
        let home = Home::new("replaced");
        home.store().add(&owner(), "older-key").unwrap();

        let kept = finished(&home, false, Ok(KeyVerdict::Accepted)).unwrap_err();
        assert!(kept.contains("another key is already stored"), "{kept}");
        assert_eq!(home.key().as_deref(), Some("older-key"));

        assert_eq!(finished(&home, true, Ok(KeyVerdict::Accepted)), Ok(()));
        assert_eq!(home.key().as_deref(), Some("made-up-key"));
    }

    #[test]
    fn a_key_without_a_yes_is_not_stored_and_the_reason_is_named() {
        let home = Home::new("refused");
        for (verdict, says) in [
            (Ok(KeyVerdict::Refused), "rejected this key"),
            (
                Ok(KeyVerdict::MayNotCallModels),
                "https://platform.claude.com/settings/keys",
            ),
            (Ok(KeyVerdict::Unclear { status: 503 }), "Try again"),
            (
                Ok(KeyVerdict::Unclear { status: 403 }),
                "put the key in ANTHROPIC_API_KEY",
            ),
            (
                Ok(KeyVerdict::NoAnswer(ModelFailure::Stalled)),
                "Anthropic could not be asked",
            ),
            (Err("no certificates".to_owned()), "no certificates"),
        ] {
            let why = finished(&home, false, verdict).unwrap_err();
            assert!(why.contains(says), "{why}");
            assert!(why.contains("not saved"), "{why}");
            assert!(!why.contains("made-up-key"), "{why}");
        }
        assert_eq!(home.key(), None);
    }

    #[test]
    fn a_test_that_is_dropped_stops() {
        let runtime = runtime();
        let (held, stopped) = oneshot::channel::<()>();
        let key = PastedKey::pasted("made-up-key");
        let test = KeyTest::with(runtime.handle(), of(false), key, async move {
            // Ends when the test is stopped, since it never gets a value.
            let _held = held;
            std::future::pending().await
        });
        assert!(!test.is_done());
        assert_eq!(test.provider(), &KNOWN_PROVIDERS[0]);
        drop(test);
        assert!(runtime.block_on(stopped).is_err());
    }
}
