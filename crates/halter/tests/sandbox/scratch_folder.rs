//! Where a test that starts a sandbox puts its scratch folder.

use std::fs;
use std::path::{Path, PathBuf};

/// How many bytes the path of a scratch folder has at least. It is as long on a machine where the
/// source lies in a folder with a short path as on GitHub's, `/home/runner/work/halter/halter`: a
/// path that is too long, such as a socket's, which may take 107 bytes, then fails on both.
const PATH_BYTES: usize = 72;

/// The path for the scratch folder `name`: in the build's own temporary folder, unless that lies
/// under `/tmp`, as it does when the source is copied there to be built. The sandbox shows the
/// session's temporary folder at `/tmp`, so a path under the real `/tmp` would mean something else
/// inside it.
///
/// Cargo makes the build's temporary folder only when it compiles the test, so one that was removed
/// since is made again.
pub(crate) fn scratch_folder(name: &str) -> PathBuf {
    let build = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let parent = if build.starts_with("/tmp") {
        Path::new("/var/tmp")
    } else {
        build
    };
    fs::create_dir_all(parent).expect("the build's folder is writable");
    let name_bytes = PATH_BYTES.saturating_sub(parent.as_os_str().len() + 1);
    parent.join(format!("{name:-<name_bytes$}"))
}
