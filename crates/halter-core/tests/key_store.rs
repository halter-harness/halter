//! Stores made-up keys and reads them back.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::key_address::KeyAddress;
use halter_core::key_store::{KeyOwner, KeyStore, KeyStoreError, key_file};

const KEY: &str = "example-key-not-real";
const OTHER_KEY: &str = "another-key-not-real";

/// A scratch folder with a place for a home folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-key-store-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    fn home(&self) -> PathBuf {
        self.0.join("user/.halter")
    }

    fn store(&self) -> KeyStore {
        KeyStore::in_a_file(&self.home())
    }

    /// Puts `text` where the key file is, for the user alone.
    fn write_key_file(&self, text: &str) {
        let file = key_file(&self.home());
        fs::create_dir_all(self.home()).unwrap();
        fs::write(&file, text).unwrap();
        fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder harms nothing.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn at(url: &str) -> KeyOwner {
    KeyOwner::Address(KeyAddress::of(url).unwrap())
}

fn stored(store: &KeyStore, owner: &KeyOwner) -> Option<String> {
    let key = store.key_of(owner).unwrap();
    key.map(|key| key.expose().to_owned())
}

#[test]
fn a_key_goes_only_to_the_exact_address_it_was_stored_for() {
    let scratch = Scratch::new();
    let store = scratch.store();
    store.add(&at("https://api.example.com/v1"), KEY).unwrap();

    for same in [
        "https://api.example.com",
        "https://api.example.com:443/other/path",
        "https://API.Example.COM/v1",
    ] {
        assert_eq!(stored(&store, &at(same)).as_deref(), Some(KEY), "{same}");
    }
    for other in [
        "http://api.example.com/v1",
        "https://api.example.com:8443/v1",
        "https://api.example.com.evil.example/v1",
        "https://api.example.com./v1",
        "https://example.com/v1",
        "https://evil.example/https://api.example.com",
    ] {
        assert_eq!(stored(&store, &at(other)), None, "{other}");
    }
    let name = KeyOwner::Name("https://api.example.com:443".to_owned());
    assert_eq!(stored(&store, &name), None);
}

#[test]
fn a_text_that_names_no_server_is_no_address() {
    for text in ["", "api.example.com", "ftp://api.example.com", "file:///x"] {
        assert!(KeyAddress::of(text).is_err(), "{text}");
    }
}

#[test]
fn another_key_is_replaced_only_when_asked_to() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let owner = KeyOwner::Name("EXAMPLE_TOKEN".to_owned());
    store.add(&owner, KEY).unwrap();

    store.add(&owner, KEY).unwrap();
    let refused = store.add(&owner, OTHER_KEY).unwrap_err();
    assert!(
        matches!(&refused, KeyStoreError::OtherKeyStored(of) if *of == owner),
        "{refused:?}"
    );
    assert_eq!(stored(&store, &owner).as_deref(), Some(KEY));

    store.replace(&owner, OTHER_KEY).unwrap();
    assert_eq!(stored(&store, &owner).as_deref(), Some(OTHER_KEY));
}

#[test]
fn keys_of_different_owners_are_kept_side_by_side() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let (server, name) = (
        at("https://api.example.com"),
        KeyOwner::Name("EXAMPLE_TOKEN".to_owned()),
    );
    store.add(&server, KEY).unwrap();
    store.add(&name, OTHER_KEY).unwrap();

    assert_eq!(stored(&store, &server).as_deref(), Some(KEY));
    assert_eq!(stored(&store, &name).as_deref(), Some(OTHER_KEY));
}

#[test]
fn only_the_user_can_open_what_is_stored() {
    let scratch = Scratch::new();
    scratch.store().add(&at("https://a.example"), KEY).unwrap();

    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(scratch.home()), 0o700);
    assert_eq!(mode(key_file(&scratch.home())), 0o600);
}

#[test]
fn a_key_file_that_others_can_open_is_not_used() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let owner = at("https://a.example");
    store.add(&owner, KEY).unwrap();

    for mode in [0o640, 0o604, 0o620, 0o601] {
        let file = key_file(&scratch.home());
        fs::set_permissions(&file, Permissions::from_mode(mode)).unwrap();
        let refused = store.key_of(&owner).unwrap_err();
        assert!(
            matches!(&refused, KeyStoreError::OpenToOthers(path) if *path == file),
            "{mode:o}: {refused:?}"
        );
        assert!(store.replace(&owner, OTHER_KEY).is_err(), "{mode:o}");
    }
}

