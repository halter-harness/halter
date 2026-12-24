//! Tests for the look at what lies beside the script files of a questioned command.

use std::fs::{self, File};
use std::ops::Deref;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::sha256::sha256_hex;
use halter_core::tool::files_beside::{FileBeside, MOST_BYTES_HASHED, files_beside};
use halter_core::tool::script_read::ScriptRequest;

/// A folder of one test, which goes when the test ends. One that stayed could belong to another user
/// by the time a later process has the same id.
struct Folder(PathBuf);

impl Deref for Folder {
    type Target = PathBuf;

    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn folder() -> Folder {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "halter-files-beside-test-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    );
    let path = std::env::temp_dir().join(name);
    fs::create_dir_all(&path).expect("the temporary folder is writable");
    Folder(path.canonicalize().expect("the folder was just made"))
}

/// What lies beside the script `run.sh` of `workspace`, which the command names twice, when it may
/// write in the `writable` folders.
fn beside(
    workspace: &Path,
    writable: Vec<PathBuf>,
    changed_since: (i64, i64),
) -> Result<Vec<FileBeside>, String> {
    files_beside(&ScriptRequest {
        workspace: workspace.to_path_buf(),
        paths: vec!["run.sh".to_owned(), "./run.sh".to_owned()],
        writable: Some(writable),
        changed_since,
    })
}

/// Each path with the hash that came with it.
fn hashes(beside: &[FileBeside]) -> Vec<(&str, Option<&str>)> {
    beside
        .iter()
        .map(|file| (file.path.as_str(), file.sha256.as_deref()))
        .collect()
}

#[test]
fn what_lies_beside_a_script_is_listed_with_the_hash_of_each_changed_file() {
    let workspace = folder();
    fs::write(workspace.join("run.sh"), ". ./util.sh\n").unwrap();
    fs::write(workspace.join("util.sh"), "true\n").unwrap();
    fs::create_dir(workspace.join("lib")).unwrap();
    symlink("elsewhere.sh", workspace.join("link.sh")).unwrap();
    fs::create_dir(workspace.join(".git")).unwrap();

    let writable = vec![workspace.clone()];
    let listed = beside(&workspace, writable.clone(), (0, 0)).unwrap();
    let (script, util) = (sha256_hex(b". ./util.sh\n"), sha256_hex(b"true\n"));
    assert_eq!(
        hashes(&listed),
        [
            ("lib/", None),
            ("link.sh", None),
            ("run.sh", Some(script.as_str())),
            ("util.sh", Some(util.as_str())),
        ]
    );
    assert!(listed.iter().all(|file| file.changed_at > (0, 0)));

    // What did not change in the session is known by its time.
    let unread = beside(&workspace, writable, (i64::MAX, 0)).unwrap();
    assert!(
        unread.iter().all(|file| file.sha256.is_none()),
        "{unread:?}"
    );
    let times = |list: &[FileBeside]| {
        let time = |file: &FileBeside| (file.path.clone(), file.changed_at);
        list.iter().map(time).collect::<Vec<_>>()
    };
    assert_eq!(times(&unread), times(&listed));
}

#[test]
fn only_files_that_a_command_could_have_written_are_listed() {
    let workspace = folder();
    fs::write(workspace.join("run.sh"), "true\n").unwrap();
    fs::write(workspace.join("fixed.sh"), "true\n").unwrap();
    let writable = vec![workspace.join("run.sh")];
    let listed = beside(&workspace, writable, (0, 0)).unwrap();
    let script = sha256_hex(b"true\n");
    assert_eq!(hashes(&listed), [("run.sh", Some(script.as_str()))]);
}

#[test]
fn a_file_past_the_most_bytes_is_listed_by_its_time_alone() {
    let workspace = folder();
    fs::write(workspace.join("run.sh"), "true\n").unwrap();
    let large = File::create(workspace.join("large.bin")).unwrap();
    large.set_len(MOST_BYTES_HASHED + 1).unwrap();
    let listed = beside(&workspace, vec![workspace.clone()], (0, 0)).unwrap();
    let script = sha256_hex(b"true\n");
    assert_eq!(
        hashes(&listed),
        [("large.bin", None), ("run.sh", Some(script.as_str()))]
    );
}

#[test]
fn a_script_that_cannot_be_read_fails_the_look() {
    let request = ScriptRequest {
        workspace: folder().clone(),
        paths: vec!["~/run.sh".to_owned()],
        writable: None,
        changed_since: (0, 0),
    };
    assert_eq!(
        files_beside(&request),
        Err("~/run.sh starts with ~".to_owned())
    );
}
