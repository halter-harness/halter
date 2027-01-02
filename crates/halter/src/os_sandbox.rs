//! Sets up and checks a session's sandbox in the `os` setting, before the session starts.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use halter_core::clock::SystemClock;
use halter_core::key_filler::{CERTIFICATES_FILE_ENDING, KeyFilling};
use halter_core::manifest::Manifest;
use halter_core::page_store::files_folder;
use halter_core::policy::Policy;
use halter_core::record::{RecordError, lock_session};
use halter_core::sandbox::file_rules::{SessionPaths, WorkspaceAccess};
use halter_core::sandbox::session_sandbox::{
    HOOK_FOLDER_ENDING, PUSH_FOLDER_ENDING, SandboxProgram, SessionSandbox, WATCH_FOLDER_ENDING,
};
use halter_core::sandbox::stand_in::remove_left_stand_ins;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::sha256::sha256_hex;
use halter_core::skills::{SKILLS_FOLDER, waiting_copy};
use halter_core::tool::output_file::OUTPUTS_FOLDER;

use crate::apple_tools::AppleTools;
use crate::credentials::Credentials;
use crate::exit::Outcome;
use crate::granted_keys::GrantedKeys;
use crate::halter_home::{halter_home, home_folder};
use crate::own_runtime::wait_here;

/// Where a session's sandbox is, and what it holds.
pub(crate) struct SandboxPlaces<'a> {
    /// The workspace, with no links in its path.
    pub(crate) workspace: &'a Path,
    /// The folder that holds the session folders.
    pub(crate) sessions_dir: &'a Path,
    /// The session's id.
    pub(crate) session_id: &'a str,
    /// The profile file.
    pub(crate) profile: &'a Path,
    /// Whether commands and edits may change the workspace, which only the `os` setting can
    /// keep them from.
    pub(crate) workspace_access: WorkspaceAccess,
    /// Whether the session may get a copy of the user's skills for commands to read.
    pub(crate) may_have_skills: bool,
    /// Whether the session may show pages, and so gets a folder where commands write their files.
    pub(crate) may_have_pages: bool,
    /// The credentials that the session's servers and its search get.
    pub(crate) credentials: &'a Credentials,
}

/// The checked sandbox for a session in `setting`, with the credentials named in `granted`,
/// or none in the `outside` setting. A command gets a stand-in for each but those handed over.
///
/// Fails with a message that names the fix when the sandbox cannot be set up, cannot start or
/// does not hold, when a name cannot be granted or can have no stand-in, or when anything is granted or the workspace
/// is read-only in the `outside` setting. The variables named in `hidden_env` never reach a
/// command.
pub(crate) fn checked_sandbox(
    setting: SandboxSetting,
    places: &SandboxPlaces<'_>,
    policy: &Policy,
    hidden_env: &[String],
    granted: &GrantedKeys,
) -> Result<Option<SessionSandbox>, Outcome> {
    granted.refuse_both_ways()?;
    let names = &granted.names();
    match setting {
        SandboxSetting::Outside if places.workspace_access == WorkspaceAccess::ReadOnly => {
            Err(Outcome::CannotRun(READ_ONLY_OUTSIDE.to_owned()))
        }
        SandboxSetting::Outside if names.is_empty() => Ok(None),
        SandboxSetting::Outside => Err(Outcome::CannotRun(GRANT_OUTSIDE.to_owned())),
        SandboxSetting::Os => {
            refuse_extension_credentials(names, policy)?;
            let sandbox = session_sandbox(places, policy, hidden_env)?
                .granting(names, std::env::vars_os(), &policy.grant_use, hidden_env)
                .and_then(|sandbox| {
                    sandbox.giving_stand_ins(&policy.keys, &granted.hand_over, || {
                        KeyFilling::of_this_machine(SystemClock)
                    })
                })
                .map_err(|error| Outcome::CannotRun(error.to_string()))?;
            let sandbox = hiding_credentials(sandbox, names, policy, places.credentials);
            check(&sandbox)?;
            Ok(Some(sandbox))
        }
    }
}

