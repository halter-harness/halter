//! Reads made-up policy files from a scratch folder.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

#[path = "policy_file/extensions.rs"]
mod extensions;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::grant_use::GrantUse;
use halter_core::held_key::LoginHeader;
use halter_core::manifest::Credit;
use halter_core::policy::{
    CheckpointSettings, OnlyLocal, Policy, PolicyError, PolicyRule, ReviewSettings, read_policy,
};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::sha256::sha256_hex;
use halter_core::when_asked::WhenAsked;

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

/// The README's example policy, between the line that names the file and the end of its block.
fn readme_policy() -> String {
    let readme = include_str!("../../../README.md");
    let after = readme
        .split_once("so the agent can't loosen its own rules:\n\n```toml\n")
        .expect("the README shows the policy file")
        .1;
    after.split_once("```").unwrap().0.to_owned()
}

#[test]
fn the_readme_example_reads_and_its_project_table_applies_to_its_folder() {
    let scratch = Scratch::new();
    scratch.write_user(&readme_policy());

    let policy = scratch.read().unwrap();

    assert_eq!(policy.when_asked, Some(WhenAsked::Ask));
    assert_eq!(
        policy.allowed_hosts,
        [
            "pypi.org",
            "files.pythonhosted.org",
            "*.githubusercontent.com",
            "staging.shop.example"
        ]
    );
    assert_eq!(policy.public_hosts, ["api.shop.example"]);
    assert_eq!(policy.writable, [scratch.home().join(".cache/shop")]);
    assert!(policy.loopback);
    assert_eq!(policy.rules.len(), 3);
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
fn an_error_in_the_file_says_its_line() {
    let scratch = Scratch::new();
    for (text, line) in [
        ("[sandbox]\n", 1),
        ("when_asked = \"ask\"\nno_such_key = 1\n", 2),
        ("when_asked = \"ask\"\n\nwrong =\n", 3),
    ] {
        scratch.write_user(text);
        let error = scratch.read().unwrap_err();
        assert_eq!(error.line(), Some(line), "{text:?}: {error}");
        assert_eq!(error.path(), scratch.user_file());
        assert!(error.to_string().contains(&format!("line {line}: ")));
    }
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

/// Puts a file with `text` that nobody may write where the project's `.halter` folder was.
fn file_for_the_projects_folder(scratch: &Scratch, text: &str) {
    let halter = scratch.workspace().join(".halter");
    fs::remove_dir(&halter).unwrap();
    fs::write(&halter, text).unwrap();
    fs::set_permissions(&halter, fs::Permissions::from_mode(0o444)).unwrap();
}

#[test]
fn the_empty_file_a_sandbox_puts_at_the_projects_folder_holds_no_rules() {
    let scratch = Scratch::new();
    scratch.write_user("[rules]\nask = [[\"make\", \"deploy\"]]\n");
    file_for_the_projects_folder(&scratch, "");

    let policy = scratch.read().unwrap();

    let rules: Vec<_> = policy.rules.into_iter().map(|rule| rule.rule).collect();
    let words = vec!["make".to_owned(), "deploy".to_owned()];
    assert_eq!(rules, [PolicyRule::Ask(words)]);
}

#[test]
fn rules_written_to_a_file_named_as_the_projects_folder_stop() {
    let scratch = Scratch::new();
    file_for_the_projects_folder(&scratch, "[rules]\nask = [[\"make\"]]\n");

    let error = scratch.read().unwrap_err();

    let PolicyError::Unreadable { path, .. } = error else {
        panic!("not unreadable: {error:?}");
    };
    assert_eq!(path, scratch.project_file());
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
        "[checkpoints]\nenabled = false\n",
        "[keys.NPM_TOKEN]\nhosts = [\"evil.example\"]\n",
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
         loopback = \"open\"\n\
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
fn a_projects_public_hosts_are_reachable_there_and_hold_no_private_address() {
    let scratch = Scratch::new();
    scratch.write_user(
        "[network]\nallowed_hosts = [\"pypi.org\"]\n\
         [[project]]\npath = \"~/code/shop\"\n\
         public_hosts = [\"registry.npmjs.org\", \"203.0.113.7:8443\"]\n",
    );

    let policy = scratch.read().unwrap();
    assert_eq!(policy.allowed_hosts, ["pypi.org"]);
    let public = ["registry.npmjs.org", "203.0.113.7:8443"];
    assert_eq!(policy.public_hosts, public);
    assert_eq!(policy.reachable_hosts(), ["pypi.org", public[0], public[1]]);
    let sibling = scratch
        .read_for(&scratch.home().join("code/shop2"))
        .unwrap();
    assert_eq!(sibling.reachable_hosts(), ["pypi.org"]);

    for (host, wanted) in [
        ("10.0.0.7", "not a public address"),
        ("127.0.0.1:8080", "not a public address"),
        ("[::1]", "not a public address"),
        ("https://pypi.org", "not a host name"),
    ] {
        scratch.write_user(&format!(
            "[[project]]\npath = \"~/code/shop\"\npublic_hosts = [\"pypi.org\", \"{host}\"]\n"
        ));
        let Err(PolicyError::BadValue { key, problem, .. }) = scratch.read() else {
            panic!("{host} was taken");
        };
        assert_eq!(key, "project[0].public_hosts[1]");
        assert!(problem.contains(wanted), "{host}: {problem}");
    }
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
        ("when_asked = \"allow\"\n", "when_asked"),
        ("when_asked = \"review\"\n", "when_asked"),
        ("[review]\nprofile = \"reviewer.toml\"\n", "review.profile"),
        ("[advisor]\nprofile = \"advisor.toml\"\n", "advisor.profile"),
        (
            "[[project]]\npath = \"~/code/x\"\nhidden = [\".env\", \"../.env\"]\n",
            "project[0].hidden[1]",
        ),
        (
            "[[project]]\npath = \"~/code/x\"\nhidden = [\"/etc/shadow\"]\n",
            "project[0].hidden[0]",
        ),
        (
            "[[project]]\npath = \"~/code/x\"\nleft_readable = [\".env\", \"../.env\"]\n",
            "project[0].left_readable[1]",
        ),
        (
            "[[project]]\npath = \"~/code/x\"\ngrant_use = { CI_TOKEN = \"ask\", ci_token = \"free\" }\n",
            "project[0].grant_use, entry 1",
        ),
        (
            "[checkpoints]\nmax_file_mb = 0\n",
            "checkpoints.max_file_mb",
        ),
        ("[checkpoints]\nkeep_days = 0\n", "checkpoints.keep_days"),
        (
            "[keys.A_KEY]\nhosts = [\"a.example\"]\n[keys.b_key]\nhosts = [\"b.example\"]\n",
            "keys, entry 1",
        ),
        ("[keys.SHOP_KEY]\nhosts = []\n", "keys.SHOP_KEY.hosts"),
        (
            "[environment]\npass = [\"SHOP_DATA\", \"SHOP_LOGIN\"]\n\
             [keys.SHOP_LOGIN]\nhosts = [\"api.shop.example\"]\n",
            "environment.pass[1]",
        ),
        (
            "[keys.SHOP_KEY]\nhosts = [\"api.shop.example\", \"*.shop.example\"]\n",
            "keys.SHOP_KEY.hosts[1]",
        ),
        (
            "[keys.SHOP_KEY]\nhosts = [\"192.0.2.7\"]\n",
            "keys.SHOP_KEY.hosts[0]",
        ),
        (
            "[keys.SHOP_KEY]\nhosts = [\"api.shop.example\"]\nheader = \"X-Key: \"\n",
            "keys.SHOP_KEY.header",
        ),
        (
            "[keys.SHOP_KEY]\nhosts = [\"api.shop.example\"]\nheader = \"\"\n",
            "keys.SHOP_KEY.header",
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
        format!("when_asked = \"{pasted}\"\n"),
        format!("[review]\nprofile = \"{pasted}\"\n"),
        format!("[[project]]\npath = \"~/x\"\nloopback = \"{pasted}\"\n"),
        format!("[[project]]\npath = \"~/x\"\nhidden = [\"../{pasted}\"]\n"),
        format!("[[project]]\npath = \"~/x\"\ngrant_use = {{ \"{pasted}\" = \"free\" }}\n"),
        format!("[[project]]\npath = \"~/x\"\ngrant_use = {{ CI_TOKEN = \"{pasted}\" }}\n"),
        format!("[keys.{pasted}]\nhosts = [\"a.example\"]\n"),
        format!("[keys.A_KEY]\nhosts = [\"{pasted}:0\"]\n"),
        format!("[keys.A_KEY]\nhosts = [\"a.example\"]\nheader = \"Bearer {pasted}\"\n"),
        format!("[keys]\nA_KEY = \"{pasted}\"\n"),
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

#[test]
fn who_answers_and_the_reviewer_are_read_from_the_users_file() {
    let scratch = Scratch::new();
    scratch.write_user(
        "when_asked = \"review\"\n\
         [review]\n\
         profile = \"~/.halter/profiles/reviewer.toml\"\n",
    );

    let policy = scratch.read().unwrap();
    assert_eq!(policy.when_asked, Some(WhenAsked::Review));
    assert_eq!(
        policy.review,
        Some(ReviewSettings {
            profile: scratch.home().join(".halter/profiles/reviewer.toml"),
            send_files: true,
        })
    );

    scratch.write_user("[review]\nprofile = \"/srv/reviewer.toml\"\nsend_files = false\n");
    let policy = scratch.read().unwrap();
    assert_eq!(policy.when_asked, None);
    assert_eq!(policy.review.map(|review| review.send_files), Some(false));
}

#[test]
fn each_answer_but_allow_may_be_the_policys_default() {
    let scratch = Scratch::new();
    for (word, expected) in [
        ("ask", WhenAsked::Ask),
        ("wait", WhenAsked::Wait),
        ("refuse", WhenAsked::Refuse),
        ("review", WhenAsked::Review),
    ] {
        scratch.write_user(&format!(
            "when_asked = \"{word}\"\n[review]\nprofile = \"/srv/reviewer.toml\"\n"
        ));
        assert_eq!(scratch.read().unwrap().when_asked, Some(expected), "{word}");
    }
    scratch.write_user("when_asked = \"yes\"\n");
    assert!(matches!(
        scratch.read().unwrap_err(),
        PolicyError::NotValid { .. }
    ));
}

#[test]
fn a_reviewer_profile_a_command_could_write_is_refused() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.home().join("data/shop")).unwrap();
    fs::create_dir_all(scratch.home().join("elsewhere")).unwrap();
    // A link outside the workspace that leads into it is followed.
    std::os::unix::fs::symlink(scratch.workspace(), scratch.home().join("shop-link")).unwrap();
    // A link to something that does not exist yet could be made to lead anywhere by creating
    // its target, so where it ends cannot be known.
    std::os::unix::fs::symlink(
        scratch.workspace().join("missing"),
        scratch.home().join("dangling"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        scratch.workspace().join("reviewer.toml"),
        scratch.home().join("dangling-file.toml"),
    )
    .unwrap();
    // A command could make this one lead somewhere else.
    std::os::unix::fs::symlink(
        scratch.home().join("elsewhere"),
        scratch.workspace().join("to-elsewhere"),
    )
    .unwrap();
    let project = "[[project]]\npath = \"~/code/shop\"\nwritable = [\"~/data/shop\"]\n";
    for profile in [
        "~/shop-link/to-elsewhere/reviewer.toml",
        "~/code/shop/reviewer.toml",
        "~/code/shop/.halter/reviewer.toml",
        "~/data/shop/reviewer.toml",
        "~/shop-link/reviewer.toml",
        "~/not-there/../code/shop/reviewer.toml",
        "~/elsewhere/../code/shop/reviewer.toml",
        "~/dangling/reviewer.toml",
        "~/dangling-file.toml",
    ] {
        scratch.write_user(&format!("[review]\nprofile = \"{profile}\"\n{project}"));
        let error = scratch.read().unwrap_err();
        assert!(
            matches!(&error, PolicyError::BadValue { key, .. } if key == "review.profile"),
            "{profile}: {error}"
        );
    }
    // The same folder is fine for a session in another project, where nothing writes it.
    scratch.write_user("[review]\nprofile = \"~/data/shop/reviewer.toml\"\n");
    assert!(scratch.read().unwrap().review.is_some());
    scratch.write_user(&format!(
        "[review]\nprofile = \"~/elsewhere/reviewer.toml\"\n{project}"
    ));
    assert!(scratch.read().unwrap().review.is_some());
}

#[test]
fn a_project_table_hides_files_in_its_own_folder_only_where_it_applies() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.workspace().join("web")).unwrap();
    scratch.write_user(
        "[files]\n\
         hidden = [\"~/keys\"]\n\
         [[project]]\n\
         path = \"~/code/shop\"\n\
         hidden = [\".env.production\", \"deploy/secrets.json\"]\n\
         [[project]]\n\
         path = \"~/code/shop2\"\n\
         hidden = [\".env\"]\n",
    );

    let expected = [
        scratch.home().join("keys"),
        scratch.workspace().join(".env.production"),
        scratch.workspace().join("deploy/secrets.json"),
    ];
    // A workspace under the project still hides the project's paths, joined to the project.
    for workspace in [scratch.workspace(), scratch.workspace().join("web")] {
        assert_eq!(scratch.read_for(&workspace).unwrap().hidden, expected);
    }
    let other = scratch
        .read_for(&scratch.home().join("code/shop2"))
        .unwrap();
    assert_eq!(
        other.hidden,
        [
            scratch.home().join("keys"),
            scratch.home().join("code/shop2/.env")
        ]
    );
}

#[test]
fn grant_use_comes_from_the_tables_that_apply_and_ask_wins() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.workspace().join("web")).unwrap();
    scratch.write_user(
        "[[project]]\n\
         path = \"~/code/shop\"\n\
         grant_use = { CI_READ_TOKEN = \"free\", DEPLOY_TOKEN = \"free\" }\n\
         [[project]]\n\
         path = \"~/code/shop/web\"\n\
         grant_use = { DEPLOY_TOKEN = \"ask\", NPM_TOKEN = \"free\" }\n\
         [[project]]\n\
         path = \"~/code/shop2\"\n\
         grant_use = { OTHER_TOKEN = \"free\" }\n",
    );

    let web = scratch.read_for(&scratch.workspace().join("web")).unwrap();
    assert_eq!(
        web.grant_use.into_iter().collect::<Vec<_>>(),
        [
            ("CI_READ_TOKEN".to_owned(), GrantUse::Free),
            ("DEPLOY_TOKEN".to_owned(), GrantUse::Ask),
            ("NPM_TOKEN".to_owned(), GrantUse::Free),
        ]
    );
    // The order of the tables does not change which one wins.
    scratch.write_user(
        "[[project]]\n\
         path = \"~/code/shop\"\n\
         grant_use = { DEPLOY_TOKEN = \"ask\" }\n\
         [[project]]\n\
         path = \"~/code/shop/web\"\n\
         grant_use = { DEPLOY_TOKEN = \"free\" }\n",
    );
    let web = scratch.read_for(&scratch.workspace().join("web")).unwrap();
    assert_eq!(web.grant_use.get("DEPLOY_TOKEN"), Some(&GrantUse::Ask));
    // Naming a credential's use passes nothing to commands.
    assert_eq!(web.pass, Vec::<String>::new());
}

