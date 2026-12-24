//! The sandbox of the program that runs a model file: no network, and of the files only the system's
//! libraries, its own program, the model and one folder to write to. The graphics chip stays
//! open to it.

use std::ffi::OsString;
use std::fs;
use std::io::PipeWriter;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};

use command_fds::CommandFdExt;
use tokio::process::Command;

use crate::model_process::{ModelRun, OpenAttempts};
use crate::sandbox::bubblewrap::{ENTRY_INSIDE, isolation, shown_folder};
use crate::sandbox::entry_status::STATUS_FD_FLAG;
use crate::sandbox::reader_sandbox::LIBRARY_FOLDERS;
use crate::sandbox::seatbelt::SANDBOX_EXEC;

/// The halter binary's hidden mode that tries the sandbox from inside and then becomes the
/// program that runs the model.
const MODEL_MODE: &str = "model-entry";

/// The profile on macOS, before the paths that differ from run to run.
///
/// The system values of the network list the machine's connections, and the properties that are
/// denied tell which programs use the chip and which machine this is.
///
/// Nothing allows a fork, so the program starts no other. Denying everything leaves process
/// information open, so it is denied by name, and so are the system values that would show the
/// same. The two rules at the end are what Metal needs: the driver of Apple's graphics chips,
/// and the service that compiles the small programs that run on the chip. Opening a name under
/// `/dev/fd` only copies a file that the process holds already.
const SEATBELT_PROFILE: &str = r#"(version 1)
(deny default)
(deny process-info*)
(allow process-info* (target self))
(allow signal (target self))
(allow process-exec (literal (param "ENTRY")) (literal (param "PROGRAM")))
(allow file-read*
  (literal (param "ENTRY"))
  (literal "/")
  (subpath "/usr/lib")
  (subpath "/usr/share")
  (subpath "/System/Library")
  (subpath "/System/Volumes/Preboot/Cryptexes")
  (literal "/dev/null")
  (literal "/dev/random")
  (literal "/dev/urandom")
  (subpath (param "PROGRAM_FOLDER"))
  (subpath (param "FOLDER")))
(allow file-write* (subpath (param "FOLDER")))
(allow file-write-data (literal "/dev/null") (regex #"^/dev/fd/[0-9]+$"))
(allow network-bind (local unix-socket (subpath (param "FOLDER"))))
(allow network-inbound (local unix-socket (subpath (param "FOLDER"))))
(allow sysctl-read)
(deny sysctl-read (sysctl-name-prefix "kern.proc") (sysctl-name-prefix "net."))
(allow iokit-open
  (iokit-user-client-class "AGXDeviceUserClient")
  (iokit-user-client-class "AGXSharedUserClient")
  (iokit-user-client-class "IOSurfaceRootUserClient"))
(allow iokit-get-properties)
(deny iokit-get-properties
  (iokit-property "IOUserClientCreator")
  (iokit-property "IOPlatformSerialNumber")
  (iokit-property "IOPlatformUUID")
  (iokit-property "IOMACAddress")
  (iokit-property "USB Serial Number"))
(allow mach-lookup
  (global-name "com.apple.MTLCompilerService")
  (xpc-service-name "com.apple.MTLCompilerService"))
"#;

/// Where Linux keeps what a Vulkan driver reads besides the libraries: the lists of the machine's
/// devices, which hold only links, and the files that name the drivers. The rest of `/sys` stays
/// closed, since it also shows the programs that run and the network cards.
const DRIVER_FOLDERS: [&str; 5] = [
    "sys/dev/char",
    "sys/bus/pci/devices",
    "sys/class/drm",
    "etc/vulkan",
    "usr/share/vulkan",
];

/// How the class of a PCI device begins when it is a graphics card.
const CARD_CLASS: &str = "0x03";

/// The command that starts the model mode of the halter binary at `entry` in a bubblewrap
/// sandbox. Every path inside is the one outside, so the same arguments work in both.
pub(crate) fn in_bubblewrap(
    bubblewrap: &Path,
    entry: &Path,
    run: &ModelRun,
    attempts: &OpenAttempts,
    status: PipeWriter,
) -> Command {
    let mut arguments = isolation(nix::unistd::geteuid().is_root());
    let folders = LIBRARY_FOLDERS.iter().map(Path::new);
    arguments.extend(
        folders
            .filter(|folder| fs::symlink_metadata(folder).is_ok())
            .flat_map(shown_folder),
    );
    arguments.extend(["--proc", "/proc", "--dev", "/dev"].map(OsString::from));
    arguments.extend(graphics(Path::new("/")));
    arguments.extend(bound("--ro-bind", &run.program_folder, &run.program_folder));
    for file in &run.files {
        arguments.extend(bound("--ro-bind", &file.real, &file.shown));
    }
    arguments.extend(bound("--bind", &run.folder, &run.folder));
    arguments.extend(bound("--ro-bind", entry, Path::new(ENTRY_INSIDE)));
    arguments.extend(["--remount-ro", "/", "--chdir"].map(OsString::from));
    arguments.extend([run.folder.clone().into(), "--".into(), ENTRY_INSIDE.into()]);
    let mut command = Command::new(bubblewrap);
    command
        .args(arguments)
        .args(mode_arguments(run, attempts, &status))
        .preserved_fds(vec![OwnedFd::from(status)])
        .current_dir("/");
    command
}

fn bound(how: &str, outside: &Path, inside: &Path) -> [OsString; 3] {
    [how.into(), outside.into(), inside.into()]
}

/// The arguments that open the graphics cards to the sandbox, and none where there is no card.
/// `top` is the machine's top folder. A card's display stays closed: only its nodes for computing
/// are opened.
fn graphics(top: &Path) -> Vec<OsString> {
    let nodes = named(&top.join("dev/dri"), "renderD");
    let nodes: Vec<PathBuf> = nodes
        .into_iter()
        .chain(named(&top.join("dev"), "nvidia"))
        .collect();
    if nodes.is_empty() {
        return Vec::new();
    }
    let cards = named(&top.join("sys/bus/pci/devices"), "")
        .into_iter()
        .filter(|device| {
            let class = fs::read_to_string(device.join("class"));
            class.is_ok_and(|class| class.starts_with(CARD_CLASS))
        })
        .filter_map(|device| device.canonicalize().ok());
    let folders = DRIVER_FOLDERS.iter().map(|folder| top.join(folder));
    let nodes = nodes
        .iter()
        .flat_map(|node| bound("--dev-bind", node, node));
    nodes
        .chain(
            folders
                .chain(cards)
                .flat_map(|folder| bound("--ro-bind-try", &folder, &folder)),
        )
        .collect()
}

/// The paths in `folder` whose names begin with `beginning`, in order.
fn named(folder: &Path, beginning: &str) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten();
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(beginning))
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    paths
}