/// The `sandbox` of a session, which hides some values wherever it tells of what ran: those of the
/// credentials in `granted`, and of those of the servers and the search, which one of them can
/// answer with.
pub(crate) fn hiding_credentials(
    sandbox: SessionSandbox,
    granted: &[String],
    policy: &Policy,
    credentials: &Credentials,
) -> SessionSandbox {
    let of_extensions: Vec<String> = policy.extensions.credentials().cloned().collect();
    let environment = credentials.environment(&of_extensions);
    let names: Vec<String> = granted.iter().cloned().chain(of_extensions).collect();
    sandbox.hiding(&names, environment)
}

/// The `sandbox` with the values hidden of the credentials that the session of `manifest` was granted
/// when it began, whichever of them its commands still get.
pub(crate) fn hiding_the_grants_of(
    manifest: &Manifest,
    sandbox: SessionSandbox,
    policy: &Policy,
    credentials: &Credentials,
) -> SessionSandbox {
    let boundary = manifest.boundary.as_ref();
    let granted = boundary.map_or(&[][..], |boundary| &boundary.environment.granted);
    hiding_credentials(sandbox, granted, policy, credentials)
}

/// Fails when `granted` names a credential of a server or the search. A command that has it could
/// do what the server may do, with none of the questions about the server's tools.
fn refuse_extension_credentials(granted: &[String], policy: &Policy) -> Result<(), Outcome> {
    let of_an_extension = policy
        .extensions
        .credentials()
        .find(|name| granted.contains(name));
    match of_an_extension {
        Some(name) => Err(Outcome::CannotRun(format!(
            "commands can't be granted {name}: a server or the search uses it as a credential, and \
             commands never get those; give commands one of their own, in another variable"
        ))),
        None => Ok(()),
    }
}

/// The access `--read-only`, or line 0's record of it, gives the workspace.
pub(crate) fn workspace_access(read_only: bool) -> WorkspaceAccess {
    if read_only {
        WorkspaceAccess::ReadOnly
    } else {
        WorkspaceAccess::Writable
    }
}

/// Why `--read-only` is refused in the `outside` setting.
const READ_ONLY_OUTSIDE: &str = "--read-only needs --sandbox os: only the sandbox can keep \
    commands from changing the workspace";

/// Why `--grant` and `--hand-over` are refused in the `outside` setting.
const GRANT_OUTSIDE: &str = "--grant and --hand-over need --sandbox os: with the sandbox \
    outside, every command gets Halter's whole environment, so there is nothing to grant";

/// Removes the empty files that a Halter killed on Linux left in `workspace`. Call it before
/// anything of the workspace is read. With no home folder there is no lock to look at, so any
/// file there stays.
pub(crate) fn clear_left_stand_ins(workspace: &Path) {
    if let Ok(halter_home) = halter_home() {
        remove_left_stand_ins(&halter_home, workspace);
    }
}

/// Makes the session's temporary folder when it is not there. While the session's record is
/// locked, no other Halter removes it.
pub(crate) fn make_session_temp(session_id: &str) -> Result<(), Outcome> {
    let cannot = |problem: String| Outcome::CannotRun(format!("the os sandbox: {problem}"));
    let temp = temp_folder(&halter_home().map_err(cannot)?, session_id);
    private_folder(&temp)
        .map_err(|error| cannot(format!("cannot make {}: {error}", temp.display())))
}

/// Whether the session has a temporary folder, as while it runs or after it was cut off.
pub(crate) fn has_session_temp(session_id: &str) -> bool {
    halter_home().is_ok_and(|halter_home| temp_folder(&halter_home, session_id).exists())
}

