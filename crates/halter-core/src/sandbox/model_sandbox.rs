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
(deny sysctl-read (sysctl-name-prefix "kern.proc"))
(allow iokit-open
  (iokit-user-client-class "AGXDeviceUserClient")
  (iokit-user-client-class "AGXSharedUserClient")
  (iokit-user-client-class "IOSurfaceRootUserClient"))
(allow iokit-get-properties)
(allow mach-lookup
  (global-name "com.apple.MTLCompilerService")
  (xpc-service-name "com.apple.MTLCompilerService"))
"#;

/// Where Linux keeps what a Vulkan driver reads besides the libraries: the machine's list of
/// devices, and the files that name the drivers. None of it is private.
const DRIVER_FOLDERS: [&str; 3] = ["/sys", "/etc/vulkan", "/usr/share/vulkan"];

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
    arguments.extend(graphics(Path::new("/dev")));
    arguments.extend(bound("--ro-bind", &run.program_folder, &run.program_folder));
    for file in &run.files {
        arguments.extend(bound("--ro-bind", &file.real, &file.shown));
    }
    arguments.extend(bound("--bind", &run.folder, &run.folder));
    arguments.extend(bound("--ro-bind", entry, Path::new(ENTRY_INSIDE)));
    arguments.extend(["--remount-ro", "/", "--chdir", "/", "--", ENTRY_INSIDE].map(OsString::from));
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

/// The arguments that open the graphics cards listed in the folder `devices` to the sandbox, and
/// none where there is no card.
fn graphics(devices: &Path) -> Vec<OsString> {
    let mut cards: Vec<PathBuf> = fs::read_dir(devices)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            name == "dri" || name.to_string_lossy().starts_with("nvidia")
        })
        .map(|entry| entry.path())
        .collect();
    cards.sort();
    if cards.is_empty() {
        return Vec::new();
    }
    let cards = cards
        .iter()
        .flat_map(|card| bound("--dev-bind", card, card));
    let folders = DRIVER_FOLDERS.iter().map(Path::new);
    cards
        .chain(folders.flat_map(|folder| bound("--ro-bind-try", folder, folder)))
        .collect()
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
        .current_dir("/");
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
    fn the_graphics_cards_are_open_and_no_other_device() {
        let devices = std::env::temp_dir().join(format!("halter-devices-{}", std::process::id()));
        fs::create_dir_all(devices.join("dri")).unwrap();
        fs::write(devices.join("sda"), "").unwrap();
        fs::write(devices.join("nvidia0"), "").unwrap();
        let with_cards = graphics(&devices);
        fs::remove_dir_all(devices.join("dri")).unwrap();
        fs::remove_file(devices.join("nvidia0")).unwrap();
        let without = graphics(&devices);
        fs::remove_dir_all(&devices).unwrap();

        let opened: Vec<&OsString> = with_cards
            .chunks(3)
            .filter(|mount| mount[0] == "--dev-bind")
            .map(|mount| &mount[2])
            .collect();
        assert_eq!(opened, [&devices.join("dri"), &devices.join("nvidia0")]);
        assert!(with_cards.contains(&"/sys".into()));
        assert_eq!(without, Vec::<OsString>::new());
    }
}
