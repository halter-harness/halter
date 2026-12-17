//! The Seatbelt profile that holds a session's commands on macOS, passed to `sandbox-exec`.
//!
//! The profile starts from deny-everything. Codex's base profile, which it adapted from
//! Chromium's, is the reference for what an ordinary command needs beyond the file rules
//! (Apache-2.0; see github.com/openai/codex, codex-rs/sandboxing/src/seatbelt_base_policy.sbpl).
//!
//! Every path reaches the profile as a `-D` parameter rather than inside its text, so no path
//! can change the profile's meaning however it is spelled.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::sandbox::file_rules::FileRules;

/// The only `sandbox-exec` Halter uses. One found through `PATH` could be anyone's.
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// What every command may do, whatever the session's rules.
///
/// Reads, processes, signals and process information stay within what the sandbox allows.
/// The system values and services listed are the ones ordinary tools read at start: the
/// processor and the system's version for compilers and runtimes, the user directory for
/// `id` and `whoami`, and the shared semaphores Python's multiprocessing uses.
const BASE_RULES: &str = r#"(version 1)
(deny default)
(allow process-exec)
(allow process-fork)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))
(allow file-write-data (require-all (path "/dev/null") (vnode-type CHARACTER-DEVICE)))
(allow sysctl-read
  (sysctl-name-prefix "hw.")
  (sysctl-name "machdep.cpu.brand_string")
  (sysctl-name "kern.argmax")
  (sysctl-name "kern.hostname")
  (sysctl-name "kern.maxfilesperproc")
  (sysctl-name "kern.maxproc")
  (sysctl-name "kern.osproductversion")
  (sysctl-name "kern.osrelease")
  (sysctl-name "kern.ostype")
  (sysctl-name "kern.osvariant_status")
  (sysctl-name "kern.osversion")
  (sysctl-name "kern.secure_kernel")
  (sysctl-name "kern.sysv.semmns")
  (sysctl-name "kern.usrstack64")
  (sysctl-name "kern.version")
  (sysctl-name "sysctl.proc_cputype")
  (sysctl-name "vm.loadavg")
  (sysctl-name-prefix "kern.proc.pgrp.")
  (sysctl-name-prefix "kern.proc.pid."))
(allow sysctl-write (sysctl-name "kern.grade_cputype"))
(allow mach-lookup
  (global-name "com.apple.system.opendirectoryd.libinfo")
  (global-name "com.apple.bsd.dirhelper"))
(allow ipc-posix-sem)
"#;

/// The terminal's device files. A command that can open the terminal can push keys into it,
/// such as a `y` into Halter's question, so they are denied even for reading.
const TERMINAL_RULES: &str = r#"(deny file-read* file-write* file-ioctl
  (literal "/dev/tty")
  (literal "/dev/ptmx")
  (regex #"^/dev/ttys[0-9]+$")
  (regex #"^/dev/pty"))
"#;

/// A session's Seatbelt profile and the paths it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seatbelt {
    profile: String,
    parameters: Vec<(String, PathBuf)>,
}

impl Seatbelt {
    /// The profile for `rules`. Paths are resolved once, now, so `/tmp` and `/var` match under
    /// their real names under `/private`.
    pub fn new(rules: &FileRules) -> Seatbelt {
        let mut profile = Profile::default();
        profile.text.push_str(BASE_RULES);
        // Reads are open everywhere but the hidden paths.
        profile.text.push_str("(allow file-read*)\n");
        profile.allow_writes(rules);
        profile.pin_protected(rules);
        profile.deny_hidden(&rules.hidden);
        profile.allow_readable(&rules.readable);
        profile.allow_unix_sockets(rules);
        profile.text.push_str(TERMINAL_RULES);
        Seatbelt {
            profile: profile.text,
            parameters: profile.parameters,
        }
    }

    /// The arguments to `sandbox-exec` before the command.
    pub fn arguments(&self) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = vec!["-p".into(), self.profile.clone().into()];
        for (name, path) in &self.parameters {
            let mut parameter = OsString::from(format!("-D{name}="));
            parameter.push(path);
            arguments.push(parameter);
        }
        arguments
    }

    /// The profile's text, without the paths.
    pub fn profile(&self) -> &str {
        &self.profile
    }
}

/// A profile being written, with its parameters.
#[derive(Debug, Default)]
struct Profile {
    text: String,
    parameters: Vec<(String, PathBuf)>,
}

impl Profile {
    /// Adds one rule on a line of its own.
    fn add(&mut self, rule: &str) {
        self.text.push_str(rule);
        self.text.push('\n');
    }

