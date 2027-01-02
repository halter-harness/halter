//! The wall around a program that runs outside the sandbox: all of the machine is as open to it as to
//! the user, apart from Halter's own folders.
//!
//! Without it any such program could read the keys that Halter keeps in them, or change the policy that
//! says what the next one may do.
//!
//! It closes the ways to the usual services that start programs, such as systemd. It stops no program
//! from asking another that runs already, such as Docker, to open the folders for it.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::program_outside::Starts;
use crate::sandbox::changeable_link::{can_be_changed, follow_links_outside};
use crate::sandbox::missing_places::{ClosedPlaces, MissingPlaces};
use crate::sandbox::running_services::{of_tmux_on_a_mac, on_linux};
use crate::sandbox::seatbelt::{SANDBOX_EXEC, TERMINAL_RULES};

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

/// What a program behind the wall on a Mac may not do anywhere. The first starts one through the
/// system's own starter and the next two hand work to an app, each outside every wall. With the last, a
/// debugger could have Halter itself read its folder. The rules after it keep what Halter was started with,
/// where the key of a model can be: macOS shows it when either of them lets it.
const NOT_ON_A_MAC: &str = "(deny job-creation lsopen appleevent-send mach-priv-task-port)
(deny process-info*)
(allow process-info* (target same-sandbox))
(deny sysctl-read (sysctl-name-prefix \"kern.procargs\"))";

/// Closes each folder of the program `screen`, which takes orders through a named pipe in it: `.screen` in
/// the user's temporary folder or in the home folder.
const SCREEN_ON_A_MAC: &str = "(deny file-write* (regex #\"/[.]screen(/|$)\"))";

/// How to start programs behind the wall.
///
/// A program behind it can neither read nor change a closed folder, nor move it, and neither can
/// anything that it starts. It can read the files that are kept, and can't change, replace or move them.
///
/// On Linux it sees no process of anyone else, since each shows the files that it can open, and when
/// Halter ends, so does everything behind the wall. On a Mac it can't open a terminal, open an app or a
/// file as `open` does, tell an app what to do, debug a program, nor see what one was started with.
///
/// It reaches no systemd, screen or tmux of the user that runs at its start, which could run a program for
/// it without the wall. Of any other service, such as Docker, it stays a client like every program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThinWall {
    program: PathBuf,
    arguments: Vec<OsString>,
    missing: MissingPlaces,
}

impl ThinWall {
    /// The wall that the bubblewrap at `bubblewrap` puts around programs, with the folders `closed`
    /// behind it and the files `kept` as they are. Fails when one of them isn't there, or when the way
    /// to one goes through a link that a program could replace, since Halter would then go by whatever
    /// stands in its place. A program that [`ThinWall::close_missing`] is called for makes nothing at the
    /// places that are `missing` either.
    pub fn of_bubblewrap(
        bubblewrap: &Path,
        closed: &[PathBuf],
        kept: &[PathBuf],
        missing: &MissingPlaces,
    ) -> io::Result<ThinWall> {
        let Places { closed, kept } = Places::of(closed, kept)?;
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
        // or a kept file by a move of a folder around it. One comes before those inside it, whose mounts it
        // would cover otherwise.
        for folder in folders_around(&closed, &kept, missing) {
            arguments.extend(["--bind".into(), folder.into(), folder.into()]);
        }
        for file in &kept {
            arguments.extend(["--ro-bind".into(), file.into(), file.into()]);
        }
        for folder in &closed {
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
        Ok(ThinWall {
            program: bubblewrap.to_owned(),
            arguments,
            missing: missing.clone(),
        })
    }

    /// The wall that Seatbelt puts around programs on a Mac, with the folders `closed` behind it and the
    /// files `kept` and what is `missing` as they are. Fails when [`ThinWall::of_bubblewrap`] would.
    pub fn of_seatbelt(
        closed: &[PathBuf],
        kept: &[PathBuf],
        missing: &MissingPlaces,
    ) -> io::Result<ThinWall> {
        let Places { closed, kept } = Places::of(closed, kept)?;
        let mut profile = format!("(version 1)\n(allow default)\n{NOT_ON_A_MAC}\n{TERMINAL_RULES}");
        let mut arguments = Vec::new();
        // A path in the text could end the rule that it stands in, so each is given beside it.
        let mut add = |rule: &str, path: &Path| {
            let name = format!("PLACE_{}", arguments.len());
            profile.push_str(&rule.replace("PLACE", &format!("(param \"{name}\")")));
            profile.push('\n');
            let mut argument = OsString::from(format!("-D{name}="));
            argument.push(path);
            arguments.push(argument);
        };
        for folder in &closed {
            add("(deny file-read* file-write* (subpath PLACE))", folder);
        }
        for file in kept.iter().chain(&missing.first_missing()) {
            // What lies in a folder is kept with it.
            // A missing folder stays closed as a whole for the session, also once the user has made it. The
            // Mac's sandbox does the same.
            add("(deny file-write* (subpath PLACE))", file);
        }
        // Moved with a folder around it, a closed one would lie at a path that no rule names. The second
        // rule stops a folder that swaps places with it.
        for folder in folders_around(&closed, &kept, missing) {
            add("(deny file-write-unlink (literal PLACE))", folder);
            add(
                "(deny file-write-create (require-all (literal PLACE) (vnode-type DIRECTORY)))",
                folder,
            );
        }
        let tmux = of_tmux_on_a_mac(nix::unistd::geteuid());
        add(
            "(deny network-outbound (remote unix-socket (subpath PLACE)))",
            &tmux,
        );
        // Under another name no rule would know it.
        add("(deny file-write-unlink (subpath PLACE))", &tmux);
        profile.push_str(SCREEN_ON_A_MAC);
        arguments.extend(["-p".into(), profile.into()]);
        Ok(ThinWall {
            program: SANDBOX_EXEC.into(),
            arguments,
            // Its rules hold for a path that leads nowhere too.
            missing: MissingPlaces::default(),
        })
    }

    /// What the first process of a command behind the wall is. The program of a Mac's sandbox becomes the
    /// one that it starts.
    pub(crate) fn starts(&self) -> Starts {
        if self.program == Path::new(SANDBOX_EXEC) {
            Starts::TheProgram
        } else {
            Starts::Bubblewrap
        }
    }

    /// Closes the missing places for one program, which [`ThinWall::command_with`] starts. Fails when they
    /// can't be closed here.
    pub(crate) fn close_missing(&self) -> io::Result<ClosedPlaces> {
        self.missing.close()
    }

    /// Starts `program` behind the wall, once it has its arguments.
    pub fn command(&self, program: &Path) -> Command {
        self.command_with(program, &ClosedPlaces::default())
    }

    /// Starts `program` behind the wall with the places `closed` for it, once it has its arguments.
    pub(crate) fn command_with(&self, program: &Path, closed: &ClosedPlaces) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.arguments);
        if self.program != Path::new(SANDBOX_EXEC) {
            // One can have come up since the session began.
            for service in on_linux(nix::unistd::geteuid()) {
                if service.is_dir() {
                    command.arg("--tmpfs").arg(service);
                } else {
                    command.arg("--ro-bind").arg("/dev/null").arg(service);
                }
            }
            command.args(&closed.arguments);
            command.arg("--");
        }
        command.arg(program);
        command
    }
}

