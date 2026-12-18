//! Tests for reading the script files a questioned command runs.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::sha256::sha256_hex;
use halter_core::tool::script_read::{ReadScript, ScriptRequest, read_scripts};

const NONE: [ReadScript; 0] = [];

fn folder() -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "halter-script-read-test-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    );
    let path = std::env::temp_dir().join(name);
    fs::create_dir_all(&path).expect("the temporary folder is writable");
    path.canonicalize().expect("the folder was just made")
}

fn request(workspace: &Path, paths: &[&str], writable: Option<Vec<PathBuf>>) -> ScriptRequest {
    ScriptRequest {
        workspace: workspace.to_path_buf(),
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        writable,
    }
}

#[test]
fn a_file_is_read_with_its_size_and_hash() {
    let workspace = folder();
    fs::create_dir(workspace.join("scripts")).unwrap();
    fs::write(workspace.join("scripts/run.sh"), "echo hi\n").unwrap();
    let read = read_scripts(&request(
        &workspace,
        &["./scripts/run.sh"],
        Some(vec![workspace.clone()]),
    ));
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].path, "scripts/run.sh");
    assert_eq!(read[0].size, 8);
    assert_eq!(read[0].sha256, sha256_hex(b"echo hi\n"));
    assert!(read[0].changed_at.0 > 0);
}

#[test]
fn a_path_that_leads_nowhere_or_to_a_folder_gives_nothing() {
    let workspace = folder();
    fs::create_dir(workspace.join("bin")).unwrap();
    let read = read_scripts(&request(
        &workspace,
        &["./missing.sh", "bin"],
        Some(vec![workspace.clone()]),
    ));
    assert_eq!(read, NONE);
}

#[test]
fn a_file_outside_the_writable_folders_gives_nothing() {
    let workspace = folder();
    let elsewhere = folder();
    fs::write(elsewhere.join("tool.py"), "print(1)\n").unwrap();
    let path = elsewhere.join("tool.py");
    let path = path.to_str().unwrap();
    let only_workspace = Some(vec![workspace.clone()]);
    assert_eq!(
        read_scripts(&request(&workspace, &[path], only_workspace)),
        NONE
    );
    let both = Some(vec![workspace.clone(), elsewhere.clone()]);
    let read = read_scripts(&request(&workspace, &[path], both));
    assert_eq!(read[0].path, path);
}

#[test]
fn a_link_is_followed_and_two_paths_to_one_file_give_it_once() {
    let workspace = folder();
    fs::write(workspace.join("real.sh"), "true\n").unwrap();
    symlink(workspace.join("real.sh"), workspace.join("link.sh")).unwrap();
    let read = read_scripts(&request(
        &workspace,
        &["./link.sh", "real.sh"],
        Some(vec![workspace.clone()]),
    ));
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].path, "real.sh");
}

#[test]
fn a_link_out_of_the_writable_folders_gives_nothing() {
    let workspace = folder();
    let elsewhere = folder();
    fs::write(elsewhere.join("tool.sh"), "true\n").unwrap();
    symlink(elsewhere.join("tool.sh"), workspace.join("tool.sh")).unwrap();
    let read = read_scripts(&request(
        &workspace,
        &["./tool.sh"],
        Some(vec![workspace.clone()]),
    ));
    assert_eq!(read, NONE);
}

#[test]
fn with_no_folders_given_a_file_in_a_folder_one_may_write_is_read() {
    let workspace = folder();
    fs::write(workspace.join("mine.sh"), "true\n").unwrap();
    let read = read_scripts(&request(&workspace, &["./mine.sh"], None));
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].path, "mine.sh");
}