    /// Adds a parameter for `path`, under each name the system gives it, and returns the
    /// filters that match the path or anything under it.
    fn under(&mut self, prefix: &str, path: &Path) -> Vec<String> {
        let mut filters = Vec::new();
        for name in names_of(path) {
            let parameter = format!("{prefix}_{}", self.parameters.len());
            filters.push(format!("(subpath (param \"{parameter}\"))"));
            self.parameters.push((parameter, name));
        }
        filters
    }

    /// Each writable folder may be written, except the protected paths inside it. A protected
    /// path is left out with its own name too, so a missing one cannot be made, and so is the
    /// first missing folder on the way to it, so `mkdir -p .git/hooks` cannot leave a `.git`.
    fn allow_writes(&mut self, rules: &FileRules) {
        let mut except = Vec::new();
        let mut blocked: Vec<PathBuf> = rules
            .protected
            .iter()
            .map(|path| blocked_part(rules, path))
            .collect();
        // Two protected paths in the same missing folder block that folder once.
        blocked.dedup();
        for path in blocked {
            for filter in self.under("PROTECTED", &path) {
                except.push(format!(
                    "(require-not {})",
                    filter.replace("subpath", "literal")
                ));
                except.push(format!("(require-not {filter})"));
            }
        }
        let writable: Vec<PathBuf> = rules.all_writable().map(Path::to_owned).collect();
        let mut allowed = Vec::new();
        for folder in &writable {
            allowed.extend(self.under("WRITABLE", folder));
        }
        let anywhere = format!("(require-any {})", allowed.join(" "));
        self.add(&format!(
            "(allow file-write* (require-all {anywhere} {}))",
            except.join(" ")
        ));
    }

    /// Every folder between the workspace and a protected path is pinned: it cannot be
    /// removed or renamed, so `.git` cannot be moved aside and replaced by one with a hook.
    fn pin_protected(&mut self, rules: &FileRules) {
        for path in &rules.protected {
            for folder in rules.folders_between(path) {
                for name in names_of(&folder) {
                    let parameter = format!("PINNED_{}", self.parameters.len());
                    self.add(&format!(
                        "(deny file-write-unlink (require-all (literal (param \"{parameter}\")) (vnode-type DIRECTORY)))"
                    ));
                    self.parameters.push((parameter, name));
                }
            }
        }
    }

    /// The hidden paths can be neither read nor written, under any of their names.
    fn deny_hidden(&mut self, hidden: &[PathBuf]) {
        for path in hidden {
            for filter in self.under("HIDDEN", path) {
                self.add(&format!("(deny file-read* file-write* {filter})"));
            }
        }
    }

    /// The readable folders inside hidden ones, such as the session's saved outputs inside
    /// Halter's home. A later rule wins, so this comes after the denials.
    fn allow_readable(&mut self, readable: &[PathBuf]) {
        for path in readable {
            for filter in self.under("READABLE", path) {
                self.add(&format!("(allow file-read* {filter})"));
            }
        }
    }

    /// A Unix socket can be made or reached only inside the workspace and the temporary
    /// folder, so the Docker socket and the SSH agent's socket are out of reach.
    fn allow_unix_sockets(&mut self, rules: &FileRules) {
        for folder in [&rules.workspace, &rules.temp] {
            for filter in self.under("SOCKETS", folder) {
                self.add(&format!(
                    "(allow network-bind (local unix-socket {filter}))\n\
                     (allow network-outbound (remote unix-socket {filter}))"
                ));
            }
        }
    }
}

/// What to leave out of the writes for a protected path: the path itself, or the first folder
/// on the way to it that does not exist yet, which holds the path.
fn blocked_part(rules: &FileRules, path: &Path) -> PathBuf {
    rules
        .folders_between(path)
        .into_iter()
        .find(|folder| std::fs::symlink_metadata(folder).is_err())
        .unwrap_or_else(|| path.to_owned())
}

/// The names a path has: as given, and with its links followed when that differs. A path that
/// does not exist yet is resolved through its nearest existing parent.
fn names_of(path: &Path) -> Vec<PathBuf> {
    let resolved = resolve(path);
    if resolved == path {
        vec![path.to_owned()]
    } else {
        vec![path.to_owned(), resolved]
    }
}