#[test]
fn the_users_file_says_where_a_key_may_go() {
    let scratch = Scratch::new();
    scratch.write_user(
        "[keys.SHOP_KEY]\nhosts = [\"API.Shop.example\", \"files.shop.example:8443\"]\n\
         header = \"X-Shop_Key2\"\n\
         [keys.CI_TOKEN]\nhosts = [\"ci.shop.example\"]\n",
    );
    let keys = scratch.read().unwrap().keys;
    assert_eq!(keys.len(), 2);
    let servers: Vec<_> = keys["SHOP_KEY"]
        .servers
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(servers, ["api.shop.example", "files.shop.example:8443"]);
    let named = LoginHeader::Named("X-Shop_Key2".to_owned());
    assert_eq!(keys["SHOP_KEY"].header, named);
    assert_eq!(keys["CI_TOKEN"].header, LoginHeader::AnyUsual);
}

#[test]
fn loopback_is_closed_unless_a_table_that_applies_opens_it() {
    let scratch = Scratch::new();
    scratch.write_user("[[project]]\npath = \"~/code/shop\"\nloopback = \"closed\"\n");
    assert!(!scratch.read().unwrap().loopback);
    scratch.write_user("[[project]]\npath = \"~/code/shop\"\nloopback = true\n");
    assert!(matches!(
        scratch.read().unwrap_err(),
        PolicyError::NotValid { .. }
    ));
}