/// Removes the session's temporary folder and those of its servers, once the session no longer
/// runs commands, and the copy of the skills when the session never started and so never took
/// it. A failure leaves a folder in Halter's home, which the next run of the same session uses
/// again.
pub(crate) fn remove_session_temp(sessions_dir: &Path, session_id: &str) {
    let _ = fs::remove_dir_all(waiting_copy(sessions_dir, session_id));
    if let Ok(halter_home) = halter_home() {
        remove_temp_unless_in_use(
            &temp_folder(&halter_home, session_id),
            sessions_dir,
            session_id,
        );
    }
}

/// Removes `temp`, the session's temporary folder, and what its servers had beside it, unless
/// another Halter has opened the session since this one closed it. That one's commands need the
/// folder.
fn remove_temp_unless_in_use(temp: &Path, sessions_dir: &Path, session_id: &str) {
    // Held while the folder goes, so no other Halter opens the session then. A session that
    // never got a folder of its own has no lock, and nobody can open it.
    let held = lock_session(sessions_dir, session_id);
    if !matches!(held, Err(RecordError::InUse { .. })) {
        // `remove_dir_all` does not follow links, so a link a command left there is removed
        // and not what it points at.
        let _ = fs::remove_dir_all(temp);
        for left in left_beside(temp) {
            let _ = fs::remove_dir_all(&left).or_else(|_| fs::remove_file(&left));
        }
    }
}

/// What was left beside `temp`: the folders for the watch's markers and for the look at a push, the
/// files with the certificates that commands trusted, and from servers and hooks that were killed
/// their own folders and the sockets of the servers' proxies.
fn left_beside(temp: &Path) -> Vec<PathBuf> {
    let (Some(beside), Some(name)) = (temp.parent(), temp.file_name()) else {
        return Vec::new();
    };
    let name = name.to_string_lossy();
    let of_hooks = format!("{name}{HOOK_FOLDER_ENDING}");
    let of_the_watch = format!("{name}{WATCH_FOLDER_ENDING}");
    let of_a_push = format!("{name}{PUSH_FOLDER_ENDING}");
    let of_a_server = format!("{name}.mcp-");
    let certificates = format!("{name}{CERTIFICATES_FILE_ENDING}");
    let entries = fs::read_dir(beside).into_iter().flatten().flatten();
    entries
        .filter(|entry| {
            let found = entry.file_name();
            let found = found.to_string_lossy();
            found == of_hooks
                || found == of_the_watch
                || found == of_a_push
                || found.starts_with(&of_a_server)
                || found.starts_with(&certificates)
        })
        .map(|entry| entry.path())
        .collect()
}

/// The sandbox of a session, with nothing granted and not checked yet. Makes the folders it needs.
pub(crate) fn session_sandbox(
    places: &SandboxPlaces<'_>,
    policy: &Policy,
    hidden_env: &[String],
) -> Result<SessionSandbox, Outcome> {
    let cannot = |problem: String| Outcome::CannotRun(format!("the os sandbox: {problem}"));
    // Found first, so a machine without it is told so before any folder is made.
    let program = sandbox_program().map_err(cannot)?;
    let halter_home = halter_home().map_err(cannot)?;
    let home = home_folder().ok_or_else(|| cannot("HOME is not set".to_owned()))?;
    let temp = temp_folder(&halter_home, places.session_id);
    let cache = cache_folder(&halter_home, places.workspace);
    let pages = places
        .may_have_pages
        .then(|| files_folder(&pages_folder(&halter_home, places.workspace)));
    for folder in [&temp, &cache].into_iter().chain(&pages) {
        private_folder(folder)
            .map_err(|error| cannot(format!("cannot make {}: {error}", folder.display())))?;
        // Halter makes a real folder, so a command put the link there, and the sandbox would let
        // this session's commands write what it points at.
        if folder.is_symlink() {
            return Err(cannot(format!(
                "{} is a link and Halter needs a folder of its own there; remove the link",
                folder.display()
            )));
        }
    }
    // The sandbox hides the sessions folder, which it can only do once the folder exists.
    private_folder(places.sessions_dir).map_err(|error| {
        cannot(format!(
            "cannot make {}: {error}",
            places.sessions_dir.display()
        ))
    })?;
    let session_folder = places.sessions_dir.join(places.session_id);
    let paths = SessionPaths {
        workspace: places.workspace.to_owned(),
        temp,
        cache,
        pages,
        home,
        halter_home,
        outputs: session_folder.join(OUTPUTS_FOLDER),
        skills: places
            .may_have_skills
            .then(|| session_folder.join(SKILLS_FOLDER)),
        sessions: places.sessions_dir.to_owned(),
        profile: places.profile.to_owned(),
    };
    let current: Vec<_> = std::env::vars_os().collect();
    let current = match AppleTools::installed() {
        Some(tools) => tools.put_in(current),
        None => current,
    };
    SessionSandbox::new(
        program,
        &paths,
        policy,
        hidden_env,
        current,
        places.workspace_access,
    )
    .map_err(|error| cannot(error.to_string()))
}

