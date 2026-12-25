//! Tells which folders of a workspace are on another machine's disk.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

/// The file systems that others can change without this machine hearing of it, by the name that
/// Linux has for each.
const REMOTE: [&str; 25] = [
    "9p", "acfs", "afs",
    // Something gets mounted there once a program looks into it.
    "autofs", "beegfs", "ceph", "cifs", "coda", "fuse", "fuseblk", "gfs2", "gpfs", "lustre", "nfs",
    "nfs4", "ocfs2", "panfs", "prl_fs", "pvfs2", "smb3", "smbfs", "vboxsf", "virtiofs", "vmhgfs",
    "wekafs",
];

/// Linux's list of what is mounted. Asking a folder itself what it is on waits for the other
/// machine, which can take forever when that one does not answer.
const MOUNTED: &str = "/proc/self/mountinfo";

/// The disks that hold a workspace.
pub(super) struct Disks {
    workspace: PathBuf,
    /// Linux marks it when something is mounted or unmounted.
    changes: File,
    /// Whether `mounted` was not read since such a mark.
    is_old: bool,
    /// Each one that is mounted in the workspace or above it, also where another one hides it.
    mounted: Vec<Mounted>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mounted {
    number: u32,
    /// The number of the one that holds the place where this is mounted.
    on: u32,
    at: PathBuf,
    /// Whether others can change what is on it without this machine hearing of it.
    is_remote: bool,
}

impl Disks {
    /// The disks as they are now.
    pub(super) fn of(workspace: &Path) -> io::Result<Disks> {
        // Opened first, so that a change during the read is noticed the next time.
        let changes = File::open(MOUNTED)?;
        Ok(Disks {
            workspace: workspace.to_owned(),
            changes,
            is_old: false,
            mounted: mounted_around(workspace, &fs::read(MOUNTED)?),
        })
    }

    /// The disks as this list has them.
    #[cfg(test)]
    pub(super) fn listed(workspace: &Path, list: &str) -> Disks {
        Disks {
            mounted: mounted_around(workspace, list.as_bytes()),
            ..Disks::of(workspace).unwrap()
        }
    }

    /// Reads the list again when something was mounted or unmounted since.
    pub(super) fn look_again(&mut self) -> io::Result<()> {
        let mut changes = [PollFd::new(&self.changes, PollFlags::PRI)];
        // Asking takes the mark away, so it has to be remembered until the list was read.
        self.is_old |= poll(&mut changes, Some(&Timespec::default()))? > 0;
        if self.is_old {
            self.mounted = mounted_around(&self.workspace, &fs::read(MOUNTED)?);
            self.is_old = false;
        }
        Ok(())
    }

    /// Whether the folder `place`, in the workspace or the workspace itself, is on a disk that
    /// others can change without this machine hearing of it.
    pub(super) fn is_remote(&self, place: &Path) -> bool {
        self.disk_of(place).is_some_and(|disk| disk.is_remote)
    }

    /// The places in the workspace where something is mounted that cannot be watched: a disk of
    /// another machine, or a single file. Linux tells of a change to such a file in the folder that
    /// it comes from.
    pub(super) fn not_watchable(&self) -> impl Iterator<Item = &Path> {
        let inside = self.mounted.iter().filter(|disk| {
            disk.at != self.workspace
                && disk.at.starts_with(&self.workspace)
                && self.disk_of(&disk.at) == Some(disk)
        });
        let not_watchable = inside.filter(|disk| {
            // One of another machine is not looked at, since that can hang.
            disk.is_remote || fs::symlink_metadata(&disk.at).is_ok_and(|about| !about.is_dir())
        });
        not_watchable.map(|disk| disk.at.as_path())
    }

    /// The disk that holds `place`. This goes down from the root, from each disk to the first one
    /// on the way that is mounted on it, since one can hide others that were mounted below it.
    fn disk_of(&self, place: &Path) -> Option<&Mounted> {
        let is_known = |number| self.mounted.iter().any(|disk| disk.number == number);
        let mut holds = self.first_on_the_way(place, |disk| !is_known(disk.on))?;
        while let Some(next) = self.first_on_the_way(place, |disk| disk.on == holds.number) {
            holds = next;
        }
        Some(holds)
    }

