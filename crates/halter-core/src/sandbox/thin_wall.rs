//! The wall around a program that runs outside the sandbox: all of the machine is as open to it as to
//! the user, apart from Halter's own folders.
//!
//! Without it any such program could read the keys that Halter keeps in them, or change the policy that
//! says what the next one may do.
//!
//! It stops no program from asking a service that runs already, such as Docker, to open the folders for
//! it. There is one for Linux alone.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::sandbox::changeable_link::{can_be_changed, follow_links_outside};

/// The rights of root that a program keeps when Halter runs as root. The others would let it take a
/// mount away, read a disk past its file system or look into Halter itself.
const ROOT_KEEPS: [&str; 11] = [
    "CAP_CHOWN",
    "CAP_DAC_OVERRIDE",
    "CAP_FOWNER",
    "CAP_FSETID",
    "CAP_KILL",
    "CAP_NET_BIND_SERVICE",
    "CAP_SETFCAP",
    "CAP_SETGID",
    "CAP_SETPCAP",
    "CAP_SETUID",
    "CAP_SYS_CHROOT",
];

/// Where root changes the kernel's settings. Some of them name a program that the kernel starts
/// itself, outside every wall.
const KERNEL_SETTINGS: [&str; 5] = [
    "/sys",
    "/proc/sys",
    "/proc/sysrq-trigger",
    "/proc/irq",
    "/proc/bus",
];

/// How to start programs behind the wall.
///
/// A program behind it can neither read nor change a closed folder, nor move it, and neither can
/// anything that it starts. It sees no process of anyone else, since each shows the files that it can
/// open. It can read the files that are kept, and can't change, replace or move them. When Halter ends,
/// so does everything behind the wall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThinWall {
    program: PathBuf,
    arguments: Vec<OsString>,
}

impl ThinWall {
    /// The wall that the bubblewrap at `bubblewrap` puts around programs, with the folders `closed`
    /// behind it and the files `kept` as they are. Fails when one of them isn't there, or when the way
    /// to one goes through a link that a program could replace, since Halter would then go by whatever
    /// stands in its place.
    pub fn new(bubblewrap: &Path, closed: &[PathBuf], kept: &[PathBuf]) -> io::Result<ThinWall> {
        let closed = closed.iter().map(|folder| real_place(folder, &[]));
        let closed = closed.collect::<io::Result<BTreeSet<PathBuf>>>()?;
        // One inside another is closed with it, and has no place left to be covered at.
        let is_covered = |place: &Path| {
            place
                .ancestors()
                .skip(1)
                .any(|around| closed.contains(around))
        };
        let outermost: Vec<PathBuf> = closed
            .iter()
            .filter(|folder| !is_covered(folder))
            .cloned()
            .collect();
        let kept = kept.iter().map(|file| real_place(file, &outermost));
        let mut kept = kept.collect::<io::Result<BTreeSet<PathBuf>>>()?;
        kept.retain(|file| !is_covered(file));
        let mut arguments: Vec<OsString> = [
            "--unshare-pid",
            "--new-session",
            "--die-with-parent",
            "--bind",
            "/",
            "/",
            // The disks are devices too.
            "--dev",
            "/dev",
            "--proc",
            "/proc",
        ]
        .map(OsString::from)
        .into();
        for settings in KERNEL_SETTINGS {
            arguments.extend(["--ro-bind-try", settings, settings].map(OsString::from));
        }
        // What something is mounted on can't be moved, so nothing else takes the place of a closed folder
        // or a kept file by a move of a folder around it.
        let fixed = outermost.iter().chain(&kept);
        let around = fixed.flat_map(|place| place.ancestors().skip(1));
        let around: BTreeSet<&Path> = around.filter(|folder| folder.parent().is_some()).collect();
        // A folder comes before those inside it, whose mounts it would cover otherwise.
        for folder in around {
            arguments.extend(["--bind".into(), folder.into(), folder.into()]);
        }
        for file in &kept {
            arguments.extend(["--ro-bind".into(), file.into(), file.into()]);
        }
        for folder in &outermost {
            arguments.extend(["--tmpfs".into(), folder.into()]);
            arguments.extend(["--remount-ro".into(), folder.into()]);
        }
        if nix::unistd::geteuid().is_root() {
            arguments.extend(["--cap-drop", "ALL"].map(OsString::from));
            arguments.extend(
                ROOT_KEEPS
                    .iter()
                    .flat_map(|right| ["--cap-add".into(), OsString::from(right)]),
            );
        }
        arguments.push("--".into());
        Ok(ThinWall {
            program: bubblewrap.to_owned(),
            arguments,
        })
    }

    /// Starts `program` behind the wall, once it has its arguments.
    pub fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.arguments).arg(program);
        command
    }
}

/// The place that `given` leads to, for good. A link in one of the folders `closed` is out of reach.
fn real_place(given: &Path, closed: &[PathBuf]) -> io::Result<PathBuf> {
    let is_reached = |folder: &Path| {
        can_be_changed(folder) && !closed.iter().any(|closed| folder.starts_with(closed))
    };
    let real = follow_links_outside(&std::path::absolute(given)?, is_reached).map_err(|link| {
        let why = format!("a program could lead {} elsewhere", link.display());
        io::Error::new(io::ErrorKind::InvalidInput, why)
    })?;
    real.metadata()?;
    Ok(real)
}
