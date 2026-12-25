//! Tells which disks macOS has mounted inside a workspace.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::PoisonError;

use crate::tool::shell::STARTING;
use crate::workspace_path::WorkspacePath;

/// A disk that is mounted on a folder of the workspace.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Mounted {
    pub(super) at: WorkspacePath,
    /// Whether it is in this machine, so that nobody else can change what is on it.
    pub(super) is_local: bool,
}

/// The disks mounted inside `workspace` now. The program that lists them asks no other machine.
pub(super) fn mounted_inside(workspace: &Path) -> io::Result<Vec<Mounted>> {
    let mut mount = Command::new("/sbin/mount");
    mount
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let running = {
        // The lock guards no data, so one a panicking thread left poisoned is still sound.
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        mount.spawn()?
    };
    let listed = running.wait_with_output()?;
    if !listed.status.success() {
        let problem = String::from_utf8_lossy(&listed.stderr);
        return Err(io::Error::other(format!(
            "the disks cannot be listed: {}",
            problem.trim()
        )));
    }
    Ok(read_list(
        workspace,
        &String::from_utf8_lossy(&listed.stdout),
    ))
}

/// Reads lines such as `/dev/disk4s1 on /Volumes/Data (apfs, local, nodev, mounted by me)`.
fn read_list(workspace: &Path, list: &str) -> Vec<Mounted> {
    let inside = format!(" on {}/", workspace.display());
    let mounted = list.lines().filter_map(|line| {
        let (_, rest) = line.split_once(&inside)?;
        let (at, about) = rest.rsplit_once(" (")?;
        let mut about = about.trim_end_matches(')').split(", ");
        Some(Mounted {
            at: WorkspacePath::new(at)?,
            is_local: about.any(|word| word == "local"),
        })
    });
    mounted.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_disks_inside_the_workspace_are_listed_each_with_whether_it_is_local() {
        let list = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\n\
            /dev/disk5s1 on /Users/me/my work/data (1) (apfs, local, nodev, noowners)\n\
            //me@server/local on /Users/me/my work/shared (smbfs, nodev, nosuid, mounted by me)\n\
            /dev/disk6s1 on /Users/me/my work-2/data (apfs, local)\n\
            server:/home on /Users/me (nfs)\n";

        let mounted = read_list(Path::new("/Users/me/my work"), list);

        let at = |at, is_local| Mounted {
            at: WorkspacePath::new(at).unwrap(),
            is_local,
        };
        assert_eq!(mounted, [at("data (1)", true), at("shared", false)]);
    }

    #[test]
    fn the_disks_of_this_machine_can_be_listed() {
        assert_eq!(mounted_inside(Path::new("/nonexistent")).unwrap(), []);
        let of_all = mounted_inside(Path::new("")).unwrap();
        assert!(of_all.iter().any(|disk| disk.is_local), "{of_all:?}");
    }
}
