//! Reads made-up policy files from a scratch folder.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::policy::{Policy, PolicyError, PolicyRule, read_policy};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::sha256::sha256_hex;

/// A scratch folder with a home folder and a workspace `home/code/shop`, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-policy-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("home/code/shop/.halter")).unwrap();
        fs::create_dir_all(path.join("home/code/shop2")).unwrap();
        Scratch(path.canonicalize().unwrap())
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    fn workspace(&self) -> PathBuf {
        self.0.join("home/code/shop")
    }

    fn user_file(&self) -> PathBuf {
        self.0.join("home/.halter/policy.toml")
    }

    fn project_file(&self) -> PathBuf {
        self.workspace().join(".halter/policy.toml")
    }

    fn write_user(&self, text: &str) {
        fs::create_dir_all(self.user_file().parent().unwrap()).unwrap();
        fs::write(self.user_file(), text).unwrap();
    }

    fn write_project(&self, text: &str) {
        fs::write(self.project_file(), text).unwrap();
    }

    fn read_for(&self, workspace: &Path) -> Result<Policy, PolicyError> {
        read_policy(Some(&self.user_file()), workspace, Some(&self.home()))
    }

    fn read(&self) -> Result<Policy, PolicyError> {
        self.read_for(&self.workspace())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder harms nothing.
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn with_no_files_the_policy_is_empty() {
    let scratch = Scratch::new();
    assert_eq!(scratch.read().unwrap(), Policy::default());
    let no_home = read_policy(None, &scratch.workspace(), None).unwrap();
    assert_eq!(no_home, Policy::default());
}

#[test]
fn the_user_file_is_read_with_its_hash_and_tilde_paths_expanded() {
    let scratch = Scratch::new();
    let text = r#"
sandbox = "outside"

[network]
allowed_hosts = ["pypi.org", "*.pythonhosted.org"]

[environment]
pass = ["PIP_INDEX_URL"]

[files]
hidden = ["~/notes/private"]
"#;
    scratch.write_user(text);

    let policy = scratch.read().unwrap();
    assert_eq!(policy.sandbox, Some(SandboxSetting::Outside));
    assert_eq!(policy.allowed_hosts, ["pypi.org", "*.pythonhosted.org"]);
    assert_eq!(policy.pass, ["PIP_INDEX_URL"]);
    assert_eq!(policy.hidden, [scratch.home().join("notes/private")]);
    assert_eq!(policy.sources.len(), 1);
    assert_eq!(policy.sources[0].path, scratch.user_file());
    assert_eq!(policy.sources[0].sha256, sha256_hex(text.as_bytes()));
}

#[test]
fn an_unknown_key_stops_and_the_message_names_the_file_and_the_key() {
    let scratch = Scratch::new();
    scratch.write_user("[network]\nallow_hosts = [\"pypi.org\"]\n");

    let error = scratch.read().unwrap_err();
    let message = error.to_string();
    assert!(matches!(error, PolicyError::NotValid { .. }), "{message}");
    assert!(message.contains("allow_hosts"), "{message}");
    assert!(
        message.contains(&scratch.user_file().display().to_string()),
        "{message}"
    );
}

#[test]
fn a_wrong_type_or_bad_syntax_stops() {
    let scratch = Scratch::new();
    for text in [
        "[network]\nallowed_hosts = \"pypi.org\"\n",
        "[network\n",
        "sandbox = \"none\"\n",
    ] {
        scratch.write_user(text);
        let error = scratch.read().unwrap_err();
        assert!(
            matches!(error, PolicyError::NotValid { .. }),
            "{text:?}: {error}"
        );
    }
}

#[test]
fn a_file_that_exists_and_cannot_be_read_stops() {
    let scratch = Scratch::new();
    // A folder in the file's place cannot be read as a file, whoever runs the test.
    fs::create_dir_all(scratch.user_file()).unwrap();

    let error = scratch.read().unwrap_err();
    assert!(matches!(error, PolicyError::Unreadable { .. }), "{error}");
}

#[test]
fn a_project_file_with_a_key_that_allows_something_stops() {
    let scratch = Scratch::new();
    for key in [
        "sandbox = \"outside\"\n",
        "[network]\nallowed_hosts = [\"evil.example\"]\n",
    ] {
        scratch.write_project(key);
        let error = scratch.read().unwrap_err();
        assert!(
            matches!(&error, PolicyError::ProjectFileAllows { key: found, .. } if key.contains(found.as_str())),
            "{error}"
        );
    }
}

#[test]
fn rules_from_both_files_apply_together_each_with_its_file() {
    let scratch = Scratch::new();
    scratch.write_user(
        "[rules]\nrefuse = [[\"npm\", \"publish\"]]\nrefused_hosts = [\"*.example.net\"]\n",
    );
    scratch.write_project("[rules]\nfrozen = [\"Makefile\"]\nask = [[\"make\", \"deploy\"]]\n");

    let policy = scratch.read().unwrap();
    let rules: Vec<(PolicyRule, PathBuf)> = policy
        .rules
        .into_iter()
        .map(|sourced| (sourced.rule, sourced.from))
        .collect();
    let words = |text: &str| text.split(' ').map(str::to_owned).collect();
    assert_eq!(
        rules,
        [
            (
                PolicyRule::RefusedHost("*.example.net".to_owned()),
                scratch.user_file()
            ),
            (
                PolicyRule::Refuse(words("npm publish")),
                scratch.user_file()
            ),
            (
                PolicyRule::Frozen("Makefile".into()),
                scratch.project_file()
            ),
            (
                PolicyRule::Ask(words("make deploy")),
                scratch.project_file()
            ),
        ]
    );
    assert_eq!(policy.sources.len(), 2);
}

#[test]
fn a_project_table_applies_to_its_folder_and_folders_under_it_only() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.workspace().join("web")).unwrap();
    scratch.write_user(
        "[[project]]\n\
         path = \"~/code/shop\"\n\
         writable = [\"~/data/shop\"]\n\
         allowed_hosts = [\"registry.npmjs.org\"]\n\
         loopback = true\n\
         [[project]]\n\
         path = \"~/code/not-there\"\n\
         allowed_hosts = [\"other.example\"]\n",
    );

    for workspace in [scratch.workspace(), scratch.workspace().join("web")] {
        let policy = scratch.read_for(&workspace).unwrap();
        assert_eq!(policy.writable, [scratch.home().join("data/shop")]);
        assert_eq!(policy.allowed_hosts, ["registry.npmjs.org"]);
        assert!(policy.loopback);
    }
    // A folder whose name only starts with the project's is another project.
    let sibling = scratch
        .read_for(&scratch.home().join("code/shop2"))
        .unwrap();
    assert!(sibling.writable.is_empty() && sibling.allowed_hosts.is_empty());
    assert!(!sibling.loopback);
}

