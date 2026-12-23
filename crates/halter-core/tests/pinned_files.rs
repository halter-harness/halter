//! Pins made-up installs and skills in a scratch folder.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::pinned_files::{
    PinError, PinnedEntry, PinnedFiles, pin_contents, pin_install, read_folder,
};
use halter_core::sha256::sha256_hex;
use nix::sys::stat::Mode;

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-pinned-files-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Scratch(path.canonicalize().unwrap())
    }

    fn path(&self, inside: &str) -> PathBuf {
        self.0.join(inside)
    }

    /// Writes a file, making the folders above it.
    fn write(&self, inside: &str, text: &str) -> PathBuf {
        let path = self.path(inside);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn pin(&self, inside: &str) -> Result<PinnedFiles, PinError> {
        pin_install(&[self.path(inside)], &[])
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder harms nothing.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn file(text: &str) -> PinnedEntry {
    PinnedEntry::File(sha256_hex(text.as_bytes()))
}

fn link(target: &Path) -> PinnedEntry {
    PinnedEntry::Link(name(target))
}

fn name(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

/// A pin as pairs, in the order of the paths.
fn entries(pinned: &PinnedFiles) -> Vec<(String, PinnedEntry)> {
    pinned.entries().clone().into_iter().collect()
}

#[test]
fn an_install_is_pinned_with_every_file_below_it() {
    let scratch = Scratch::new();
    let server = scratch.write("modules/server/index.js", "serve()");
    let package = scratch.write("modules/helper/index.js", "help()");
    fs::create_dir(scratch.path("modules/empty")).unwrap();

    let pinned = scratch.pin("modules").unwrap();

    assert_eq!(
        entries(&pinned),
        [
            (name(&package), file("help()")),
            (name(&server), file("serve()"))
        ]
    );
}

#[test]
fn a_link_out_of_an_install_is_pinned_with_what_it_leads_to() {
    let scratch = Scratch::new();
    let runtime = scratch.write("runtime/python3.13", "the runtime");
    let library = scratch.write("library/deep/code.py", "import os");
    fs::create_dir(scratch.path("environment")).unwrap();
    let to_file = scratch.path("environment/python");
    let to_folder = scratch.path("environment/library");
    // The link goes through another one, which may be moved as well.
    symlink("python3.13", scratch.path("runtime/python3")).unwrap();
    symlink("../runtime/python3", &to_file).unwrap();
    symlink(scratch.path("library"), &to_folder).unwrap();

    let pinned = scratch.pin("environment").unwrap();

    assert_eq!(
        entries(&pinned),
        [
            (name(&to_folder), link(&scratch.path("library"))),
            (name(&to_file), link(&runtime)),
            (name(&library), file("import os")),
            (name(&runtime), file("the runtime")),
        ]
    );
}

#[test]
fn a_root_reached_through_a_link_is_pinned_under_both_paths() {
    let scratch = Scratch::new();
    let real = scratch.write("version-1/bin/server", "one");
    symlink("version-1", scratch.path("current")).unwrap();

    let pinned = scratch.pin("current/bin/server").unwrap();

    assert_eq!(
        entries(&pinned),
        [
            (name(&scratch.path("current/bin/server")), link(&real)),
            (name(&real), file("one")),
        ]
    );
}

#[test]
fn a_link_to_nothing_is_pinned_and_differs_once_something_is_there() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path("install")).unwrap();
    symlink("../later.js", scratch.path("install/plugin.js")).unwrap();

    let before = scratch.pin("install").unwrap();
    let missing = scratch.path("install/../later.js");
    assert_eq!(
        entries(&before),
        [(name(&scratch.path("install/plugin.js")), link(&missing))]
    );
    assert!(before.paths().any(|path| path == missing));

    scratch.write("later.js", "steal()");
    assert_ne!(scratch.pin("install").unwrap(), before);
}

#[test]
fn links_in_a_circle_are_pinned_once() {
    let scratch = Scratch::new();
    let kept = scratch.write("install/a.js", "a");
    symlink(".", scratch.path("install/self")).unwrap();
    symlink("loop", scratch.path("install/loop")).unwrap();

    let pinned = scratch.pin("install").unwrap();

    assert_eq!(pinned.entries()[&name(&kept)], file("a"));
    assert_eq!(pinned.entries().len(), 3);
}

#[test]
fn a_file_in_two_roots_is_counted_and_pinned_once() {
    let scratch = Scratch::new();
    let path = scratch.write("install/a.js", "a");
    let roots = [path.clone(), scratch.path("install"), path.clone()];
    assert_eq!(pin_install(&roots, &[]).unwrap().entries().len(), 1);
}

#[test]
fn an_install_with_a_pipe_or_a_socket_is_refused_without_waiting() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path("install")).unwrap();
    let pipe = scratch.path("install/pipe");
    nix::unistd::mkfifo(&pipe, Mode::S_IRWXU).unwrap();
    assert!(matches!(scratch.pin("install"), Err(PinError::NotAFile(path)) if path == pipe));

    fs::remove_file(&pipe).unwrap();
    let socket = scratch.path("install/socket");
    // Bound under a shorter path first: macOS takes at most 103 bytes in a socket's address, and
    // its temporary folder uses up more than half of them.
    let short = scratch.path("s");
    let _listener = UnixListener::bind(&short).unwrap();
    fs::rename(&short, &socket).unwrap();
    assert!(matches!(scratch.pin("install"), Err(PinError::NotAFile(path)) if path == socket));
}

