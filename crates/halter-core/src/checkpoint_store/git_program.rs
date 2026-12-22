//! Finds the git program Halter runs, and checks that its version is new enough.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::checkpoint_store::StoreError;

/// The oldest git Halter uses. 2.36 is the first that flushes many files in one batch, and
/// the versions from there up to 2.39.0 can be made to write outside their memory by a
/// `.gitattributes` file, which any command can put in the workspace (CVE-2022-23521).
const NEEDED: GitVersion = GitVersion {
    major: 2,
    minor: 39,
    patch: 1,
};

/// A git version, as far as Halter compares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct GitVersion {
    major: u32,
    minor: u32,
    patch: u32,
}

/// The git program in the first system folder that has one.
///
/// A git earlier on `PATH` or in the workspace is never found, since a command could have put
/// it there. On macOS the program is the one inside the developer tools: `/usr/bin/git` there
/// only starts that one, and opens an install window when the tools are missing.
pub fn find_git() -> Result<PathBuf, StoreError> {
    let candidates = candidates();
    first_file(&candidates).ok_or_else(|| missing(&candidates))
}

/// The version of the git at `program`, such as `2.43.0`. Fails when it is too old to use, when
/// it cannot run, or when it does not say its version.
pub fn usable_version(program: &Path) -> Result<String, StoreError> {
    let printed = Command::new(program)
        .arg("--version")
        .env_clear()
        .output()
        .map_err(|error| StoreError::Failed {
            problem: format!("cannot run {}: {error}", program.display()),
        })?;
    check_version(&String::from_utf8_lossy(&printed.stdout))
}

/// The version in what `git --version` printed, when it is new enough.
fn check_version(printed: &str) -> Result<String, StoreError> {
    let unreadable = || StoreError::Failed {
        problem: format!(
            "git did not say its version: it printed {:?}",
            printed.trim()
        ),
    };
    // Some builds add their own words after the number, such as `2.39.5 (Apple Git-154)`.
    let number = printed
        .strip_prefix("git version ")
        .and_then(|rest| rest.split_whitespace().next())
        .ok_or_else(unreadable)?;
    let version = GitVersion::read(number).ok_or_else(unreadable)?;
    if version < NEEDED {
        return Err(StoreError::GitTooOld {
            found: number.to_owned(),
            needed: format!("{}.{}.{}", NEEDED.major, NEEDED.minor, NEEDED.patch),
        });
    }
    Ok(number.to_owned())
}

impl GitVersion {
    /// Reads the first three numbers. A missing or unreadable third one, as in `2.44.rc1`,
    /// counts as 0.
    fn read(number: &str) -> Option<GitVersion> {
        let mut parts = number.split('.').map(str::parse::<u32>);
        let major = parts.next()?.ok()?;
        let minor = parts.next()?.ok()?;
        let patch = parts.next().and_then(Result::ok).unwrap_or(0);
        Some(GitVersion {
            major,
            minor,
            patch,
        })
    }
}

fn first_file(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|file| file.is_file()).cloned()
}

/// Where git is looked for, in order.
#[cfg(not(target_os = "macos"))]
fn candidates() -> Vec<PathBuf> {
    // Where system packages put it, and where NixOS does.
    ["/usr/bin/git", "/bin/git", "/run/current-system/sw/bin/git"]
        .map(PathBuf::from)
        .to_vec()
}

/// Where git is looked for, in order: the developer folder the user chose with `xcode-select`,
/// then the two the tools are installed in.
#[cfg(target_os = "macos")]
fn candidates() -> Vec<PathBuf> {
    let chosen = std::fs::read_link("/var/db/xcode_select_link").ok();
    chosen
        .into_iter()
        .chain(
            [
                "/Library/Developer/CommandLineTools",
                "/Applications/Xcode.app/Contents/Developer",
            ]
            .map(PathBuf::from),
        )
        .map(|folder| folder.join("usr/bin/git"))
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn missing(candidates: &[PathBuf]) -> StoreError {
    let shown: Vec<String> = candidates
        .iter()
        .map(|file| file.display().to_string())
        .collect();
    StoreError::GitMissing {
        looked_in: shown.join(", "),
    }
}

#[cfg(target_os = "macos")]
fn missing(_candidates: &[PathBuf]) -> StoreError {
    StoreError::DeveloperToolsMissing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn too_old(printed: &str) -> bool {
        matches!(check_version(printed), Err(StoreError::GitTooOld { .. }))
    }

    #[test]
    fn a_version_from_2_39_1_on_is_usable() {
        assert_eq!(
            check_version("git version 2.39.1\n"),
            Ok("2.39.1".to_owned())
        );
        assert_eq!(
            check_version("git version 2.39.5 (Apple Git-154)\n"),
            Ok("2.39.5".to_owned())
        );
        assert_eq!(
            check_version("git version 2.44.rc1"),
            Ok("2.44.rc1".to_owned())
        );
        assert_eq!(check_version("git version 3.0"), Ok("3.0".to_owned()));
    }

    #[test]
    fn an_older_version_is_refused_with_both_versions() {
        assert!(too_old("git version 2.39.0"));
        assert!(too_old("git version 2.38.9"));
        assert!(too_old("git version 1.99.9"));
        assert_eq!(
            check_version("git version 2.34.1").unwrap_err().to_string(),
            "git 2.34.1 is too old: checkpoints need git 2.39.1 or later"
        );
    }

    #[test]
    fn output_without_a_version_is_refused() {
        for printed in ["", "git version", "git version x.y", "hub version 2.40.0"] {
            assert!(
                matches!(check_version(printed), Err(StoreError::Failed { .. })),
                "{printed:?}"
            );
        }
    }

    #[test]
    fn only_a_file_counts_as_the_program() {
        let folder = PathBuf::from("/usr");
        let file = std::env::current_exe().unwrap();
        assert_eq!(first_file(&[folder.clone(), file.clone()]), Some(file));
        assert_eq!(first_file(&[folder]), None);
    }

    #[test]
    fn git_is_looked_for_in_system_folders_only() {
        let candidates = candidates();
        assert_ne!(candidates.len(), 0);
        for file in candidates {
            assert!(file.is_absolute(), "{}", file.display());
            assert!(!file.starts_with("/usr/local"), "{}", file.display());
        }
    }
}
