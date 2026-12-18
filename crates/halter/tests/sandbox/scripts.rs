//! Script files read inside the sandbox: a link to a hidden file gives nothing there, while the
//! same read with no sandbox gives the file.

use std::fs;

use halter_core::sha256::sha256_hex;
use halter_core::tool::script_read::ReadScripts;
use halter_core::tool::shell::Shell;

use crate::support::{SECRET, Scratch, within_3_seconds};

/// Reads `paths` with `shell`, which may write in the workspace and the home folder, listing
/// every file beside them as changed.
async fn read(scratch: &Scratch, shell: Shell, paths: &[&str]) -> Result<ReadScripts, String> {
    let shell = shell.writing_only_in(vec![scratch.path("work"), scratch.path("home")]);
    let paths = paths.iter().map(|path| (*path).to_owned()).collect();
    within_3_seconds(shell.read_scripts(&scratch.path("work"), paths, (0, 0))).await
}

#[tokio::test]
async fn a_script_file_in_the_workspace_is_read_in_the_sandbox() {
    let scratch = Scratch::new();
    fs::write(scratch.path("work/run.sh"), "echo hi\n").unwrap();
    fs::write(scratch.path("work/helper.py"), "x = 1\n").unwrap();
    let read = read(&scratch, scratch.sandboxed(), &["./run.sh", "./missing.sh"])
        .await
        .expect("the files are read");
    assert_eq!(read.files.len(), 1);
    assert_eq!(read.files[0].path, "run.sh");
    assert_eq!(read.files[0].sha256, sha256_hex(b"echo hi\n"));
    assert!(
        read.changed_beside.contains(&"helper.py".to_owned()),
        "{read:?}"
    );
}

#[tokio::test]
async fn a_script_file_linked_to_a_hidden_file_gives_nothing_in_the_sandbox() {
    let link_to_key = |scratch: &Scratch| {
        std::os::unix::fs::symlink(
            scratch.path("home/.ssh/id_test"),
            scratch.path("work/run.sh"),
        )
        .unwrap();
    };
    let plain = Scratch::new();
    link_to_key(&plain);
    let read_plainly = read(&plain, plain.unsandboxed(), &["./run.sh"])
        .await
        .expect("the file is read");
    assert_eq!(read_plainly.files.len(), 1, "without the sandbox");
    assert_eq!(read_plainly.files[0].sha256, sha256_hex(SECRET.as_bytes()));

    let scratch = Scratch::new();
    link_to_key(&scratch);
    // The sandbox hides the file, or refuses to open it, and either way its bytes stay out.
    let read_in_sandbox = read(&scratch, scratch.sandboxed(), &["./run.sh"]).await;
    assert!(
        matches!(&read_in_sandbox, Ok(read) if read.files.is_empty())
            || matches!(&read_in_sandbox, Err(problem) if !problem.contains(SECRET)),
        "{read_in_sandbox:?}"
    );
}