#[test]
fn a_damaged_or_newer_file_is_refused_whole_and_never_quoted() {
    for text in [
        String::new(),
        format!("{{\"version\":1,\"addresses\":{{\"https://a.example:443\":\"{KEY}"),
        format!("{{\"version\":1,\"addresses\":\"{KEY}\",\"names\":{{}}}}"),
        "{\"version\":2,\"addresses\":{},\"names\":{}}".to_owned(),
        "{\"version\":1,\"addresses\":{},\"names\":{},\"more\":{}}".to_owned(),
    ] {
        let scratch = Scratch::new();
        let store = scratch.store();
        scratch.write_key_file(&text);

        let owner = at("https://a.example");
        let read = store.key_of(&owner).unwrap_err();
        let added = store.add(&owner, OTHER_KEY).unwrap_err();
        for refused in [read, added] {
            assert!(matches!(refused, KeyStoreError::NotValid(_)), "{refused:?}");
            assert!(!format!("{refused} {refused:?}").contains(KEY));
        }
        let kept = fs::read_to_string(key_file(&scratch.home())).unwrap();
        assert_eq!(kept, text);
    }
}

#[test]
fn a_change_is_refused_while_another_halter_makes_one() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let owner = at("https://a.example");
    store.add(&owner, KEY).unwrap();

    let lock = fs::File::open(scratch.home().join("keys.lock")).unwrap();
    lock.lock().unwrap();
    let refused = store.replace(&owner, OTHER_KEY).unwrap_err();
    assert!(matches!(refused, KeyStoreError::InUse), "{refused:?}");
    assert_eq!(stored(&store, &owner).as_deref(), Some(KEY));
    lock.unlock().unwrap();

    store.replace(&owner, OTHER_KEY).unwrap();
    assert_eq!(stored(&store, &owner).as_deref(), Some(OTHER_KEY));
}

#[test]
fn a_write_that_fails_leaves_the_old_keys() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let owner = at("https://a.example");
    store.add(&owner, KEY).unwrap();
    // A folder in the place of the new file stops the write on every system, for root too.
    fs::create_dir(scratch.home().join("keys.json.new")).unwrap();

    let failed = store.replace(&owner, OTHER_KEY).unwrap_err();

    assert!(
        matches!(failed, KeyStoreError::NotWritten { .. }),
        "{failed:?}"
    );
    assert_eq!(stored(&store, &owner).as_deref(), Some(KEY));
}

#[test]
fn a_store_nobody_used_holds_nothing_and_makes_nothing() {
    let scratch = Scratch::new();
    assert_eq!(stored(&scratch.store(), &at("https://a.example")), None);
    assert!(!scratch.home().exists());
}

#[test]
fn debug_output_does_not_show_the_key() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let owner = at("https://a.example");
    store.add(&owner, KEY).unwrap();
    let shown = format!("{store:?} {:?}", store.key_of(&owner));
    assert!(shown.contains("hidden"), "{shown}");
    assert!(!shown.contains(KEY), "{shown}");
}

/// The user's login Keychain holds a made-up entry for a moment here, named after the scratch
/// folder.
#[cfg(target_os = "macos")]
#[test]
fn on_a_mac_the_keys_are_one_entry_of_the_keychain_and_no_file() {
    use std::process::Command;

    struct Entry(String);
    impl Entry {
        fn security(&self, action: &str) -> std::process::Output {
            Command::new("/usr/bin/security")
                .args([action, "-s", "Halter API keys", "-a", &self.0])
                .output()
                .unwrap()
        }
    }
    impl Drop for Entry {
        fn drop(&mut self) {
            self.security("delete-generic-password");
        }
    }

    let scratch = Scratch::new();
    let entry = Entry(scratch.home().display().to_string());
    let store = KeyStore::of_this_system(&scratch.home());
    let (server, name) = (
        at("https://api.example.com"),
        KeyOwner::Name("EXAMPLE_TOKEN".to_owned()),
    );
    assert_eq!(stored(&store, &server), None);

    store.add(&server, KEY).unwrap();
    store.add(&name, OTHER_KEY).unwrap();
    store.replace(&server, "a-third-key-not-real").unwrap();

    assert!(entry.security("find-generic-password").status.success());
    assert_eq!(
        stored(&store, &server).as_deref(),
        Some("a-third-key-not-real")
    );
    assert_eq!(stored(&store, &name).as_deref(), Some(OTHER_KEY));
    assert!(!key_file(&scratch.home()).exists());
}