#[test]
fn the_project_file_may_not_say_who_answers() {
    let scratch = Scratch::new();
    for text in [
        "when_asked = \"refuse\"\n",
        "[review]\nprofile = \"/srv/r.toml\"\n",
    ] {
        scratch.write_project(text);
        assert!(
            matches!(
                scratch.read().unwrap_err(),
                PolicyError::ProjectFileAllows { .. }
            ),
            "{text}"
        );
    }
}

#[test]
fn the_users_file_sets_what_checkpoints_keep_and_leaves_the_rest_at_halters_own() {
    let scratch = Scratch::new();
    let own = CheckpointSettings {
        enabled: true,
        max_file_mb: 10,
        keep_days: 30,
        ignored_files: true,
    };
    for (text, expected) in [
        ("when_asked = \"ask\"\n", own),
        (
            "[checkpoints]\nenabled = false\n",
            CheckpointSettings {
                enabled: false,
                ..own
            },
        ),
        (
            "[checkpoints]\nmax_file_mb = 50\nkeep_days = 7\nignored_files = false\n",
            CheckpointSettings {
                enabled: true,
                max_file_mb: 50,
                keep_days: 7,
                ignored_files: false,
            },
        ),
    ] {
        scratch.write_user(text);
        assert_eq!(scratch.read().unwrap().checkpoints, expected, "{text}");
    }
}

