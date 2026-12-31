//! Tests for reading the script files a questioned command runs.

use std::fs;
use std::ops::Deref;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::approval::ScriptFile;
use halter_core::sha256::sha256_hex;
use halter_core::tool::script_read::{
    CHANGED_BESIDE, LARGEST_SCRIPT, ReadScript, ScriptRequest, read_as_shown, read_scripts,
};

const NONE: [ReadScript; 0] = [];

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
        "halter-script-read-test-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    );
    let path = std::env::temp_dir().join(name);
    fs::create_dir_all(&path).expect("the temporary folder is writable");
    Folder(path.canonicalize().expect("the folder was just made"))
}

fn request(workspace: &Path, paths: &[&str], writable: Option<Vec<PathBuf>>) -> ScriptRequest {
    ScriptRequest {
        workspace: workspace.to_path_buf(),
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        writable,
        changed_since: (0, 0),
    }
}

/// The script files `request` reads.
fn files(request: &ScriptRequest) -> Result<Vec<ReadScript>, String> {
    read_scripts(request).map(|read| read.files)
}

#[test]
fn a_file_is_read_with_its_size_and_hash() {
    let workspace = folder();
    fs::create_dir(workspace.join("scripts")).unwrap();
    fs::write(workspace.join("scripts/run.sh"), "echo hi\n").unwrap();
    let read = files(&request(
        &workspace,
        &["./scripts/run.sh"],
        Some(vec![workspace.clone()]),
    ))
    .expect("the files are read");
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
    let read = files(&request(
        &workspace,
        &["./missing.sh", "bin"],
        Some(vec![workspace.clone()]),
    ))
    .expect("the files are read");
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
        files(&request(&workspace, &[path], only_workspace)).expect("the files are read"),
        NONE
    );
    let both = Some(vec![workspace.clone(), elsewhere.clone()]);
    let read = files(&request(&workspace, &[path], both)).expect("the files are read");
    assert_eq!(read[0].path, path);
}

#[test]
fn a_link_is_followed_and_two_paths_to_one_file_give_it_once() {
    let workspace = folder();
    fs::write(workspace.join("real.sh"), "true\n").unwrap();
    symlink(workspace.join("real.sh"), workspace.join("link.sh")).unwrap();
    let read = files(&request(
        &workspace,
        &["./link.sh", "real.sh"],
        Some(vec![workspace.clone()]),
    ))
    .expect("the files are read");
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].path, "real.sh");
}

#[test]
fn a_link_out_of_the_writable_folders_gives_nothing() {
    let workspace = folder();
    let elsewhere = folder();
    fs::write(elsewhere.join("tool.sh"), "true\n").unwrap();
    symlink(elsewhere.join("tool.sh"), workspace.join("tool.sh")).unwrap();
    let read = files(&request(
        &workspace,
        &["./tool.sh"],
        Some(vec![workspace.clone()]),
    ))
    .expect("the files are read");
    assert_eq!(read, NONE);
}

#[test]
fn with_no_folders_given_a_file_in_a_folder_one_may_write_is_read() {
    let workspace = folder();
    fs::write(workspace.join("mine.sh"), "true\n").unwrap();
    let read = files(&request(&workspace, &["./mine.sh"], None)).expect("the files are read");
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].path, "mine.sh");
}

#[test]
fn a_named_pipe_fails_the_read_and_is_never_opened() {
    let workspace = folder();
    let made = Command::new("mkfifo")
        .arg(workspace.join("run.sh"))
        .status()
        .expect("mkfifo starts");
    assert!(made.success());
    // Opening the pipe to read would wait for a writer that never comes.
    let read = files(&request(
        &workspace,
        &["./run.sh"],
        Some(vec![workspace.clone()]),
    ));
    assert_eq!(read, Err("run.sh is a named pipe".to_owned()));
}

#[test]
fn a_file_that_cant_be_read_whole_fails_the_read() {
    let workspace = folder();
    let only_workspace = || Some(vec![workspace.clone()]);
    let tilde = files(&request(&workspace, &["~/deploy.sh"], only_workspace()));
    assert_eq!(tilde, Err("~/deploy.sh starts with ~".to_owned()));

    let big = fs::File::create(workspace.join("big.sh")).unwrap();
    big.set_len(LARGEST_SCRIPT + 1).unwrap();
    let too_large = files(&request(&workspace, &["./big.sh"], only_workspace()));
    assert_eq!(too_large, Err("big.sh is larger than 64 MiB".to_owned()));
    big.set_len(LARGEST_SCRIPT).unwrap();
    let largest = files(&request(&workspace, &["./big.sh"], only_workspace()));
    assert_eq!(largest.map(|read| read[0].size), Ok(LARGEST_SCRIPT));
}

// macOS file systems refuse a name that is not UTF-8, so only Linux can make one.
#[cfg(target_os = "linux")]
#[test]
fn a_path_that_is_not_utf8_fails_the_read() {
    let workspace = folder();
    let odd_name = workspace
        .join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"run-\xff.sh"));
    fs::write(&odd_name, "true\n").unwrap();
    symlink(&odd_name, workspace.join("run.sh")).unwrap();
    let not_utf8 = files(&request(
        &workspace,
        &["./run.sh"],
        Some(vec![workspace.clone()]),
    ));
    assert_eq!(
        not_utf8,
        Err("the path of ./run.sh is not UTF-8".to_owned())
    );
}

