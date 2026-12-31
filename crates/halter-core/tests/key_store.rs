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
use halter_core::key_store::{KeyOwner, KeyStore, KeyStoreError, places_with_keys};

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

    fn key_file(&self) -> PathBuf {
        self.home().join("keys.json")
    }

    fn store(&self) -> KeyStore {
        KeyStore::in_a_file(&self.home())
    }

    /// Puts `text` where the key file is, for the user alone.
    fn write_key_file(&self, text: &str) {
        let file = self.key_file();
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
fn the_keys_stored_under_a_name_come_all_at_once_and_no_others() {
    let scratch = Scratch::new();
    let store = scratch.store();
    assert!(store.named_keys().unwrap().is_empty());
    let named = |name: &str| KeyOwner::Name(name.to_owned());
    store.replace(&named("A_TOKEN"), KEY).unwrap();
    store.replace(&named("B_TOKEN"), OTHER_KEY).unwrap();
    store.replace(&at("https://api.example/v1"), KEY).unwrap();

    let keys = store.named_keys().unwrap();

    let keys: Vec<_> = keys
        .iter()
        .map(|(name, key)| (name.as_str(), key.expose()))
        .collect();
    assert_eq!(keys, [("A_TOKEN", KEY), ("B_TOKEN", OTHER_KEY)]);
}

#[test]
fn github_sign_in_is_neither_a_named_key_nor_an_endpoint_key() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let mcp = at("https://api.githubcopilot.com/mcp/");
    let named = KeyOwner::Name("GITHUB_TOKEN".to_owned());
    store.add(&KeyOwner::GitHub, KEY).unwrap();
    store.add(&mcp, OTHER_KEY).unwrap();

    assert_eq!(stored(&store, &KeyOwner::GitHub).as_deref(), Some(KEY));
    assert_eq!(stored(&store, &mcp).as_deref(), Some(OTHER_KEY));
    assert_eq!(stored(&store, &named), None);
    assert!(store.named_keys().unwrap().is_empty());
}

#[test]
fn a_late_github_refresh_cannot_restore_a_forgotten_sign_in() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let owner = KeyOwner::GitHub;
    store.replace_if(&owner, None, Some(KEY)).unwrap();
    let before = store.key_of(&owner).unwrap().unwrap();
    store.replace_if(&owner, Some(&before), None).unwrap();

    let late = store.replace_if(&owner, Some(&before), Some(OTHER_KEY));
    assert!(matches!(
        late,
        Err(KeyStoreError::Changed(KeyOwner::GitHub))
    ));
    assert_eq!(stored(&store, &owner), None);

    store.replace_if(&owner, None, Some(OTHER_KEY)).unwrap();
    assert!(matches!(
        store.replace_if(&owner, Some(&before), None),
        Err(KeyStoreError::Changed(KeyOwner::GitHub))
    ));
    assert_eq!(stored(&store, &owner).as_deref(), Some(OTHER_KEY));
}

#[test]
fn the_owners_with_a_key_are_told_from_those_without_one() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let [with, without] = ["https://api.example.com/v1", "https://other.example/v1"].map(at);
    let both = || vec![without.clone(), with.clone()];
    assert_eq!(store.with_a_key(both()).unwrap(), []);
    store.add(&with, KEY).unwrap();
    assert_eq!(store.with_a_key(both()).unwrap(), [with]);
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
    assert_eq!(
        refused.to_string(),
        "another key is already stored for EXAMPLE_TOKEN"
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
    assert_eq!(mode(scratch.key_file()), 0o600);
}

#[test]
fn a_key_file_that_others_can_open_is_not_used() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let owner = at("https://a.example");
    store.add(&owner, KEY).unwrap();

    for mode in [0o640, 0o604, 0o620, 0o601] {
        let file = scratch.key_file();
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
        "{\"version\":99,\"addresses\":{},\"names\":{}}".to_owned(),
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
            let file = scratch.key_file().display().to_string();
            assert!(refused.to_string().contains(&file), "{refused}");
            assert!(!format!("{refused} {refused:?}").contains(KEY));
        }
        let kept = fs::read_to_string(scratch.key_file()).unwrap();
        assert_eq!(kept, text);
    }
}

