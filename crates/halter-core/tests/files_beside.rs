//! Tests for the look at what lies beside the script files of a questioned command.

use std::fs::{self, File, Permissions};
use std::ops::Deref;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::tool::files_beside::{MOST_BYTES_HASHED, beside_sha256};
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

/// The hash of what lies beside the script `run.sh` of `workspace`, which the command names twice,
/// when it may write in the `writable` folders.
fn beside(workspace: &Path, writable: &[PathBuf], changed_since: (i64, i64)) -> String {
    beside_sha256(&ScriptRequest {
        workspace: workspace.to_path_buf(),
        paths: vec!["run.sh".to_owned(), "./run.sh".to_owned()],
        writable: Some(writable.to_vec()),
        changed_since,
    })
    .expect("the script can be read")
}

/// A folder with the script `run.sh` and the file `util.sh`.
fn with_a_script() -> Folder {
    let workspace = folder();
    fs::write(workspace.join("run.sh"), ". ./util.sh\n").expect("the folder is writable");
    fs::write(workspace.join("util.sh"), "true\n").expect("the folder is writable");
    workspace
}

fn make_pipe(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status();
    assert!(made.expect("mkfifo starts").success());
}

/// Waits until a new file gets another time of change than `before` has, since the clock that files
/// get their times from moves in steps of some milliseconds.
fn next_time_of_change(before: &Path) {
    let changed = |path: &Path| {
        let details = fs::symlink_metadata(path).expect("the file is there");
        (details.ctime(), details.ctime_nsec())
    };
    let elsewhere = folder();
    let probe = elsewhere.join("probe");
    loop {
        fs::write(&probe, "").expect("the folder is writable");
        if changed(&probe) > changed(before) {
            break;
        }
        fs::remove_file(&probe).expect("the probe is there");
    }
}

/// Changes something in a folder.
type Change = fn(&Path);

#[test]
fn the_hash_changes_with_what_a_script_could_load() {
    let changes: [(&str, Change); 7] = [
        ("new bytes", |folder| {
            fs::write(folder.join("util.sh"), "evil\n").unwrap();
        }),
        ("a new file", |folder| {
            fs::write(folder.join("other.sh"), "true\n").unwrap();
        }),
        ("a file that is gone", |folder| {
            fs::remove_file(folder.join("util.sh")).unwrap();
        }),
        ("a named pipe in its place", |folder| {
            fs::remove_file(folder.join("util.sh")).unwrap();
            make_pipe(&folder.join("util.sh"));
        }),
        ("a new link", |folder| {
            symlink("elsewhere.sh", folder.join("link.sh")).unwrap();
        }),
        ("a new file in a folder", |folder| {
            fs::write(folder.join("lib/planted.sh"), "true\n").unwrap();
        }),
        ("other permissions", |folder| {
            let executable = Permissions::from_mode(0o755);
            fs::set_permissions(folder.join("util.sh"), executable).unwrap();
        }),
    ];
    for (name, change) in changes {
        let workspace = with_a_script();
        fs::create_dir(workspace.join("lib")).unwrap();
        fs::set_permissions(workspace.join("util.sh"), Permissions::from_mode(0o644)).unwrap();
        let writable = [workspace.clone()];
        let before = beside(&workspace, &writable, (0, 0));
        assert_eq!(beside(&workspace, &writable, (0, 0)), before, "{name}");
        next_time_of_change(&workspace.join("lib"));
        change(&workspace);
        assert_ne!(beside(&workspace, &writable, (0, 0)), before, "{name}");
    }
}

#[test]
fn a_file_written_anew_with_its_bytes_and_a_change_in_the_folder_of_git_keep_the_hash() {
    let workspace = with_a_script();
    fs::create_dir(workspace.join(".git")).unwrap();
    let writable = [workspace.clone()];
    let before = beside(&workspace, &writable, (0, 0));
    next_time_of_change(&workspace.join(".git"));
    fs::write(workspace.join("util.sh"), "true\n").unwrap();
    fs::write(workspace.join(".git/index.lock"), "").unwrap();
    assert_eq!(beside(&workspace, &writable, (0, 0)), before);
}

#[test]
fn a_file_that_a_command_cannot_write_does_not_count() {
    let workspace = with_a_script();
    let writable = [workspace.join("run.sh")];
    let before = beside(&workspace, &writable, (0, 0));
    fs::write(workspace.join("util.sh"), "evil\n").unwrap();
    assert_eq!(beside(&workspace, &writable, (0, 0)), before);
}

#[test]
fn a_file_that_did_not_change_in_the_session_or_is_too_large_counts_with_its_time() {
    let workspace = with_a_script();
    let writable = [workspace.clone()];
    let large = File::create(workspace.join("large.bin")).unwrap();
    large.set_len(MOST_BYTES_HASHED + 1).unwrap();
    for since in [(i64::MAX, 0), (0, 0)] {
        let before = beside(&workspace, &writable, since);
        next_time_of_change(&workspace.join("large.bin"));
        // The same length again gives the file a new time and no other bytes.
        large.set_len(MOST_BYTES_HASHED).unwrap();
        large.set_len(MOST_BYTES_HASHED + 1).unwrap();
        assert_ne!(beside(&workspace, &writable, since), before);
    }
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
        beside_sha256(&request),
        Err("~/run.sh starts with ~".to_owned())
    );
}
