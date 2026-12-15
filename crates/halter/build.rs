//! Records the git commit the binary is built from, and whether its source differed from that commit.
//!
//! The commit and the dirty flag go into every run manifest, and an experiment is credited to the
//! code they name. A stale value would credit a result to the wrong code, so this script tells
//! Cargo about every file that can change them, including the other crates' source folders.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Everything that goes into the binary, relative to the workspace root. The dirty flag covers
/// these paths, and a change to any of them runs this script again. `crates` is one entry
/// because the workspace takes in every folder under it.
const SOURCE_PATHS: [&str; 5] = [
    "crates",
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    ".cargo",
];

/// Where the source came from, as far as this build can tell.
struct Source {
    commit: String,
    dirty: bool,
}

fn main() {
    let package_dir = PathBuf::from(
        env::var("CARGO_MANIFEST_DIR")
            .expect("Cargo always sets CARGO_MANIFEST_DIR for a build script"),
    );
    // Checked first: a published package unpacked inside someone else's git checkout would
    // otherwise report that checkout's commit.
    let source = packaged_source(&package_dir)
        .or_else(|| git_source(&package_dir))
        .unwrap_or_else(unknown_source);
    println!("cargo::rustc-env=HALTER_COMMIT={}", source.commit);
    println!("cargo::rustc-env=HALTER_DIRTY={}", source.dirty);
}

/// Reads the commit from the file `cargo package` writes into a published crate.
///
/// Gives nothing when the file is missing or unreadable, and the build then asks git, or reports
/// an unknown commit with the dirty flag set. Neither fallback can make a build look clean.
fn packaged_source(package_dir: &Path) -> Option<Source> {
    let path = package_dir.join(".cargo_vcs_info.json");
    let text = fs::read_to_string(&path).ok()?;
    println!("cargo::rerun-if-changed={}", path.display());
    let info: serde_json::Value = serde_json::from_str(&text).ok()?;
    let commit = info["git"]["sha1"].as_str()?.to_owned();
    // `cargo package` writes "dirty" only when it packaged uncommitted changes.
    let dirty = info["git"]["dirty"].as_bool().unwrap_or(false);
    Some(Source { commit, dirty })
}

/// Asks git for the commit and for uncommitted changes under the source paths.
///
/// Gives nothing when git is missing or fails, with the same safe fallback as above.
fn git_source(package_dir: &Path) -> Option<Source> {
    let root = package_dir.parent()?.parent()?;
    let top_level = git(root, &["rev-parse", "--show-toplevel"])?;
    // A different top level means this source sits inside another project's repository.
    if fs::canonicalize(top_level).ok()? != fs::canonicalize(root).ok()? {
        return None;
    }
    watch_git_state(root);
    for path in SOURCE_PATHS {
        watch_if_present(&root.join(path));
    }

    let commit = git(root, &["rev-parse", "HEAD"])?;
    // Set explicitly, so a user's git settings cannot hide a new file that is not committed.
    let mut status_args = vec![
        "status",
        "--porcelain",
        "--untracked-files=normal",
        "--ignore-submodules=none",
        "--",
    ];
    status_args.extend(SOURCE_PATHS);
    let dirty = !git(root, &status_args)?.is_empty();
    Some(Source { commit, dirty })
}

/// Tells Cargo to run this script again when HEAD moves to another commit.
fn watch_git_state(root: &Path) {
    // HEAD changes when the checkout moves to another branch, or, when it is detached, to another
    // commit. A commit on a branch rewrites that branch's file under refs/heads, or creates one
    // there if the branch had been packed into packed-refs. Cargo scans a watched folder for any
    // changed or new file, so watching refs/heads covers both. A repository that keeps its refs
    // in the newer reftable format writes every commit under reftable instead.
    for name in ["HEAD", "refs/heads", "packed-refs", "reftable"] {
        // git gives the path relative to `root`, or absolute for a linked worktree.
        if let Some(path) = git(root, &["rev-parse", "--git-path", name]) {
            watch_if_present(&root.join(path));
        }
    }
}

/// Tells Cargo to run this script again when `path` changes, if it exists.
fn watch_if_present(path: &Path) {
    // Cargo runs the script on every build while a watched path is missing.
    if path.exists() {
        println!("cargo::rerun-if-changed={}", path.display());
    }
}

/// The source of a build with neither git nor packaging information.
fn unknown_source() -> Source {
    // Nothing shows that the source matches a commit, so the build cannot claim to be clean.
    Source {
        commit: "unknown".to_owned(),
        dirty: true,
    }
}

/// Runs git in `dir` and returns its trimmed output, or nothing if git is missing or fails.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
}