/// Runs the start-up checks on a runtime of their own, on this thread, so every sandbox they
/// start is tied to a thread that waits for it.
fn check(sandbox: &SessionSandbox) -> Result<(), Outcome> {
    let checked = wait_here(sandbox.check(&SystemClock)).map_err(Outcome::CannotRun)?;
    checked.map_err(|error| Outcome::CannotRun(error.to_string()))
}

/// The session's temporary folder, inside Halter's home so commands see no other session's.
fn temp_folder(halter_home: &Path, session_id: &str) -> PathBuf {
    halter_home.join("temp").join(session_id)
}

/// The project's cache folder.
pub(crate) fn cache_folder(halter_home: &Path, workspace: &Path) -> PathBuf {
    halter_home.join("cache").join(project_name(workspace))
}

/// The project's folder for pages.
pub(crate) fn pages_folder(halter_home: &Path, workspace: &Path) -> PathBuf {
    halter_home.join("pages").join(project_name(workspace))
}

/// The name of a project's own folders in Halter's home: the workspace's name, for a person
/// reading the folder, and a hash of its whole path, so two projects with the same name never
/// share one.
pub(crate) fn project_name(workspace: &Path) -> String {
    let name: String = workspace
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let hash = sha256_hex(workspace.as_os_str().as_encoded_bytes());
    format!("{name}-{}", &hash[..12])
}

/// Makes `folder` and its parents, readable by the user only.
pub(crate) fn private_folder(folder: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
}