#[test]
fn a_value_that_cannot_be_used_stops_and_names_its_key() {
    let scratch = Scratch::new();
    for (text, key) in [
        (
            "[environment]\npass = [\"GITHUB_TOKEN\"]\n",
            "environment.pass",
        ),
        ("[files]\nhidden = [\"notes\"]\n", "files.hidden"),
        ("[[project]]\npath = \"code/shop\"\n", "project[0].path"),
        (
            "[[project]]\npath = \"~/code/x\"\nwritable = [\"data\"]\n",
            "project[0].writable",
        ),
        ("[rules]\nfrozen = [\"../outside\"]\n", "rules.frozen"),
        ("[rules]\nrefuse = [[]]\n", "rules.refuse"),
        ("[rules]\nask = [[\"make\", \"\"]]\n", "rules.ask"),
        (
            "[network]\nallowed_hosts = [\"\"]\n",
            "network.allowed_hosts",
        ),
    ] {
        scratch.write_user(text);
        let error = scratch.read().unwrap_err();
        assert!(
            matches!(&error, PolicyError::BadValue { key: found, .. } if found == key),
            "{text:?}: {error}"
        );
    }
}

#[test]
fn a_bad_rule_in_the_project_file_stops_too() {
    let scratch = Scratch::new();
    scratch.write_project("[rules]\nfrozen = [\"/etc/hosts\"]\n");

    let error = scratch.read().unwrap_err();
    assert!(
        matches!(&error, PolicyError::BadValue { path, .. } if *path == scratch.project_file()),
        "{error}"
    );
}