    fn first_on_the_way(&self, place: &Path, is_on: impl Fn(&Mounted) -> bool) -> Option<&Mounted> {
        let above = self
            .mounted
            .iter()
            .filter(|disk| place.starts_with(&disk.at) && is_on(disk));
        above.min_by_key(|disk| disk.at.components().count())
    }
}

/// What is mounted inside `workspace` now.
pub(super) fn mounted_inside(workspace: &Path) -> io::Result<Vec<Mounted>> {
    let mut mounted = mounted_around(workspace, &fs::read(MOUNTED)?);
    mounted.retain(|disk| disk.at != workspace && disk.at.starts_with(workspace));
    Ok(mounted)
}

/// What of `list` is mounted in `workspace` or above it.
fn mounted_around(workspace: &Path, list: &[u8]) -> Vec<Mounted> {
    let mounted = list.split(|byte| *byte == b'\n').filter_map(read_line);
    let around =
        mounted.filter(|disk| disk.at.starts_with(workspace) || workspace.starts_with(&disk.at));
    around.collect()
}

/// Reads a line such as `36 35 98:0 / /data rw,noatime master:1 - ext3 /dev/root rw`. It begins
/// with the disk's number and that of the disk it is mounted on. The fifth field is the place, and
/// the name of the file system comes after a field that is only a dash.
fn read_line(line: &[u8]) -> Option<Mounted> {
    let mut fields = line.split(|byte| *byte == b' ');
    let number = read_number(fields.next()?)?;
    let on = read_number(fields.next()?)?;
    let at = without_escapes(fields.nth(2)?);
    let kind = fields.skip_while(|field| field != b"-").nth(1)?;
    // A program that serves files can add its own name, as in `fuse.sshfs`.
    let kind = kind.split(|byte| *byte == b'.').next()?;
    Some(Mounted {
        number,
        // The first disk of all can be on itself.
        on: if on == number { 0 } else { on },
        at: PathBuf::from(OsString::from_vec(at)),
        is_remote: REMOTE.iter().any(|remote| remote.as_bytes() == kind),
    })
}

fn read_number(field: &[u8]) -> Option<u32> {
    str::from_utf8(field).ok()?.parse().ok()
}

/// Linux writes a space, a tab, a line's end and a backslash as `\` and three octal digits.
fn without_escapes(mut field: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(field.len());
    while let Some((first, rest)) = field.split_first() {
        let digits = rest.get(..3).and_then(|digits| str::from_utf8(digits).ok());
        let escaped = digits.and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match escaped {
            Some(byte) if *first == b'\\' => {
                plain.push(byte);
                field = &rest[3..];
            }
            _ => {
                plain.push(*first);
                field = rest;
            }
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disks(list: &str) -> Disks {
        Disks::listed(Path::new("/home/me/my work"), list)
    }

    #[test]
    fn a_folder_is_on_the_disk_mounted_nearest_above_it() {
        let disks = disks(
            "22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n\
             23 22 0:40 / /home/me/my\\040work/far rw - nfs4 server:/far rw\n\
             24 23 8:2 / /home/me/my\\040work/far/near rw shared:2 master:3 - xfs /dev/sdb1 rw\n\
             25 22 0:41 / /home/me/my\\040work/files rw shared:4 - fuse.sshfs me@server: rw\n\
             26 22 0:42 / /home/me/other rw - nfs server:/other rw\n",
        );
        for (place, is_remote) in [
            ("", false),
            ("src", false),
            ("far", true),
            ("far/deep/er", true),
            ("far/near", false),
            ("far-off", false),
            ("files/a", true),
        ] {
            let folder = Path::new("/home/me/my work").join(place);
            assert_eq!(disks.is_remote(&folder), is_remote, "{place}");
        }
        assert_eq!(disks.mounted.len(), 4);
    }

    #[test]
    fn a_disk_hides_what_was_mounted_before_at_its_place_and_below() {
        let work = Path::new("/home/me/my work");
        let root = "22 1 8:1 / / rw - ext4 /dev/sda1 rw\n";
        let near = "23 22 8:2 / /home/me rw - ext4 /dev/sda2 rw\n";
        let far_on_near = "24 23 0:40 / /home/me rw - cifs //server/me rw\n";
        let far_root = "22 1 0:39 / / rw - nfs server:/ rw\n";
        assert!(disks(far_root).is_remote(work));
        assert!(!disks(&format!("{near}{root}")).is_remote(work));
        // Linux can list a disk before the one it is mounted on.
        assert!(disks(&format!("{far_on_near}{near}{root}")).is_remote(work));

        let far_above = "25 22 0:41 / /home rw - nfs server:/home rw\n";
        assert!(disks(&format!("{root}{near}{far_above}")).is_remote(work));
        let near_on_far = "26 25 8:2 / /home/me rw - ext4 /dev/sda2 rw\n";
        assert!(!disks(&format!("{root}{far_above}{near_on_far}")).is_remote(work));
    }

    #[test]
    fn a_disk_of_another_machine_and_a_single_file_are_not_watchable() {
        let work = std::env::temp_dir().join(format!("halter-disks-{}", std::process::id()));
        fs::create_dir_all(work.join("folder")).unwrap();
        fs::write(work.join("file"), "").unwrap();
        let line = |numbers: &str, name: &str, kind: &str| {
            format!(
                "{numbers} 8:1 / {} rw - {kind} x rw",
                work.join(name).display()
            )
        };
        let list = [
            "22 1 8:1 / / rw - ext4 /dev/sda1 rw".to_owned(),
            line("23 22", "far", "nfs"),
            line("24 22", "folder", "ext4"),
            line("25 22", "file", "ext4"),
            line("26 22", "hidden/far", "nfs"),
            line("27 22", "hidden", "ext4"),
        ];
        let disks = Disks::listed(&work, &list.join("\n"));

        let found: Vec<_> = disks.not_watchable().map(Path::to_owned).collect();

        fs::remove_dir_all(&work).unwrap();
        assert_eq!(found, [work.join("far"), work.join("file")]);
    }

    #[test]
    fn the_disks_of_this_machine_can_be_read() {
        let temporary = std::env::temp_dir();
        let mut disks = Disks::of(&temporary).unwrap();
        assert_ne!(disks.mounted, []);
        // Nothing was mounted since, so the list is not read again.
        disks.mounted.clear();
        disks.look_again().unwrap();
        assert_eq!(disks.mounted, []);
        // But it is after a read that did not go well.
        disks.is_old = true;
        disks.look_again().unwrap();
        assert_ne!(disks.mounted, []);
        assert!(!disks.is_remote(&temporary));
    }

    #[test]
    fn only_a_backslash_with_three_octal_digits_is_an_escape() {
        for (written, plain) in [
            (r"/a\040b", "/a b"),
            (r"/a\134040", r"/a\040"),
            (r"/a\9", r"/a\9"),
            (r"/a\", r"/a\"),
            ("/a0401", "/a0401"),
        ] {
            assert_eq!(without_escapes(written.as_bytes()), plain.as_bytes());
        }
    }
}