#[cfg(target_os = "linux")]
pub(crate) fn sandbox_program() -> Result<SandboxProgram, String> {
    let program = installed_bubblewrap()?;
    let version = std::process::Command::new(&program)
        .arg("--version")
        .output()
        .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    let version = String::from_utf8_lossy(&version.stdout).trim().to_owned();
    if is_older_than_needed(&version) {
        return Err(format!(
            "{version} is too old: Halter needs bubblewrap {}.{} or later, which can stop a \
             command from making a user namespace",
            NEEDED_BUBBLEWRAP.0, NEEDED_BUBBLEWRAP.1
        ));
    }
    let entry = std::env::current_exe()
        .map_err(|error| format!("cannot find the halter binary: {error}"))?;
    Ok(SandboxProgram::Bubblewrap {
        program,
        version: if version.is_empty() {
            "unknown".to_owned()
        } else {
            version
        },
        entry,
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn sandbox_program() -> Result<SandboxProgram, String> {
    let entry = std::env::current_exe()
        .map_err(|error| format!("cannot find the halter binary: {error}"))?;
    Ok(SandboxProgram::Seatbelt { entry })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn sandbox_program() -> Result<SandboxProgram, String> {
    Err("this system has no sandbox Halter can use".to_owned())
}

/// The oldest bubblewrap Halter can use, as major and minor version: the first with
/// `--disable-userns`.
#[cfg(target_os = "linux")]
const NEEDED_BUBBLEWRAP: (u32, u32) = (0, 8);

/// Whether `bwrap --version` printed a version older than Halter needs. A line of another shape
/// is let through, and the start-up checks then try the sandbox itself.
#[cfg(target_os = "linux")]
fn is_older_than_needed(version: &str) -> bool {
    let Some(number) = version.strip_prefix("bubblewrap ") else {
        return false;
    };
    let mut parts = number.split('.').map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) < NEEDED_BUBBLEWRAP,
        _ => false,
    }
}

/// The folders bubblewrap is looked for in, in order: where system packages put it, and where
/// NixOS does. Not `PATH`, which can name a folder in the workspace or one the user's other
/// programs can write, and a bubblewrap found there would decide what the sandbox allows.
#[cfg(target_os = "linux")]
const SYSTEM_FOLDERS: &[&str] = &["/usr/bin", "/bin", "/run/current-system/sw/bin"];

/// The variable that names bubblewrap's file when it is installed somewhere else.
#[cfg(target_os = "linux")]
const BUBBLEWRAP_VARIABLE: &str = "HALTER_BWRAP";

/// The bubblewrap of this machine, or why there is none that Halter can use.
#[cfg(target_os = "linux")]
pub(crate) fn installed_bubblewrap() -> Result<PathBuf, String> {
    bubblewrap_program(std::env::var_os(BUBBLEWRAP_VARIABLE), SYSTEM_FOLDERS)
}

/// The bubblewrap to use: the absolute path `named` by the variable when it is set, or the
/// first one in `folders`.
#[cfg(target_os = "linux")]
fn bubblewrap_program(
    named: Option<std::ffi::OsString>,
    folders: &[&str],
) -> Result<PathBuf, String> {
    if let Some(named) = named {
        let path = PathBuf::from(named);
        if !path.is_absolute() || !path.is_file() {
            return Err(format!(
                "{BUBBLEWRAP_VARIABLE} must name bubblewrap's file by its absolute path, and \
                 {} is not one",
                path.display()
            ));
        }
        return Ok(path);
    }
    first_in(folders, "bwrap").ok_or_else(|| {
        format!(
            "bubblewrap is not installed in {}: install the bubblewrap package, set \
             {BUBBLEWRAP_VARIABLE} to where it is, or run with --sandbox outside inside a \
             container",
            folders.join(", ")
        )
    })
}

/// The first file called `name` in `folders`.
#[cfg(target_os = "linux")]
fn first_in(folders: &[&str], name: &str) -> Option<PathBuf> {
    folders
        .iter()
        .map(|folder| Path::new(folder).join(name))
        .find(|file| file.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_temporary_folder_goes_unless_another_halter_has_the_session_open() {
        let scratch =
            std::env::temp_dir().join(format!("halter-temp-in-use-{}", std::process::id()));
        let (sessions, temp) = (scratch.join("sessions"), scratch.join("temp"));
        fs::create_dir_all(sessions.join("s1")).unwrap();
        let is_kept = |session_id: &str| {
            fs::create_dir_all(temp.join("inside")).unwrap();
            remove_temp_unless_in_use(&temp, &sessions, session_id);
            temp.exists()
        };

        let other = lock_session(&sessions, "s1").unwrap();
        let while_open = is_kept("s1");
        drop(other);
        let once_closed = is_kept("s1");
        let never_started = is_kept("s2");

        fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(
            [while_open, once_closed, never_started],
            [true, false, false]
        );
    }

    #[test]
    fn what_is_left_beside_the_temporary_folder_goes_with_the_folder_of_their_session() {
        let scratch =
            std::env::temp_dir().join(format!("halter-left-by-servers-{}", std::process::id()));
        fs::create_dir_all(scratch.join("sessions")).unwrap();
        for folder in [
            "s1",
            "s1.mcp-github/cache",
            "s1.hook",
            "s1.watch/markers",
            "s1.push/project",
            "s2.push",
            "s2.mcp-github",
            "s2.hook",
            "s10",
        ] {
            fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        for file in [
            "s1.mcp-github.proxy",
            "s1.certificates-0a1b.pem",
            "s2.certificates-0a1b.pem",
        ] {
            fs::write(scratch.join(file), "").unwrap();
        }
        remove_temp_unless_in_use(&scratch.join("s1"), &scratch.join("sessions"), "s1");
        let mut left: Vec<_> = fs::read_dir(&scratch)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(
            left,
            [
                "s10",
                "s2.certificates-0a1b.pem",
                "s2.hook",
                "s2.mcp-github",
                "s2.push",
                "sessions"
            ]
        );
    }

    #[test]
    fn the_cache_folder_names_the_project_and_tells_two_of_the_same_name_apart() {
        let home = Path::new("/h/.halter");
        let one = cache_folder(home, Path::new("/work/my_app 2"));
        let two = cache_folder(home, Path::new("/other/my_app 2"));
        assert!(one.starts_with("/h/.halter/cache"));
        let name = one.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("my_app-2-"), "{name}");
        assert_eq!(name.len(), "my_app-2-".len() + 12);
        assert_ne!(one, two);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_is_found_in_the_first_folder_that_has_it_as_a_file() {
        let scratch = std::env::temp_dir().join(format!("halter-first-in-{}", std::process::id()));
        for folder in ["one", "two", "three"] {
            fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        fs::write(scratch.join("two/bwrap"), "").unwrap();
        fs::write(scratch.join("three/bwrap"), "").unwrap();
        // A folder of that name is not a program.
        fs::create_dir_all(scratch.join("one/bwrap")).unwrap();
        let folders: Vec<String> = ["one", "two", "three"]
            .iter()
            .map(|folder| scratch.join(folder).to_string_lossy().into_owned())
            .collect();
        let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
        let found = first_in(&folders, "bwrap");
        let missing = first_in(&folders, "halter-no-such-program");
        fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(found, Some(scratch.join("two/bwrap")));
        assert_eq!(missing, None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_named_bubblewrap_must_be_a_file_named_by_its_absolute_path() {
        let error = bubblewrap_program(Some("bwrap".into()), SYSTEM_FOLDERS).unwrap_err();
        assert!(error.contains("HALTER_BWRAP must name"), "{error}");
        assert!(bubblewrap_program(Some("/nonexistent/bwrap".into()), SYSTEM_FOLDERS).is_err());
        assert!(bubblewrap_program(Some("/".into()), SYSTEM_FOLDERS).is_err());
        assert_eq!(
            bubblewrap_program(Some("/bin/sh".into()), &[]),
            Ok(PathBuf::from("/bin/sh"))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_bubblewrap_names_where_it_was_looked_for() {
        let error =
            bubblewrap_program(None, &["/nonexistent/one", "/nonexistent/two"]).unwrap_err();
        assert_eq!(
            error,
            "bubblewrap is not installed in /nonexistent/one, /nonexistent/two: install the \
             bubblewrap package, set HALTER_BWRAP to where it is, or run with --sandbox outside \
             inside a container"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_bubblewrap_without_the_user_namespace_switch_is_too_old() {
        assert!(is_older_than_needed("bubblewrap 0.6.1"));
        assert!(is_older_than_needed("bubblewrap 0.7.0"));
        assert!(!is_older_than_needed("bubblewrap 0.8.0"));
        assert!(!is_older_than_needed("bubblewrap 0.11.0"));
        assert!(!is_older_than_needed("bubblewrap 1.0"));
        assert!(!is_older_than_needed("something else"));
    }

    #[test]
    fn each_session_has_its_own_temporary_folder() {
        let home = Path::new("/h/.halter");
        assert_eq!(temp_folder(home, "s1"), Path::new("/h/.halter/temp/s1"));
        assert_ne!(temp_folder(home, "s1"), temp_folder(home, "s2"));
    }
}