#[test]
fn files_and_folders_beside_a_script_that_changed_since_the_start_are_listed() {
    let workspace = folder();
    let elsewhere = folder();
    fs::create_dir_all(workspace.join("scripts/sub")).unwrap();
    fs::write(workspace.join("scripts/run.py"), "import util\n").unwrap();
    fs::write(workspace.join("scripts/util.py"), "x = 1\n").unwrap();
    fs::write(workspace.join("scripts/sub/deep.py"), "y = 2\n").unwrap();
    fs::write(elsewhere.join("planted.py"), "z = 3\n").unwrap();
    symlink(
        elsewhere.join("planted.py"),
        workspace.join("scripts/link.py"),
    )
    .unwrap();
    let made = Command::new("mkfifo")
        .arg(workspace.join("scripts/pipe.py"))
        .status();
    assert!(made.expect("mkfifo starts").success());
    fs::write(workspace.join("top.py"), "w = 4\n").unwrap();
    let mut asked = request(
        &workspace,
        &["scripts/run.py"],
        Some(vec![workspace.clone()]),
    );

    let read = read_scripts(&asked).expect("the files are read");
    // A package planted beside the script shows as its folder.
    assert_eq!(
        read.changed_beside,
        ["scripts/pipe.py", "scripts/sub/", "scripts/util.py"]
    );
    assert_eq!(read.more_changed_beside, 0);

    asked.changed_since = (i64::MAX, 0);
    let read = read_scripts(&asked).expect("the files are read");
    assert_eq!(read.changed_beside, Vec::<String>::new());
}

#[test]
fn an_empty_folder_the_sandbox_put_beside_a_script_is_not_listed() {
    let workspace = folder();
    fs::write(workspace.join("run.py"), "import util\n").unwrap();
    for name in [".git", ".halter", "empty", "sub/.halter"] {
        fs::create_dir_all(workspace.join(name)).unwrap();
    }
    fs::write(workspace.join("sub/run.py"), "import util\n").unwrap();
    let asked = request(
        &workspace,
        &["run.py", "sub/run.py"],
        Some(vec![workspace.clone()]),
    );

    let read = read_scripts(&asked).expect("the files are read");
    assert_eq!(read.changed_beside, ["empty/", "sub/", "sub/.halter/"]);

    fs::write(workspace.join(".halter/policy.toml"), "").unwrap();
    let read = read_scripts(&asked).expect("the files are read");
    assert_eq!(
        read.changed_beside,
        [".halter/", "empty/", "sub/", "sub/.halter/"]
    );
}

#[test]
fn at_most_five_files_beside_are_listed_in_order_and_none_outside_the_writable_folders() {
    let workspace = folder();
    for name in ["f.sh", "e.sh", "d.sh", "c.sh", "b.sh", "a.sh", "run.sh"] {
        fs::write(workspace.join(name), "true\n").unwrap();
    }
    let read = read_scripts(&request(
        &workspace,
        &["./run.sh"],
        Some(vec![workspace.clone()]),
    ))
    .expect("the files are read");
    assert_eq!(read.changed_beside.len(), CHANGED_BESIDE);
    assert_eq!(
        read.changed_beside,
        ["a.sh", "b.sh", "c.sh", "d.sh", "e.sh"]
    );
    assert_eq!(read.more_changed_beside, 1);

    let elsewhere = folder();
    fs::write(elsewhere.join("tool.sh"), "true\n").unwrap();
    fs::write(elsewhere.join("beside.sh"), "true\n").unwrap();
    let tool = elsewhere.join("tool.sh");
    let mut asked = request(
        &workspace,
        &[tool.to_str().unwrap()],
        Some(vec![workspace.clone(), elsewhere.clone()]),
    );
    let read = read_scripts(&asked).expect("the files are read");
    assert_eq!(
        read.changed_beside,
        [elsewhere.join("beside.sh").to_str().unwrap()]
    );
    // A file beside counts only where a command could have written it.
    asked.writable = Some(vec![workspace.clone(), tool.clone()]);
    let read = read_scripts(&asked).expect("the files are read");
    assert_eq!(read.changed_beside, Vec::<String>::new());
}

/// The script file at `path` as a question about `bytes` would show it.
fn shown(path: &str, bytes: &[u8]) -> ScriptFile {
    ScriptFile {
        path: path.to_owned(),
        size: bytes.len() as u64,
        sha256: sha256_hex(bytes),
        changed_in_session: true,
    }
}

#[test]
fn a_script_is_read_back_only_while_it_holds_the_bytes_shown() {
    let workspace = folder();
    fs::write(workspace.join("run.sh"), "echo hi\n").unwrap();
    assert_eq!(
        read_as_shown(&workspace, &shown("run.sh", b"echo hi\n")),
        Some(b"echo hi\n".to_vec())
    );
    // The same size with other bytes, and another size.
    assert_eq!(
        read_as_shown(&workspace, &shown("run.sh", b"echo no\n")),
        None
    );
    assert_eq!(
        read_as_shown(&workspace, &shown("run.sh", b"echo hi")),
        None
    );
    assert_eq!(
        read_as_shown(&workspace, &shown("gone.sh", b"echo hi\n")),
        None
    );
}

#[test]
fn a_link_a_folder_or_a_named_pipe_is_never_read_back() {
    let workspace = folder();
    fs::write(workspace.join("real.sh"), "true\n").unwrap();
    symlink(workspace.join("real.sh"), workspace.join("link.sh")).unwrap();
    fs::create_dir(workspace.join("bin")).unwrap();
    let made = Command::new("mkfifo")
        .arg(workspace.join("pipe.sh"))
        .status()
        .expect("mkfifo starts");
    assert!(made.success());
    assert_eq!(
        read_as_shown(&workspace, &shown("link.sh", b"true\n")),
        None
    );
    assert_eq!(read_as_shown(&workspace, &shown("bin", b"")), None);
    // Opening the pipe to read would wait for a writer that never comes.
    assert_eq!(read_as_shown(&workspace, &shown("pipe.sh", b"")), None);
}