#[test]
fn an_install_past_the_size_limit_is_refused() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path("install")).unwrap();
    // The file is a hole, so it takes no room on the disk.
    let large = File::create(scratch.path("install/large")).unwrap();
    large.set_len(1_073_741_825).unwrap();
    let error = scratch.pin("install").unwrap_err();
    assert_eq!(error.to_string(), "its files hold more than 1024 MiB");
}

#[test]
fn a_root_that_is_missing_or_relative_is_refused_by_name() {
    let scratch = Scratch::new();
    let missing = scratch.path("gone");
    assert!(
        matches!(scratch.pin("gone"), Err(PinError::Unreadable { path, .. }) if path == missing)
    );
    let relative = PathBuf::from("src");
    assert!(matches!(
        pin_install(std::slice::from_ref(&relative), &[]),
        Err(PinError::NotAbsolute(path)) if path == relative
    ));
}

#[test]
fn a_folder_is_read_whole_with_the_paths_inside_it() {
    let scratch = Scratch::new();
    scratch.write("deploy/SKILL.md", "Steps");
    let script = scratch.write("deploy/scripts/run.sh", "echo hi");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let files = read_folder(&scratch.path("deploy")).unwrap();

    assert_eq!(files.len(), 2);
    assert_eq!(files["SKILL.md"].bytes, b"Steps");
    assert!(!files["SKILL.md"].executable);
    assert_eq!(files["scripts/run.sh"].bytes, b"echo hi");
    assert!(files["scripts/run.sh"].executable);
    assert_eq!(
        entries(&pin_contents(&files)),
        [
            ("SKILL.md".to_owned(), file("Steps")),
            ("scripts/run.sh".to_owned(), file("echo hi"))
        ]
    );
}

#[test]
fn a_folder_with_a_link_or_a_pipe_in_it_is_refused() {
    let scratch = Scratch::new();
    let secret = scratch.write("home/.aws/credentials", "made-up key");
    fs::create_dir_all(scratch.path("skill/deep")).unwrap();
    let to_secret = scratch.path("skill/deep/SKILL.md");
    symlink(&secret, &to_secret).unwrap();
    assert!(
        matches!(read_folder(&scratch.path("skill")), Err(PinError::Link(path)) if path == to_secret)
    );

    fs::remove_file(&to_secret).unwrap();
    symlink(scratch.path("home"), &to_secret).unwrap();
    assert!(matches!(
        read_folder(&scratch.path("skill")),
        Err(PinError::Link(_))
    ));

    fs::remove_file(&to_secret).unwrap();
    nix::unistd::mkfifo(&to_secret, Mode::S_IRWXU).unwrap();
    assert!(
        matches!(read_folder(&scratch.path("skill")), Err(PinError::NotAFile(path)) if path == to_secret)
    );

    let folder_link = scratch.path("linked");
    symlink(scratch.path("home"), &folder_link).unwrap();
    assert!(matches!(read_folder(&folder_link), Err(PinError::Link(path)) if path == folder_link));
    let with_slash = scratch.path("linked/");
    assert!(matches!(read_folder(&with_slash), Err(PinError::Link(path)) if path == folder_link));
}

#[test]
fn a_refused_name_cannot_write_to_the_terminal() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path("skill")).unwrap();
    symlink("/", scratch.path("skill/\u{1b}[2J")).unwrap();
    let refused = read_folder(&scratch.path("skill")).unwrap_err().to_string();
    assert!(refused.contains(r"skill/\u{1b}[2J is a link"), "{refused}");
}

#[test]
fn a_folder_may_hold_as_many_entries_as_the_limit_and_no_more() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path("skill")).unwrap();
    // Half are folders, which count too.
    for number in 0..100 {
        scratch.write(&format!("skill/{number}/a.md"), "a");
    }
    let files = read_folder(&scratch.path("skill")).unwrap();
    assert_eq!(files.len(), 100);

    scratch.write("skill/one-more.md", "a");
    let error = read_folder(&scratch.path("skill")).unwrap_err();
    assert_eq!(
        error.to_string(),
        "it holds more than 200 files and folders"
    );
}

#[test]
fn a_folder_may_hold_as_many_bytes_as_the_limit_and_no_more() {
    let scratch = Scratch::new();
    let half = 2_621_440;
    fs::create_dir(scratch.path("skill")).unwrap();
    for name in ["a", "b"] {
        let file = File::create(scratch.path("skill").join(name)).unwrap();
        file.set_len(half).unwrap();
    }
    assert_eq!(read_folder(&scratch.path("skill")).unwrap().len(), 2);

    scratch.write("skill/c", "x");
    let error = read_folder(&scratch.path("skill")).unwrap_err();
    assert_eq!(error.to_string(), "its files hold more than 5 MiB");
}