/// Reading can take as long as the user needs to answer macOS, and nobody else can store a key
/// while the lock is held.
#[test]
fn a_change_reads_the_store_before_it_takes_the_lock() {
    let scratch = Scratch::new();
    let store = scratch.store();
    scratch.write_key_file("no keys");
    let lock = fs::File::create(scratch.home().join("keys.lock")).unwrap();
    lock.lock().unwrap();

    let address = KeyAddress::of("https://a.example").unwrap();
    let owner = KeyOwner::Address(address.clone());
    let ended = [
        store.add(&owner, KEY),
        store.replace(&owner, KEY),
        store.add_named(&address, "work", KEY),
        store.rename_key(&address, "work", "home"),
        store.remove_key(&address, "work"),
    ];
    for refused in ended {
        assert!(
            matches!(refused, Err(KeyStoreError::NotValid(_))),
            "{refused:?}"
        );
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

#[test]
fn a_key_file_that_is_a_link_is_not_used() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let owner = at("https://a.example");
    store.add(&owner, KEY).unwrap();
    let elsewhere = scratch.0.join("elsewhere.json");
    fs::rename(scratch.key_file(), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, scratch.key_file()).unwrap();

    for refused in [
        store.key_of(&owner).unwrap_err(),
        store.replace(&owner, OTHER_KEY).unwrap_err(),
    ] {
        assert!(
            matches!(&refused, KeyStoreError::IsALink(path) if *path == scratch.key_file()),
            "{refused:?}"
        );
    }
    assert!(fs::read_to_string(elsewhere).unwrap().contains(KEY));
}

#[test]
fn a_file_left_by_a_kill_never_lends_its_rights_to_the_new_one() {
    let scratch = Scratch::new();
    let left = scratch.home().join("keys.json.new");
    fs::create_dir_all(scratch.home()).unwrap();
    fs::write(&left, "{}").unwrap();
    fs::set_permissions(&left, Permissions::from_mode(0o644)).unwrap();

    let owner = at("https://a.example");
    scratch.store().add(&owner, KEY).unwrap();

    let mode = fs::metadata(scratch.key_file())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(stored(&scratch.store(), &owner).as_deref(), Some(KEY));
    assert!(!left.exists());
}

#[test]
fn each_file_that_holds_keys_is_named_the_one_a_kill_left_too() {
    let scratch = Scratch::new();
    assert_eq!(places_with_keys(&scratch.home()), Vec::<String>::new());

    let left = scratch.home().join("keys.json.new");
    fs::create_dir_all(scratch.home()).unwrap();
    fs::write(&left, "{}").unwrap();
    assert_eq!(
        places_with_keys(&scratch.home()),
        [left.display().to_string()]
    );

    fs::write(scratch.key_file(), "{}").unwrap();
    assert_eq!(
        places_with_keys(&scratch.home()),
        [
            scratch.key_file().display().to_string(),
            left.display().to_string()
        ]
    );
}

#[test]
fn a_file_that_cant_be_looked_at_is_never_taken_for_none() {
    let scratch = Scratch::new();
    // A path that goes through a file can't be looked at, whoever asks.
    let not_a_folder = scratch.0.join("file");
    fs::write(&not_a_folder, "").unwrap();
    let home = not_a_folder.join(".halter");
    assert_eq!(places_with_keys(&home).len(), 2);
    let refused = KeyStore::in_a_file(&home)
        .key_of(&at("https://a.example"))
        .unwrap_err();
    assert!(
        matches!(refused, KeyStoreError::Unreadable { .. }),
        "{refused:?}"
    );
}

/// A made-up entry of the user's login Keychain, named after a scratch folder and removed when
/// dropped.
#[cfg(target_os = "macos")]
struct KeychainEntry(String);

#[cfg(target_os = "macos")]
impl KeychainEntry {
    fn of(scratch: &Scratch) -> KeychainEntry {
        KeychainEntry(scratch.home().display().to_string())
    }

    fn security(&self, action: &str) -> std::process::Output {
        std::process::Command::new("/usr/bin/security")
            .args([action, "-s", "Halter API keys", "-a", &self.0])
            .output()
            .unwrap()
    }
}

#[cfg(target_os = "macos")]
impl Drop for KeychainEntry {
    fn drop(&mut self) {
        self.security("delete-generic-password");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn on_a_mac_the_keys_are_one_entry_of_the_keychain_and_no_file() {
    let scratch = Scratch::new();
    let entry = KeychainEntry::of(&scratch);
    let store = KeyStore::of_this_system(&scratch.home());
    let (server, name) = (
        at("https://api.example.com"),
        KeyOwner::Name("EXAMPLE_TOKEN".to_owned()),
    );
    assert_eq!(stored(&store, &server), None);
    assert_eq!(places_with_keys(&scratch.home()), Vec::<String>::new());

    store.add(&server, KEY).unwrap();
    store.add(&name, OTHER_KEY).unwrap();
    store.replace(&server, "a-third-key-not-real").unwrap();

    assert!(entry.security("find-generic-password").status.success());
    assert_eq!(
        stored(&store, &server).as_deref(),
        Some("a-third-key-not-real")
    );
    assert_eq!(stored(&store, &name).as_deref(), Some(OTHER_KEY));
    assert_eq!(places_with_keys(&scratch.home()), ["the macOS Keychain"]);
}

/// Names the home folder to look at in the copy of this program that the test below starts.
#[cfg(target_os = "macos")]
const HOME_OF_ANOTHER_BUILD: &str = "HALTER_TEST_HOME_OF_ANOTHER_BUILD";

/// A copy of this program with another signature is another build to macOS, as an updated Halter is.
#[cfg(target_os = "macos")]
#[test]
fn on_a_mac_another_build_lists_the_names_without_a_question() {
    use security_framework::os::macos::keychain::SecKeychain;
    use std::process::Command;

    let server = KeyAddress::of("https://api.example.com").unwrap();
    let names = [(
        server.clone(),
        vec!["default".to_owned(), "work".to_owned()],
    )];
    if let Some(home) = std::env::var_os(HOME_OF_ANOTHER_BUILD) {
        // macOS then refuses where it would ask.
        let _no_questions = SecKeychain::disable_user_interaction().unwrap();
        let store = KeyStore::of_this_system(&PathBuf::from(home));
        assert_eq!(store.accounts().unwrap(), names);
        assert_eq!(stored(&store, &at("https://other.example.com")), None);
        let refused = store.key_of(&KeyOwner::Address(server)).unwrap_err();
        assert!(
            matches!(refused, KeyStoreError::Unreadable { .. }),
            "{refused:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let _entry = KeychainEntry::of(&scratch);
    let store = KeyStore::of_this_system(&scratch.home());
    store.add(&KeyOwner::Address(server.clone()), KEY).unwrap();
    store.add_named(&server, "work", OTHER_KEY).unwrap();

    let other_build = scratch.0.join("another-build");
    fs::copy(std::env::current_exe().unwrap(), &other_build).unwrap();
    let signed = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-", "--identifier", "another-build"])
        .arg(&other_build)
        .output()
        .unwrap();
    assert!(signed.status.success(), "{signed:?}");
    let looked = Command::new(&other_build)
        .args([
            "--exact",
            "on_a_mac_another_build_lists_the_names_without_a_question",
        ])
        .env(HOME_OF_ANOTHER_BUILD, scratch.home())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&looked.stdout);
    assert!(
        looked.status.success() && said.contains("1 passed"),
        "{looked:?}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn on_a_mac_names_copied_from_an_older_entry_are_not_used() {
    let scratch = Scratch::new();
    let entry = KeychainEntry::of(&scratch);
    let store = KeyStore::of_this_system(&scratch.home());
    let server = KeyAddress::of("https://api.example.com").unwrap();
    store.add(&KeyOwner::Address(server.clone()), KEY).unwrap();
    let copy = scratch.home().join("key-names.json");
    let good = fs::read_to_string(&copy).unwrap();
    assert!(!good.contains(KEY));
    // The copy has the entry's own date, which another tool shows as 14 digits.
    let kept: serde_json::Value = serde_json::from_str(&good).unwrap();
    let date = kept["entry_changed"].as_str().unwrap().chars();
    let date: String = date.filter(char::is_ascii_digit).take(14).collect();
    let shown = entry.security("find-generic-password").stdout;
    let shown = String::from_utf8_lossy(&shown);
    let changed = shown.lines().find(|line| line.contains("mdat")).unwrap();
    assert!(date.len() == 14 && changed.contains(&date), "{changed}");

    let older = r#"{"entry_changed":"2001-01-01 00:00:00 +0000","addresses":{}}"#;
    fs::write(&copy, older).unwrap();
    let owner = KeyOwner::Address(server.clone());
    assert_eq!(stored(&store, &owner).as_deref(), Some(KEY));
    assert_eq!(
        store.accounts().unwrap(),
        [(server, vec!["default".to_owned()])]
    );
    assert_eq!(fs::read_to_string(&copy).unwrap(), good);
}

/// The names of the keys that `store` lists for `address`.
fn names_at(store: &KeyStore, address: &KeyAddress) -> Vec<String> {
    let accounts = store.accounts().unwrap();
    let here = accounts.into_iter().find(|(at, _)| at == address);
    here.map_or_else(Vec::new, |(_, names)| names)
}

#[test]
fn a_version_1_store_is_read_and_the_default_key_is_found() {
    let scratch = Scratch::new();
    let address = "https://api.example.com:443";
    scratch.write_key_file(&format!(
        "{{\"version\":1,\"addresses\":{{\"{address}\":\"{KEY}\"}},\"names\":{{}}}}"
    ));
    let store = scratch.store();

    assert_eq!(
        stored(&store, &at("https://api.example.com")).as_deref(),
        Some(KEY)
    );
    let on_disk = fs::read_to_string(scratch.key_file()).unwrap();
    assert!(on_disk.contains("\"version\":1"), "{on_disk}");
    store
        .add_named(
            &KeyAddress::of("https://api.example.com").unwrap(),
            "work",
            OTHER_KEY,
        )
        .unwrap();
    let on_disk = fs::read_to_string(scratch.key_file()).unwrap();
    assert!(on_disk.contains("\"version\":1"), "{on_disk}");
}

#[test]
fn a_version_2_store_with_named_keys_is_read() {
    let scratch = Scratch::new();
    scratch.write_key_file(
        "{\"version\":2,\"addresses\":{\"https://a.example:443\":{\"default\":\"dk\",\"work\":\"wk\"}},\"names\":{}}",
    );
    let store = scratch.store();
    let addr = KeyAddress::of("https://a.example").unwrap();

    assert_eq!(
        stored(&store, &KeyOwner::Address(addr.clone())).as_deref(),
        Some("dk")
    );
    assert_eq!(
        store
            .key_named(&addr, "default")
            .unwrap()
            .map(|k| k.expose().to_owned())
            .as_deref(),
        Some("dk")
    );
    assert_eq!(
        store
            .key_named(&addr, "work")
            .unwrap()
            .map(|k| k.expose().to_owned())
            .as_deref(),
        Some("wk")
    );
    assert_eq!(store.key_named(&addr, "personal").unwrap(), None);
    store
        .add_named(&addr, "personal", "made-up-personal-key")
        .unwrap();
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(scratch.key_file()).unwrap()).unwrap();
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["addresses"]["https://a.example:443"], "dk");
    assert_eq!(
        store.key_named(&addr, "work").unwrap().unwrap().expose(),
        "wk"
    );
}

#[test]
fn a_legacy_reader_can_change_the_store_without_losing_named_keys() {
    #[derive(serde::Deserialize, serde::Serialize)]
    #[serde(deny_unknown_fields)]
    struct LegacyKeys {
        version: u32,
        addresses: std::collections::BTreeMap<String, String>,
        names: std::collections::BTreeMap<String, String>,
    }

    let scratch = Scratch::new();
    let store = scratch.store();
    let addr = KeyAddress::of("https://a.example").unwrap();

    store.add(&KeyOwner::Address(addr.clone()), KEY).unwrap();
    let on_disk = fs::read_to_string(scratch.key_file()).unwrap();
    assert!(on_disk.contains("\"version\":1"), "{on_disk}");

    store.add_named(&addr, "work", OTHER_KEY).unwrap();
    store
        .add_named(&addr, "personal", "made-up-personal-key")
        .unwrap();
    let mut old: LegacyKeys =
        serde_json::from_slice(&fs::read(scratch.key_file()).unwrap()).unwrap();
    assert_eq!(old.version, 1);
    assert_eq!(
        old.addresses
            .get("https://a.example:443")
            .map(String::as_str),
        Some(KEY)
    );
    old.names
        .insert("MCP_TOKEN".to_owned(), "made-up-mcp-token".to_owned());
    scratch.write_key_file(&serde_json::to_string(&old).unwrap());
    assert_eq!(names_at(&store, &addr), ["default", "personal", "work"]);
    assert_eq!(
        store.key_named(&addr, "work").unwrap().unwrap().expose(),
        OTHER_KEY
    );
    assert_eq!(store.named_keys().unwrap().len(), 1);
    store.remove_key(&addr, "work").unwrap();
    assert!(matches!(
        store.add_named(&addr, "work", KEY),
        Err(KeyStoreError::RetiredAccount)
    ));
    assert_eq!(names_at(&store, &addr), ["default", "personal"]);
}

#[test]
fn accounts_list_every_name_for_an_address() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let addr = KeyAddress::of("https://a.example").unwrap();

    assert_eq!(names_at(&store, &addr), Vec::<String>::new());
    store.add(&KeyOwner::Address(addr.clone()), KEY).unwrap();
    assert_eq!(names_at(&store, &addr), ["default"]);
    store.add_named(&addr, "work", OTHER_KEY).unwrap();
    let mut names = names_at(&store, &addr);
    names.sort();
    assert_eq!(names, ["default", "work"]);
}

#[test]
fn a_named_key_can_be_renamed_and_removed() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let addr = KeyAddress::of("https://a.example").unwrap();

    store.add_named(&addr, "work", KEY).unwrap();
    store.rename_key(&addr, "work", "personal").unwrap();
    assert_eq!(store.key_named(&addr, "work").unwrap(), None);
    assert_eq!(
        store
            .key_named(&addr, "personal")
            .unwrap()
            .map(|k| k.expose().to_owned())
            .as_deref(),
        Some(KEY)
    );

    store.remove_key(&addr, "personal").unwrap();
    assert_eq!(store.key_named(&addr, "personal").unwrap(), None);
    assert_eq!(names_at(&store, &addr), Vec::<String>::new());
}

#[test]
fn renaming_to_an_existing_name_is_refused() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let addr = KeyAddress::of("https://a.example").unwrap();

    store.add_named(&addr, "work", KEY).unwrap();
    store.add_named(&addr, "personal", OTHER_KEY).unwrap();
    let refused = store.rename_key(&addr, "work", "personal").unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("another key is already stored")
    );
}

