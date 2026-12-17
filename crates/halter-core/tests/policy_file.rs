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
    // A file in the place of the folder that should hold it makes the open fail, whoever runs
    // the test.
    fs::write(scratch.user_file().parent().unwrap(), "").unwrap();

    let error = scratch.read().unwrap_err();
    assert!(matches!(error, PolicyError::Unreadable { .. }), "{error}");
}

#[test]
fn a_folder_in_place_of_the_file_is_refused() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.user_file()).unwrap();

    let error = scratch.read().unwrap_err();
    assert!(
        error.to_string().contains("it is not a plain file"),
        "{error}"
    );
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
            "[environment]\npass = [\"PATH\", \"GITHUB_TOKEN\"]\n",
            "environment.pass[1]",
        ),
        ("[files]\nhidden = [\"notes\"]\n", "files.hidden[0]"),
        ("[[project]]\npath = \"code/shop\"\n", "project[0].path"),
        (
            "[[project]]\npath = \"~/code/x\"\nwritable = [\"data\"]\n",
            "project[0].writable[0]",
        ),
        ("[rules]\nfrozen = [\"../outside\"]\n", "rules.frozen[0]"),
        ("[rules]\nrefuse = [[]]\n", "rules.refuse"),
        ("[rules]\nask = [[\"make\", \"\"]]\n", "rules.ask"),
        (
            "[network]\nallowed_hosts = [\"\"]\n",
            "network.allowed_hosts[0]",
        ),
        (
            "[network]\nallowed_hosts = [\"pypi.org\", \"pypi.org:99999\"]\n",
            "network.allowed_hosts[1]",
        ),
        (
            "[[project]]\npath = \"~/code/x\"\nallowed_hosts = [\"*.10.0.0.1\"]\n",
            "project[0].allowed_hosts[0]",
        ),
        (
            "[rules]\nrefused_hosts = [\"https://evil.example\"]\n",
            "rules.refused_hosts[0]",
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

#[test]
fn a_refused_value_is_not_quoted_in_the_message() {
    let scratch = Scratch::new();
    let pasted = "sk-example-0123456789abcdef";
    for text in [
        format!("[environment]\npass = [\"{pasted}\"]\n"),
        format!("[files]\nhidden = [\"{pasted}\"]\n"),
        format!("sandbox = \"{pasted}\"\n"),
        format!("[network]\nallowed_hosts = [\"{pasted}:0\"]\n"),
        format!("[network]\nallowed_hosts = \"{pasted}\"\n"),
        format!("[rules]\nfrozen = [\"/{pasted}\"]\n"),
    ] {
        scratch.write_user(&text);
        let message = scratch.read().unwrap_err().to_string();
        assert!(!message.contains(pasted), "{message}");
    }
}

#[test]
fn a_pipe_or_a_link_in_place_of_the_project_file_is_refused_without_waiting() {
    let scratch = Scratch::new();
    nix::unistd::mkfifo(&scratch.project_file(), nix::sys::stat::Mode::S_IRWXU).unwrap();
    let error = scratch.read().unwrap_err();
    assert!(
        error.to_string().contains("it is not a plain file"),
        "{error}"
    );

    fs::remove_file(scratch.project_file()).unwrap();
    let elsewhere = scratch.0.join("rules.toml");
    fs::write(&elsewhere, "[rules]\nask = [[\"make\"]]\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, scratch.project_file()).unwrap();
    let error = scratch.read().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("it is a link, and this file may not be one"),
        "{error}"
    );
}

#[test]
fn a_user_file_may_be_a_link() {
    let scratch = Scratch::new();
    let kept = scratch.0.join("dotfiles-policy.toml");
    fs::write(&kept, "[network]\nallowed_hosts = [\"pypi.org\"]\n").unwrap();
    fs::create_dir_all(scratch.user_file().parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&kept, scratch.user_file()).unwrap();

    assert_eq!(scratch.read().unwrap().allowed_hosts, ["pypi.org"]);
}

#[test]
fn a_file_past_one_mib_is_refused() {
    let scratch = Scratch::new();
    scratch.write_user(&format!("# {}\n", "x".repeat(1024 * 1024)));

    let error = scratch.read().unwrap_err();
    assert!(error.to_string().contains("larger than 1 MiB"), "{error}");
}

#[test]
fn with_the_home_folder_as_the_workspace_the_users_file_is_read_once() {
    let scratch = Scratch::new();
    // The user's file is `~/.halter/policy.toml`, the same path as the project file of a
    // workspace at `~`.
    scratch.write_user("[network]\nallowed_hosts = [\"pypi.org\"]\n");

    let policy = scratch.read_for(&scratch.home()).unwrap();
    assert_eq!(policy.allowed_hosts, ["pypi.org"]);
    assert_eq!(policy.sources.len(), 1);
}

#[test]
fn a_file_of_exactly_one_mib_is_read() {
    let scratch = Scratch::new();
    let line = "# a made-up comment\n";
    let mut text = line.repeat(1024 * 1024 / line.len());
    text.push_str(&"#".repeat(1024 * 1024 - text.len() - 1));
    text.push('\n');
    assert_eq!(text.len(), 1024 * 1024);
    scratch.write_user(&text);

    assert_eq!(scratch.read().unwrap().sources.len(), 1);
}

#[test]
fn a_type_error_names_the_line_it_is_on() {
    let scratch = Scratch::new();
    scratch.write_user("[network]\nallowed_hosts = 3\n");

    let message = scratch.read().unwrap_err().to_string();
    assert!(message.contains("line 2:"), "{message}");
}
