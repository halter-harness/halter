//! Reads a workspace's AGENTS.md the way a new session does.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::project_instructions::{MAX_INSTRUCTIONS_BYTES, ProjectInstructions, read};

/// A folder under the system's temporary folder, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-instructions-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).expect("the temporary folder is writable");
        Scratch(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, text: &[u8]) {
        fs::write(self.0.join("AGENTS.md"), text).expect("the scratch folder is writable");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A drop cannot report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn reason(read: Option<ProjectInstructions>) -> String {
    match read {
        Some(ProjectInstructions::NotUsed { reason }) => reason,
        other => panic!("expected the file to be left unused, got {other:?}"),
    }
}

#[test]
fn a_workspace_with_no_file_has_no_instructions() {
    let scratch = Scratch::new();

    assert_eq!(read(scratch.path()), None);
}

#[test]
fn the_file_is_read_whole_with_its_hash() {
    let scratch = Scratch::new();
    scratch.write(b"Run the tests with make test.\n");

    let read = read(scratch.path());

    assert_eq!(
        read,
        Some(ProjectInstructions::Read {
            text: "Run the tests with make test.\n".to_owned(),
            // The SHA-256 of the text above.
            sha256: "257b3b8e3149ab23c058bf99b2325e93d5b0226e9d35e88835aeecc104c0a152".to_owned(),
            bytes_cut: 0,
        })
    );
}

#[test]
fn a_link_is_refused_and_its_target_never_read() {
    let scratch = Scratch::new();
    let target = scratch.path().join("secret.txt");
    fs::write(&target, "a made-up secret").unwrap();
    std::os::unix::fs::symlink(&target, scratch.path().join("AGENTS.md")).unwrap();

    let reason = reason(read(scratch.path()));

    assert!(reason.contains("link"), "{reason}");
    assert!(!reason.contains("made-up secret"), "{reason}");
}

#[test]
fn a_folder_with_the_name_is_not_used() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.path().join("AGENTS.md")).unwrap();

    assert_eq!(reason(read(scratch.path())), "it is not a regular file");
}

#[test]
fn a_file_that_is_not_utf8_is_not_used() {
    let scratch = Scratch::new();
    scratch.write(b"caf\xe9\n");

    assert_eq!(reason(read(scratch.path())), "it is not UTF-8 text");
}

#[test]
fn a_long_file_is_cut_at_the_last_line_end_within_the_limit() {
    let scratch = Scratch::new();
    let whole: String = (1..=5_000)
        .flat_map(|number| ["rule ".to_owned(), number.to_string(), "\n".to_owned()])
        .collect();
    assert!(whole.len() > MAX_INSTRUCTIONS_BYTES);
    scratch.write(whole.as_bytes());

    let Some(ProjectInstructions::Read {
        text, bytes_cut, ..
    }) = read(scratch.path())
    else {
        panic!("the file should be read");
    };

    assert!(text.len() <= MAX_INSTRUCTIONS_BYTES);
    assert!(text.ends_with('\n'));
    assert!(whole.starts_with(&text));
    // The next line would not have fit.
    let next_line_end = whole[text.len()..].find('\n').unwrap() + 1;
    assert!(text.len() + next_line_end > MAX_INSTRUCTIONS_BYTES);
    assert_eq!(bytes_cut, (whole.len() - text.len()) as u64);
}

#[test]
fn a_file_of_exactly_the_limit_is_kept_whole() {
    let scratch = Scratch::new();
    // A line end before the end, so a limit off by one would cut the last line.
    let whole = format!("x\n{}", "y".repeat(MAX_INSTRUCTIONS_BYTES - 2));
    scratch.write(whole.as_bytes());

    let Some(ProjectInstructions::Read {
        text, bytes_cut, ..
    }) = read(scratch.path())
    else {
        panic!("the file should be read");
    };

    assert_eq!(text, whole);
    assert_eq!(bytes_cut, 0);
}

#[test]
fn a_long_file_with_no_line_end_is_cut_at_a_whole_character() {
    let scratch = Scratch::new();
    // "é" is two bytes, so the limit falls inside one.
    let whole = format!("a{}", "é".repeat(MAX_INSTRUCTIONS_BYTES));
    scratch.write(whole.as_bytes());

    let Some(ProjectInstructions::Read {
        text, bytes_cut, ..
    }) = read(scratch.path())
    else {
        panic!("the file should be read");
    };

    assert_eq!(text.len(), MAX_INSTRUCTIONS_BYTES - 1);
    assert_eq!(bytes_cut, (whole.len() - text.len()) as u64);
}

#[test]
fn a_file_that_cannot_be_looked_at_is_reported() {
    let scratch = Scratch::new();
    // A workspace path that is a file makes looking for AGENTS.md inside it fail.
    let not_a_folder = scratch.path().join("plain.txt");
    fs::write(&not_a_folder, "x").unwrap();

    let reason = reason(read(&not_a_folder));

    assert!(reason.starts_with("it could not be read: "), "{reason}");
}

#[test]
fn a_long_file_with_a_bad_byte_and_no_line_end_is_not_used() {
    let scratch = Scratch::new();
    let mut whole = b"a\xff".to_vec();
    whole.extend(std::iter::repeat_n(b'b', MAX_INSTRUCTIONS_BYTES));
    scratch.write(&whole);

    assert_eq!(reason(read(scratch.path())), "it is not UTF-8 text");
}

#[test]
fn a_named_pipe_is_not_read() {
    let scratch = Scratch::new();
    let made = std::process::Command::new("mkfifo")
        .arg(scratch.path().join("AGENTS.md"))
        .status()
        .unwrap();
    assert!(made.success());

    assert_eq!(reason(read(scratch.path())), "it is not a regular file");
}