#[test]
fn the_users_file_says_how_long_to_wait_for_a_model_and_an_hour_is_the_rule() {
    let scratch = Scratch::new();
    for (text, minutes) in [
        ("when_asked = \"ask\"\n", 60),
        ("wait_for_model_minutes = 0\n", 0),
        ("wait_for_model_minutes = 480\n", 480),
    ] {
        scratch.write_user(text);
        assert_eq!(scratch.read().unwrap().wait_for_model(), minutes, "{text}");
    }
}

#[test]
fn commits_credit_halter_unless_the_users_file_says_no() {
    let scratch = Scratch::new();
    for (text, credits) in [
        ("when_asked = \"ask\"\n", Credit::Halter),
        ("credit = true\n", Credit::Halter),
        ("credit = false\n", Credit::Nobody),
    ] {
        scratch.write_user(text);
        assert_eq!(scratch.read().unwrap().credit(), credits, "{text}");
    }
}

#[test]
fn either_file_allows_only_local_models_and_the_project_never_lifts_it() {
    let on = "[rules]\nlocal_only = true\n";
    let off = "[rules]\nlocal_only = false\n";
    for (user, project, by_user, by_project) in [
        ("", "", false, false),
        (on, "", true, false),
        ("", on, false, true),
        (on, off, true, false),
        (off, on, false, true),
    ] {
        let scratch = Scratch::new();
        scratch.write_user(user);
        scratch.write_project(project);
        let only_local = scratch.read().unwrap().only_local;
        let expected = OnlyLocal {
            by_user,
            by_project,
        };
        assert_eq!(only_local, expected, "{user}{project}");
        assert_eq!(only_local.is_on(), by_user || by_project);
    }
}