/// The command that starts the model mode of the halter binary at `entry` under a Seatbelt
/// profile.
pub(crate) fn under_seatbelt(
    entry: &Path,
    run: &ModelRun,
    attempts: &OpenAttempts,
    status: PipeWriter,
) -> Command {
    let (profile, parameters) = profile(entry, run);
    let mut command = Command::new(SANDBOX_EXEC);
    command
        .arg("-p")
        .arg(profile)
        .args(parameters)
        .arg(entry)
        .args(mode_arguments(run, attempts, &status))
        .preserved_fds(vec![OwnedFd::from(status)])
        .current_dir(&run.folder);
    command
}

/// The profile for `run`, and the parameters that carry its paths.
fn profile(entry: &Path, run: &ModelRun) -> (String, Vec<OsString>) {
    let mut profile = SEATBELT_PROFILE.to_owned();
    let mut parameters = vec![
        parameter("ENTRY", entry),
        parameter("PROGRAM", &run.program),
        parameter("PROGRAM_FOLDER", &run.program_folder),
        parameter("FOLDER", &run.folder),
    ];
    let mut allow = |what: &str, name: &str, paths: &[&Path]| {
        for (number, path) in paths.iter().enumerate() {
            let name = format!("{name}_{number}");
            profile.extend(["(allow ", what, " (literal (param \"", &name, "\")))\n"]);
            parameters.push(parameter(&name, path));
        }
    };
    let files: Vec<&Path> = run
        .files
        .iter()
        .flat_map(|file| [&file.shown, &file.real].into_iter().chain(&file.links))
        .map(PathBuf::as_path)
        .collect();
    allow("file-read*", "MODEL", &files);
    // The loader looks up each folder on the way to the program. This shows that the folder is
    // there, and not what is in it.
    let above: Vec<&Path> = [&run.program_folder, &run.folder]
        .into_iter()
        .flat_map(|folder| folder.ancestors().skip(1))
        .collect();
    allow("file-read-metadata", "ABOVE", &above);
    (profile, parameters)
}

fn parameter(name: &str, path: &Path) -> OsString {
    let mut parameter = OsString::from(format!("-D{name}="));
    parameter.push(path);
    parameter
}

/// The arguments of the hidden mode: what it is to try, and then the program with its own.
fn mode_arguments(run: &ModelRun, attempts: &OpenAttempts, status: &PipeWriter) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec![
        MODEL_MODE.into(),
        "--port".into(),
        attempts.port.to_string().into(),
        "--file".into(),
        attempts.file.into(),
        STATUS_FD_FLAG.into(),
        status.as_raw_fd().to_string().into(),
        "--".into(),
        run.program.clone().into(),
    ];
    arguments.extend(run.arguments.iter().cloned());
    arguments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_graphics_cards_and_their_drivers_are_open() {
        let name = format!("halter-graphics-{}", std::process::id());
        let top = std::env::temp_dir().canonicalize().unwrap().join(name);
        let devices = [
            ("0000:01:00.0", "0x030000\n"),
            ("0000:02:00.0", "0x020000\n"),
        ];
        for (device, class) in devices {
            let real = top.join("sys/devices/pci").join(device);
            fs::create_dir_all(&real).unwrap();
            fs::write(real.join("class"), class).unwrap();
            let listed = top.join("sys/bus/pci/devices");
            fs::create_dir_all(&listed).unwrap();
            std::os::unix::fs::symlink(&real, listed.join(device)).unwrap();
        }
        let without = graphics(&top);
        fs::create_dir_all(top.join("dev/dri")).unwrap();
        for node in ["dri/card0", "dri/renderD128", "nvidia0", "sda"] {
            fs::write(top.join("dev").join(node), "").unwrap();
        }
        let with_cards = graphics(&top);
        fs::remove_dir_all(&top).unwrap();

        assert_eq!(without, Vec::<OsString>::new());
        let opened = |how: &str| -> Vec<String> {
            let mounts = with_cards.chunks(3).filter(|mount| mount[0] == how);
            let inside = mounts.map(|mount| Path::new(&mount[2]).strip_prefix(&top).unwrap());
            inside.map(|path| path.display().to_string()).collect()
        };
        assert_eq!(opened("--dev-bind"), ["dev/dri/renderD128", "dev/nvidia0"]);
        let read = opened("--ro-bind-try");
        assert_eq!(read[..5], DRIVER_FOLDERS);
        assert_eq!(read[5..], ["sys/devices/pci/0000:01:00.0"]);
    }
}