#[test]
fn add_named_refuses_a_different_key_for_the_same_name() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let addr = KeyAddress::of("https://a.example").unwrap();

    store.add_named(&addr, "work", KEY).unwrap();
    store.add_named(&addr, "work", KEY).unwrap();
    let refused = store.add_named(&addr, "work", OTHER_KEY).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("another key is already stored")
    );
}

#[test]
fn a_key_name_may_have_letters_digits_hyphens_and_underscores() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let addr = KeyAddress::of("https://a.example").unwrap();
    let longest = "a".repeat(40);

    for name in ["my_key", "Team-2", &longest] {
        store.add_named(&addr, name, KEY).unwrap();
        assert!(store.key_named(&addr, name).unwrap().is_some(), "{name}");
    }
    store.rename_key(&addr, "my_key", "my_other_key").unwrap();
    for name in ["", "default", "my key", "a|b", "clé", &"a".repeat(41)] {
        assert!(
            matches!(
                store.add_named(&addr, name, KEY),
                Err(KeyStoreError::InvalidAccountName)
            ),
            "{name}"
        );
    }
}

#[test]
fn an_unknown_version_is_refused_and_the_store_is_untouched() {
    let scratch = Scratch::new();
    let text = "{\"version\":99,\"addresses\":{},\"names\":{}}";
    scratch.write_key_file(text);
    let store = scratch.store();

    let refused = store.key_of(&at("https://a.example")).unwrap_err();
    assert!(matches!(refused, KeyStoreError::NotValid(_)), "{refused:?}");
    assert_eq!(fs::read_to_string(scratch.key_file()).unwrap(), text);
}