fn resolve(path: &Path) -> PathBuf {
    if let Ok(resolved) = path.canonicalize() {
        return resolved;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => resolve(parent).join(name),
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> FileRules {
        FileRules {
            workspace: PathBuf::from("/nonexistent/work"),
            temp: PathBuf::from("/nonexistent/temp"),
            writable: vec![PathBuf::from("/nonexistent/cache")],
            readable: Vec::new(),
            protected: vec![PathBuf::from("/nonexistent/work/.git/hooks")],
            hidden: vec![PathBuf::from("/nonexistent/home/.ssh")],
        }
    }

    fn parameter_for(seatbelt: &Seatbelt, path: &str) -> Vec<String> {
        seatbelt
            .parameters
            .iter()
            .filter(|(_, value)| value == Path::new(path))
            .map(|(name, _)| name.clone())
            .collect()
    }

    #[test]
    fn no_path_appears_in_the_profile_text() {
        let seatbelt = Seatbelt::new(&rules());
        assert!(!seatbelt.profile().contains("/nonexistent"));
        assert!(
            seatbelt
                .arguments()
                .iter()
                .any(|argument| argument.to_string_lossy().ends_with("=/nonexistent/work"))
        );
    }

    /// A workspace with `.git/hooks` in it, removed when dropped.
    struct GitWorkspace(PathBuf);

    impl GitWorkspace {
        fn new(name: &str) -> GitWorkspace {
            let path =
                std::env::temp_dir().join(format!("halter-seatbelt-{}-{name}", std::process::id()));
            std::fs::create_dir_all(path.join(".git/hooks")).unwrap();
            GitWorkspace(path)
        }

        fn rules(&self) -> FileRules {
            FileRules {
                workspace: self.0.clone(),
                protected: vec![self.0.join(".git/hooks"), self.0.join(".git/config")],
                ..rules()
            }
        }
    }

    impl Drop for GitWorkspace {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn left_out_of_writes(seatbelt: &Seatbelt, path: &Path) -> bool {
        let names = parameter_for(seatbelt, &path.to_string_lossy());
        names.iter().any(|name| {
            let profile = seatbelt.profile();
            profile.contains(&format!("(require-not (literal (param \"{name}\")))"))
                && profile.contains(&format!("(require-not (subpath (param \"{name}\")))"))
        })
    }

    #[test]
    fn a_protected_path_is_left_out_of_the_writes_by_name_and_below() {
        let workspace = GitWorkspace::new("protected");
        let seatbelt = Seatbelt::new(&workspace.rules());
        assert!(left_out_of_writes(
            &seatbelt,
            &workspace.0.join(".git/hooks")
        ));
        assert!(left_out_of_writes(
            &seatbelt,
            &workspace.0.join(".git/config")
        ));
        assert!(!left_out_of_writes(&seatbelt, &workspace.0.join(".git")));
    }

    #[test]
    fn a_missing_folder_on_the_way_to_a_protected_path_is_left_out_whole() {
        let seatbelt = Seatbelt::new(&rules());
        assert!(left_out_of_writes(
            &seatbelt,
            Path::new("/nonexistent/work/.git")
        ));
    }

    #[test]
    fn the_folders_on_the_way_to_a_protected_path_are_pinned() {
        let workspace = GitWorkspace::new("pinned");
        let seatbelt = Seatbelt::new(&workspace.rules());
        let names = parameter_for(&seatbelt, &workspace.0.join(".git").to_string_lossy());
        assert!(names.iter().any(|name| seatbelt.profile().contains(&format!(
            "(deny file-write-unlink (require-all (literal (param \"{name}\")) (vnode-type DIRECTORY)))"
        ))));
    }

    #[test]
    fn a_hidden_path_is_denied_to_reads_and_writes() {
        let seatbelt = Seatbelt::new(&rules());
        let names = parameter_for(&seatbelt, "/nonexistent/home/.ssh");
        let name = names.first().expect("the hidden path has a parameter");
        assert!(seatbelt.profile().contains(&format!(
            "(deny file-read* file-write* (subpath (param \"{name}\")))"
        )));
    }

    #[test]
    fn a_path_through_a_link_is_named_both_ways() {
        let scratch = std::env::temp_dir().join(format!("halter-seatbelt-{}", std::process::id()));
        std::fs::create_dir_all(scratch.join("real")).unwrap();
        let link = scratch.join("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(scratch.join("real"), &link).unwrap();
        let names = names_of(&link.join("missing"));
        let _ = std::fs::remove_dir_all(&scratch);
        assert_eq!(names.len(), 2, "{names:?}");
        assert_eq!(names[0], link.join("missing"));
        assert!(names[1].ends_with("real/missing"), "{names:?}");
    }
}