/// What the wall is put around, each by its real place.
struct Places {
    /// The folders, none of them inside another. One inside another is closed with it, and has no place
    /// left to be covered at.
    closed: Vec<PathBuf>,
    /// The files outside those folders.
    kept: BTreeSet<PathBuf>,
}

impl Places {
    fn of(closed: &[PathBuf], kept: &[PathBuf]) -> io::Result<Places> {
        let closed = closed.iter().map(|folder| real_place(folder, &[]));
        let closed = closed.collect::<io::Result<BTreeSet<PathBuf>>>()?;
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
        Ok(Places {
            closed: outermost,
            kept,
        })
    }
}

/// The folders that `closed`, `kept` and what is `missing` lie in, apart from the topmost of all, each
/// before those inside it.
fn folders_around<'a>(
    closed: &'a [PathBuf],
    kept: &'a BTreeSet<PathBuf>,
    missing: &'a MissingPlaces,
) -> BTreeSet<&'a Path> {
    let around = closed.iter().chain(kept).chain(missing.places());
    around
        .flat_map(|place| place.ancestors().skip(1))
        .filter(|folder| folder.parent().is_some() && folder.is_dir())
        .collect()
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
    // On a Mac the rules go by the name that the disk has it under, in its upper and lower case.
    real.canonicalize()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_folders_name_adds_no_rule_to_the_wall_on_a_mac() {
        let name = format!("halter-wall-{}\") (allow file-read*", std::process::id());
        let folder = std::env::temp_dir().canonicalize().unwrap().join(name);
        fs::create_dir_all(&folder).unwrap();
        let wall = ThinWall::of_seatbelt(
            std::slice::from_ref(&folder),
            &[],
            &MissingPlaces::default(),
        );
        fs::remove_dir(&folder).unwrap();
        let arguments = wall.unwrap().arguments;
        let mut given_beside = OsString::from("-DPLACE_0=");
        given_beside.push(&folder);
        assert_eq!(arguments[0], given_beside);
        let rules = arguments.last().unwrap().to_string_lossy();
        assert!(rules.contains("(deny file-read* file-write* (subpath (param \"PLACE_0\")))"));
        assert!(!rules.contains("halter-wall"), "{rules}");
    }
}