#[test]
fn a_default_key_still_works_through_the_old_methods() {
    let scratch = Scratch::new();
    let store = scratch.store();
    let addr = KeyAddress::of("https://a.example").unwrap();
    let owner = KeyOwner::Address(addr.clone());

    store.add(&owner, KEY).unwrap();
    assert_eq!(stored(&store, &owner).as_deref(), Some(KEY));
    assert_eq!(
        store
            .key_named(&addr, "default")
            .unwrap()
            .map(|k| k.expose().to_owned())
            .as_deref(),
        Some(KEY)
    );

    store.replace(&owner, OTHER_KEY).unwrap();
    assert_eq!(stored(&store, &owner).as_deref(), Some(OTHER_KEY));
    assert_eq!(store.with_a_key(vec![owner.clone()]).unwrap(), [owner]);
}

#[cfg(target_os = "macos")]
#[test]
fn on_a_mac_a_change_that_cannot_take_the_old_names_away_stores_nothing() {
    let scratch = Scratch::new();
    let entry = KeychainEntry::of(&scratch);
    let store = KeyStore::of_this_system(&scratch.home());
    // A folder can't be removed as a file.
    fs::create_dir_all(scratch.home().join("key-names.json")).unwrap();
    let failed = store.add(&at("https://api.example.com"), KEY).unwrap_err();
    assert!(
        matches!(failed, KeyStoreError::NotWritten { .. }),
        "{failed:?}"
    );
    assert!(!entry.security("find-generic-password").status.success());
}
