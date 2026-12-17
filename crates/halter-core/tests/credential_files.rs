//! The search for credential files in a workspace, run on made-up folders.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::credential_files::{CredentialFiles, MOST_ENTRIES_SEARCHED, find};

/// A made-up workspace, removed when dropped.
struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Workspace {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "halter-credential-files-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("the temporary folder is writable");
        Workspace(path)
    }

    fn file(&self, path: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().expect("a file path has a folder"))
            .expect("the workspace is writable");
        fs::write(path, "made-up").expect("the workspace is writable");
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // A folder left behind in the temporary folder harms no other test, and a drop that
        // panicked would hide the test's own result.
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn each_known_name_is_found_anywhere_in_the_workspace() {
    let workspace = Workspace::new();
    workspace.file(".env");
    workspace.file("deploy/prod.tfvars");
    workspace.file("services/api/certs/server.key");
    workspace.file("src/main.rs");
    workspace.file(".env.example");

    assert_eq!(
        find(workspace.path(), MOST_ENTRIES_SEARCHED),
        CredentialFiles {
            found: vec![
                ".env".to_owned(),
                "deploy/prod.tfvars".to_owned(),
                "services/api/certs/server.key".to_owned(),
            ],
            search_stopped: false,
        }
    );
}

#[test]
fn the_git_folder_is_passed_over() {
    let workspace = Workspace::new();
    workspace.file(".git/objects/id_rsa");
    assert_eq!(
        find(workspace.path(), MOST_ENTRIES_SEARCHED),
        CredentialFiles::default()
    );
}

#[test]
fn folders_of_installed_packages_are_passed_over() {
    let workspace = Workspace::new();
    for folder in [
        "node_modules/pkg",
        ".venv/lib",
        "venv",
        "lib/site-packages/pkg",
        "__pycache__",
    ] {
        workspace.file(&format!("{folder}/.env"));
    }
    workspace.file("web/.npmrc");
    assert_eq!(
        find(workspace.path(), MOST_ENTRIES_SEARCHED).found,
        ["web/.npmrc"]
    );
}

#[test]
fn the_files_nearest_the_top_are_looked_at_before_a_deep_tree() {
    let workspace = Workspace::new();
    // "a" sorts first, so a search that went deep first would spend its limit inside it.
    workspace.file("a/b/c/d/e.txt");
    workspace.file("z.pem");
    let found = find(workspace.path(), 2);
    assert_eq!(found.found, ["z.pem"]);
    assert!(found.search_stopped);
}

#[test]
fn a_link_is_named_but_never_followed() {
    let workspace = Workspace::new();
    let outside = Workspace::new();
    outside.file(".env");
    std::os::unix::fs::symlink(outside.path(), workspace.path().join("linked")).unwrap();
    std::os::unix::fs::symlink(outside.path().join(".env"), workspace.path().join(".npmrc"))
        .unwrap();

    assert_eq!(
        find(workspace.path(), MOST_ENTRIES_SEARCHED).found,
        [".npmrc"]
    );
}

#[test]
fn the_search_stops_at_its_limit_and_says_so() {
    let workspace = Workspace::new();
    workspace.file("a.txt");
    workspace.file("b.txt");
    workspace.file("c.pem");

    let stopped = find(workspace.path(), 2);
    let whole = find(workspace.path(), 3);

    assert_eq!(
        stopped,
        CredentialFiles {
            found: Vec::new(),
            search_stopped: true,
        }
    );
    assert_eq!(
        whole,
        CredentialFiles {
            found: vec!["c.pem".to_owned()],
            search_stopped: false,
        }
    );
}
