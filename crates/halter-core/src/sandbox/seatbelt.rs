//! The Seatbelt profile that holds a session's commands on macOS, passed to `sandbox-exec`.
//!
//! The profile starts from deny-everything. Codex's base profile, which it adapted from
//! Chromium's, is the reference for what an ordinary command needs beyond the file rules
//! (Apache-2.0; see github.com/openai/codex, codex-rs/sandboxing/src/seatbelt_base_policy.sbpl).
//!
//! Every path reaches the profile as a `-D` parameter rather than inside its text, so no path
//! can change the profile's meaning however it is spelled.

use std::ffi::OsString;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};

use crate::extension_install::CertificateCheck;
use crate::sandbox::bubblewrap::PROGRAM_MODE;
use crate::sandbox::entry_status::STATUS_FD_FLAG;
use crate::sandbox::extension_files::{ExtensionFiles, system_folders};
use crate::sandbox::file_rules::{FileRules, WorkspaceAccess};
use crate::sandbox::own_ports::MemberNumbers;
use crate::sandbox::pause_pipes::PauseNumbers;
use crate::sandbox::process_lists::ListNumbers;

/// The only `sandbox-exec` Halter uses. One found through `PATH` could be anyone's.
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// What everything in a sandbox may do, whatever the rules for its files.
///
/// Processes, signals and process information stay within what the sandbox allows. Denying
/// everything leaves process information open, so it has a rule of its own, as in Apple's
/// profiles. That rule also decides what launchd tells of its jobs. macOS shows what a process
/// started with when either that rule or the one for system values lets it, so no system value
/// listed here may start with `kern.procargs`. Those under `kern.proc.pid.` still show a
/// command the name, parent and user of any process, but not its arguments or environment.
/// A command may write to its own open files by name, as `echo x > /dev/stderr` does: opening
/// one of those names only copies a file the command already holds.
/// The system values and services listed are the ones ordinary tools read at start: the
/// processor and the system's version for compilers and runtimes, the user directory for
/// `id` and `whoami`, and the shared semaphores Python's multiprocessing uses.
const BASE_RULES: &str = r#"(version 1)
(deny default)
(allow process-fork)
(allow signal (target same-sandbox))
(deny process-info*)
(allow process-info* (target same-sandbox))
(allow file-write-data (require-all (path "/dev/null") (vnode-type CHARACTER-DEVICE)))
(allow file-write-data
  (literal "/dev/stdout")
  (literal "/dev/stderr")
  (regex #"^/dev/fd/[0-9]+$"))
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

/// What a program that sees only the system's own folders needs besides them: the top folder,
/// which the loader reads, the devices every program may open, the usual names of folders under
/// `/private`, and the link to Apple's developer tools. The disk's own name for the user's files
/// lies in one of the system's folders, and is closed again.
const SYSTEM_RULES: &str = r#"(allow file-read*
  (literal "/")
  (literal "/dev")
  (literal "/dev/null")
  (literal "/dev/zero")
  (literal "/dev/random")
  (literal "/dev/urandom")
  (literal "/dev/stdin")
  (literal "/dev/stdout")
  (literal "/dev/stderr")
  (subpath "/dev/fd")
  (literal "/etc")
  (literal "/tmp")
  (literal "/var")
  (literal "/private/var/db/xcode_select_link"))
(deny file-read* process-exec (subpath "/System/Volumes/Data"))
"#;

/// The file numbers of the pipes that the halter binary inside is given, as Halter has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassedPipes {
    /// Where it writes how bash ended.
    pub status: RawFd,
    /// Over which Halter has everything inside paused, for a sandbox that may be.
    pub pause: Option<PauseNumbers>,
    /// Over which the binary asks for the system's processes, to pause those inside.
    pub lists: Option<ListNumbers>,
    /// Over which Halter asks who is inside, for a job that serves ports.
    pub members: Option<MemberNumbers>,
}

/// What a command may reach over the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    /// The port of Halter's proxy on the loopback address, or none when commands reach no
    /// host at all.
    pub proxy_port: Option<u16>,
    /// Whether commands may use every port of the loopback address, as a project's policy can
    /// allow, so a command can start a local server and reach it.
    pub loopback: bool,
}

impl Network {
    /// No network at all.
    pub const NONE: Network = Network {
        proxy_port: None,
        loopback: false,
    };
}

/// The system services that check a TLS certificate, open when commands can reach hosts.
/// Programs written in Go or Swift, such as `terraform` and `gh`, ask them whether a host's
/// certificate is trusted. They can fetch revocation lists themselves, so they are also a
/// narrow way out that the proxy does not see. `com.apple.SecurityServer` stays closed: it
/// also hands out keychain items, such as the tokens `git` and `gh` store there.
const TRUST_RULES: &str = r#"(allow mach-lookup
  (global-name "com.apple.trustd.agent")
  (global-name "com.apple.ocspd"))"#;

/// What Chromium's processes find each other by, when it is started for a test. Each start makes
/// such a name with its process number and answers only to the processes it started. A command
/// that takes a name first keeps that one browser from starting, and learns nothing. Chrome, as
/// the user has it, goes by another name.
///
/// The system value says whether the machine is a virtual one. Chromium asks when a page loads a
/// file such as a style sheet, and ends the page when it gets no answer.
const TEST_BROWSER_RULES: &str = r#"(allow mach-register mach-lookup
  (global-name-regex #"^org\.chromium\.Chromium\.MachPortRendezvousServer\.[0-9]+$"))
(allow sysctl-read (sysctl-name "kern.hv_vmm_present"))"#;

/// The name of the parameter that holds the halter binary's path.
const ENTRY_PARAMETER: &str = "ENTRY";

/// A session's Seatbelt profile, the paths it names, and the halter binary that runs first
/// inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seatbelt {
    profile: String,
    parameters: Vec<(String, PathBuf)>,
    entry: PathBuf,
}

impl Seatbelt {
    /// The profile for `rules` and `network`, under which the halter binary at `entry` starts each command.
    /// Paths are resolved once, now, so `/tmp` and `/var` match under their real names under
    /// `/private`.
    pub fn new(rules: &FileRules, entry: &Path, network: Network) -> Seatbelt {
        let mut profile = Profile::opening("file-read*");
        // Every program can be started, and reads are open everywhere but the hidden paths.
        profile
            .text
            .push_str("(allow process-exec)\n(allow file-read*)\n");
        profile.place_rules(rules);
        profile.show_ways_in(rules);
        profile.pin_folders(rules);
        profile.keep_writable_folders(rules);
        profile.allow_unix_sockets(rules);
        profile.allow_network(network);
        profile.finish(entry)
    }

    /// This profile, and with it a command can start Chromium as a test does.
    #[must_use]
    pub(crate) fn with_test_browsers(mut self) -> Seatbelt {
        self.profile.push_str(TEST_BROWSER_RULES);
        self.profile.push('\n');
        self
    }

    /// The profile for the program of an extension, started by the same halter binary. The
    /// program sees `files` and the system's own folders. It can't open, list or start anything
    /// else, though it learns that the folders above what it sees are there. It reaches nothing
    /// but its proxy at `proxy_port`, and the system's certificate check when that is what checks
    /// for it. Without a proxy it reaches neither.
    #[must_use]
    pub(crate) fn for_extension(
        &self,
        files: &ExtensionFiles,
        proxy_port: Option<u16>,
        certificate_check: CertificateCheck,
    ) -> Seatbelt {
        let rules = &files.rules;
        let mut profile = Profile::opening("file-read* process-exec");
        profile.open_system_folders();
        profile.show_folders_above(files);
        profile.place_rules(rules);
        profile.show_ways_in(rules);
        profile.pin_folders(rules);
        profile.keep_writable_folders(rules);
        profile.allow_unix_sockets(rules);
        if let Some(port) = proxy_port {
            profile.allow_proxy(port);
            if certificate_check == CertificateCheck::System {
                profile.add(TRUST_RULES);
            }
        }
        profile.finish(&self.entry)
    }

    /// The profile for the same halter binary under `rules`, with no network and no test browsers.
    #[must_use]
    pub fn under(&self, rules: &FileRules) -> Seatbelt {
        Seatbelt::new(rules, &self.entry, Network::NONE)
    }

    /// The profile for a job of the same session under `rules` and `network`. It can start Chromium
    /// as a test does where this one can.
    #[must_use]
    pub(crate) fn for_job(&self, rules: &FileRules, network: Network) -> Seatbelt {
        let seatbelt = Seatbelt::new(rules, &self.entry, network);
        if self.profile.contains(TEST_BROWSER_RULES) {
            seatbelt.with_test_browsers()
        } else {
            seatbelt
        }
    }

    /// The same profile, under which a command also reaches these `ports` of the computer.
    #[must_use]
    pub(crate) fn reaching(&self, ports: &[u16]) -> Seatbelt {
        let mut seatbelt = self.clone();
        for port in ports {
            seatbelt.profile.push_str(&outbound_rule(*port));
        }
        seatbelt
    }

    /// The same profile, under which a job also serves these `ports` of the computer and reaches
    /// them itself, over TCP alone. A server usually listens on every address, and the
    /// inbound rule names the computer's own to keep other computers out.
    #[must_use]
    pub(crate) fn serving(&self, ports: &[u16]) -> Seatbelt {
        let mut seatbelt = self.reaching(ports);
        for port in ports {
            seatbelt.profile.push_str(&inbound_rules(*port));
        }
        seatbelt
    }

    /// The arguments to `sandbox-exec` before bash's own: the profile, its paths, and the
    /// halter binary's hidden mode, which starts bash and, once bash has ended, ends every
    /// process the command left. A stop gives the processes `grace_ms` between the polite
    /// signal and the kill. The mode is told the numbers of the `pipes`.
    pub fn arguments(&self, grace_ms: u128, pipes: PassedPipes) -> Vec<OsString> {
        let PassedPipes {
            status,
            pause,
            lists,
            members,
        } = pipes;
        let mut arguments = self.profile_arguments();
        arguments.push(self.entry.clone().into_os_string());
        arguments.push("seatbelt-entry".into());
        arguments.push(format!("--grace-ms={grace_ms}").into());
        arguments.push(format!("{STATUS_FD_FLAG}={status}").into());
        arguments.extend(pause.into_iter().flat_map(PauseNumbers::arguments));
        arguments.extend(lists.into_iter().flat_map(ListNumbers::arguments));
        arguments.extend(members.into_iter().flat_map(MemberNumbers::arguments));
        arguments.push("--".into());
        arguments
    }

    /// The arguments to `sandbox-exec` that run `mode` under the profile: one of the halter
    /// binary's hidden modes that read their requests on standard input.
    pub fn mode_arguments(&self, mode: &str) -> Vec<OsString> {
        let mut arguments = self.profile_arguments();
        arguments.push(self.entry.clone().into_os_string());
        arguments.push(mode.into());
        arguments
    }

    /// The arguments to `sandbox-exec` before an extension's program and its own arguments.
    pub(crate) fn program_arguments(&self, status: Option<RawFd>) -> Vec<OsString> {
        let mut arguments = self.mode_arguments(PROGRAM_MODE);
        if let Some(status) = status {
            arguments.push(format!("{STATUS_FD_FLAG}={status}").into());
        }
        arguments.push("--".into());
        arguments
    }

    /// The profile and its paths.
    fn profile_arguments(&self) -> Vec<OsString> {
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
#[derive(Debug)]
struct Profile {
    text: String,
    parameters: Vec<(String, PathBuf)>,
    /// What is allowed for a path that is open, and denied for one that is hidden.
    reading: &'static str,
}

impl Profile {
    /// A profile that has only the base rules, and that opens a path for `reading`.
    fn opening(reading: &'static str) -> Profile {
        Profile {
            text: BASE_RULES.to_owned(),
            parameters: Vec::new(),
            reading,
        }
    }

    /// Adds one rule on a line of its own.
    fn add(&mut self, rule: &str) {
        self.text.push_str(rule);
        self.text.push('\n');
    }

    /// Ends the profile with the rules that hold whatever stands before them. The halter binary
    /// at `entry` has to load even when it is installed in a hidden folder. Reading it shows
    /// nothing a command could not download.
    fn finish(mut self, entry: &Path) -> Seatbelt {
        self.add(&format!(
            "(allow file-read* process-exec (literal (param \"{ENTRY_PARAMETER}\")))"
        ));
        self.parameters
            .push((ENTRY_PARAMETER.to_owned(), entry.to_owned()));
        self.text.push_str(TERMINAL_RULES);
        Seatbelt {
            profile: self.text,
            parameters: self.parameters,
            entry: entry.to_owned(),
        }
    }

    /// Opens the system's own folders to a program that sees nothing else.
    fn open_system_folders(&mut self) {
        for folder in system_folders() {
            for filter in self.under("SYSTEM", folder) {
                self.add(&format!("(allow {} {filter})", self.reading));
            }
        }
        self.text.push_str(SYSTEM_RULES);
    }

    /// Lets a program look at each folder above what it sees, but not list it, and follow the
    /// links that lead there. Node and Python look at every folder on the way to a file.
    fn show_folders_above(&mut self, files: &ExtensionFiles) {
        let mut folders: Vec<PathBuf> = files
            .rules
            .all_writable()
            .chain([files.rules.workspace.as_path()])
            .chain(files.rules.readable.iter().map(PathBuf::as_path))
            .chain(files.links.keys().map(PathBuf::as_path))
            .flat_map(names_of)
            .chain(system_folders().flat_map(names_of))
            .flat_map(|path| {
                let above = path.ancestors().skip(1);
                above.map(Path::to_owned).collect::<Vec<_>>()
            })
            .collect();
        folders.sort();
        folders.dedup();
        for folder in folders {
            let parameter = format!("ABOVE_{}", self.parameters.len());
            self.add(&format!(
                "(allow file-read-metadata (literal (param \"{parameter}\")))"
            ));
            self.parameters.push((parameter, folder));
        }
        for link in files.links.keys() {
            let parameter = format!("LINK_{}", self.parameters.len());
            self.add(&format!(
                "(allow file-read* (literal (param \"{parameter}\")))"
            ));
            self.parameters.push((parameter, link.clone()));
        }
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

    /// The rules for the writable, readable and hidden paths, from the shortest path to the
    /// longest. A later rule wins in a profile, so the deeper of two nested paths decides:
    /// a hidden file inside the workspace stays hidden, and the session's temporary folder
    /// inside Halter's hidden home can still be used.
    fn place_rules(&mut self, rules: &FileRules) {
        let except = self.protected_exceptions(rules);
        let reading = self.reading;
        let mut places: Vec<(&Path, Place)> = Vec::new();
        places.extend(rules.all_writable().map(|path| (path, Place::Writable)));
        // Denied writes too, so a writable folder the policy names above the workspace does
        // not open it.
        if rules.workspace_access == WorkspaceAccess::ReadOnly {
            places.push((rules.workspace.as_path(), Place::ReadOnly));
        }
        places.extend(
            rules
                .readable
                .iter()
                .map(|path| (path.as_path(), Place::Readable)),
        );
        places.extend(
            rules
                .hidden
                .iter()
                .map(|path| (path.as_path(), Place::Hidden)),
        );
        // Stable, and hidden last among equals, so a path both hidden and open stays hidden.
        places.sort_by_key(|(path, place)| (path.components().count(), *place));
        for (path, place) in places {
            for filter in self.under(place.prefix(), path) {
                match place {
                    Place::Writable => {
                        self.add(&format!("(allow {reading} {filter})"));
                        // A read-only workspace has no protected paths, so nothing to leave out.
                        if except.is_empty() {
                            self.add(&format!("(allow file-write* {filter})"));
                        } else {
                            self.add(&format!(
                                "(allow file-write* (require-all {filter} {except}))"
                            ));
                        }
                    }
                    Place::Readable => self.add(&format!("(allow {reading} {filter})")),
                    Place::ReadOnly => {
                        self.add(&format!("(allow {reading} {filter})"));
                        self.add(&format!("(deny file-write* {filter})"));
                    }
                    Place::Hidden => self.add(&format!("(deny {reading} file-write* {filter})")),
                }
            }
        }
    }

    /// Lets a program look at each hidden folder above an open path, but not list it. A program
    /// that follows a path from the top, as git does with its store, looks at every folder on
    /// the way.
    fn show_ways_in(&mut self, rules: &FileRules) {
        let mut folders: Vec<&Path> = rules
            .all_writable()
            // Every session reads its workspace, also one that may not write it.
            .chain([rules.workspace.as_path()])
            .chain(rules.readable.iter().map(PathBuf::as_path))
            .flat_map(|path| path.ancestors().skip(1))
            .filter(|folder| rules.hidden.iter().any(|hidden| folder.starts_with(hidden)))
            .collect();
        folders.sort();
        folders.dedup();
        for folder in folders {
            for name in names_of(folder) {
                let parameter = format!("WAY_IN_{}", self.parameters.len());
                self.add(&format!(
                    "(allow file-read-metadata (literal (param \"{parameter}\")))"
                ));
                self.parameters.push((parameter, name));
            }
        }
    }

    /// The filters that leave each protected path out of the writes. A protected path is left
    /// out with its own name too, so a missing one cannot be made, and so is the first missing
    /// folder on the way to it, so `mkdir -p .git/hooks` cannot leave a `.git`.
    fn protected_exceptions(&mut self, rules: &FileRules) -> String {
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
        except.join(" ")
    }

    /// The workspace and every folder above it, a writable folder, a protected path or a hidden
    /// path are pinned:
    /// they cannot be removed or renamed. Every rule here matches a path, so a folder moved
    /// aside would take what is under it out of reach of its rules: `mv .git x` and a new
    /// `.git` with a hook, or the workspace moved into the temporary folder, its hooks
    /// written and the folder moved back. Making one is denied too, so a swap that puts another
    /// folder in its place, as `renamex_np` with `RENAME_SWAP` does, fails as well.
    fn pin_folders(&mut self, rules: &FileRules) {
        let mut folders: Vec<&Path> = vec![rules.workspace.as_path()];
        for path in rules.protected.iter().chain(&rules.hidden) {
            folders.extend(path.ancestors().skip(1));
        }
        folders.extend(rules.workspace.ancestors().skip(1));
        // One that is missing stays free to be made.
        folders.extend(
            rules
                .all_writable()
                .flat_map(|path| path.ancestors().skip(1))
                .filter(|folder| folder.is_dir()),
        );
        folders.sort();
        folders.dedup();
        for folder in folders {
            for name in names_of(folder) {
                let parameter = format!("PINNED_{}", self.parameters.len());
                self.add(&format!(
                    "(deny file-write-unlink file-write-create (require-all (literal (param \"{parameter}\")) (vnode-type DIRECTORY)))"
                ));
                self.parameters.push((parameter, name));
            }
        }
    }

    /// What stands at a writable folder's path stays there, and no link can take its place. The
    /// next session follows links to find its writable folders, so its commands could then
    /// write whatever the link points at. The same holds for a folder above it that is still
    /// missing and that a command may make. A link inside a folder that is moved into place
    /// gets by, since only the folder is checked, and the next session refuses to start on it.
    ///
    /// Both rules are needed. A path with nothing at it has nothing to keep, so only the second
    /// stops a link there. When a folder and a link swap places, macOS 15 checks what is made
    /// by the kind of what arrives and macOS 26 by the kind of what leaves, so only the first
    /// stops that on both.
    fn keep_writable_folders(&mut self, rules: &FileRules) {
        let mut folders: Vec<&Path> = rules.all_writable().collect();
        folders.extend(
            rules
                .all_writable()
                .flat_map(|path| path.ancestors().skip(1))
                .filter(|folder| !folder.is_dir()),
        );
        folders.sort();
        folders.dedup();
        for folder in folders {
            for name in names_of(folder) {
                let parameter = format!("KEPT_{}", self.parameters.len());
                self.add(&format!(
                    "(deny file-write-unlink (literal (param \"{parameter}\")))\n\
                     (deny file-write-create (require-all (literal (param \"{parameter}\")) (vnode-type SYMLINK)))"
                ));
                self.parameters.push((parameter, name));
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

    /// Opens the proxy's port and, when the policy says so, the rest of the loopback address.
    /// Names cannot be looked up, since no lookup service is allowed: a client that uses the
    /// proxy leaves that to the proxy.
    fn allow_proxy(&mut self, port: u16) {
        self.add(&format!(
            "(allow network-outbound (remote ip \"localhost:{port}\"))"
        ));
    }

    fn allow_network(&mut self, network: Network) {
        if let Some(port) = network.proxy_port {
            self.allow_proxy(port);
            self.add(TRUST_RULES);
        }
        if network.loopback {
            // A server usually binds every address. Connections still come only from this
            // machine, since the inbound and outbound rules name the loopback address.
            self.add(
                "(allow network-bind (local ip \"*:*\"))\n\
                 (allow network-inbound (local ip \"localhost:*\"))\n\
                 (allow network-outbound (remote ip \"localhost:*\"))",
            );
        }
    }
}

/// The rules that let a job serve `port`.
fn inbound_rules(port: u16) -> String {
    format!(
        "(allow network-bind (local tcp \"*:{port}\"))\n\
         (allow network-inbound (local tcp \"localhost:{port}\"))\n"
    )
}

/// The rule that lets a command connect to `port` of the computer's own addresses.
fn outbound_rule(port: u16) -> String {
    format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n")
}

/// How a path is open to the commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Writable,
    Readable,
    ReadOnly,
    Hidden,
}

impl Place {
    /// The start of the names of this place's parameters.
    fn prefix(self) -> &'static str {
        match self {
            Place::Writable => "WRITABLE",
            Place::Readable => "READABLE",
            Place::ReadOnly => "READ_ONLY",
            Place::Hidden => "HIDDEN",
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
    use std::collections::BTreeMap;

    const ENTRY: &str = "/nonexistent/bin/halter";

    const ONLY_A_STATUS: PassedPipes = PassedPipes {
        status: 9,
        pause: None,
        lists: None,
        members: None,
    };

    fn rules() -> FileRules {
        FileRules {
            workspace: PathBuf::from("/nonexistent/work"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/nonexistent/temp"),
            writable: vec![PathBuf::from("/nonexistent/cache")],
            readable: Vec::new(),
            protected: vec![PathBuf::from("/nonexistent/work/.git/hooks")],
            hidden: vec![PathBuf::from("/nonexistent/home/.ssh")],
            apple_folders: Vec::new(),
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
        let seatbelt = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE);
        assert!(!seatbelt.profile().contains("/nonexistent"));
        assert!(
            seatbelt
                .arguments(2000, ONLY_A_STATUS)
                .iter()
                .any(|argument| argument.to_string_lossy().ends_with("=/nonexistent/work"))
        );
    }

    #[test]
    fn the_halter_binary_starts_bash_and_can_be_read_even_when_hidden() {
        let seatbelt = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE);
        let arguments = seatbelt.arguments(2000, ONLY_A_STATUS);
        let tail: Vec<_> = arguments[arguments.len() - 5..]
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            tail,
            [
                ENTRY,
                "seatbelt-entry",
                "--grace-ms=2000",
                "--status-fd=9",
                "--"
            ]
        );
        let profile = seatbelt.profile();
        let read_entry = profile
            .find("(allow file-read* process-exec (literal (param \"ENTRY\")))")
            .expect("the profile lets the binary be read");
        let last_hidden = profile
            .rfind("(deny file-read* file-write* (subpath")
            .expect("the profile hides paths");
        assert!(read_entry > last_hidden, "{profile}");
        assert_eq!(parameter_for(&seatbelt, ENTRY), ["ENTRY"]);
    }

    #[test]
    fn a_hidden_folder_can_be_looked_at_only_on_the_way_to_an_open_path() {
        let mut rules = rules();
        rules.hidden.push("/nonexistent/home/.halter".into());
        rules.temp = "/nonexistent/home/.halter/tmp/1".into();
        rules.hidden.push("/nonexistent/private".into());
        rules.workspace = "/nonexistent/private/shop".into();
        rules.workspace_access = WorkspaceAccess::ReadOnly;
        rules.protected.clear();
        let seatbelt = Seatbelt::new(&rules, Path::new(ENTRY), Network::NONE);
        let mut shown: Vec<&Path> = Vec::new();
        for (name, path) in &seatbelt.parameters {
            let rule = format!("(allow file-read-metadata (literal (param \"{name}\")))");
            if let Some(at) = seatbelt.profile().find(&rule) {
                let last_hidden = seatbelt
                    .profile()
                    .rfind("(deny file-read* file-write* (subpath");
                assert!(Some(at) > last_hidden, "{}", seatbelt.profile());
                shown.push(path);
            }
        }
        assert_eq!(
            shown,
            [
                Path::new("/nonexistent/home/.halter"),
                Path::new("/nonexistent/home/.halter/tmp"),
                Path::new("/nonexistent/private")
            ]
        );
    }

    #[test]
    fn a_job_serves_its_ports_and_a_command_only_connects_to_those_it_is_given() {
        let closed = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE);
        assert!(!closed.profile().contains("localhost"));
        let connect =
            |port| format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n");
        let command = closed.reaching(&[3000, 5173]);
        assert_eq!(
            command.profile(),
            format!("{}{}{}", closed.profile(), connect(3000), connect(5173))
        );
        let job = closed.serving(&[3000]);
        assert_eq!(
            job.profile(),
            format!(
                "{}{}(allow network-bind (local tcp \"*:3000\"))\n\
                 (allow network-inbound (local tcp \"localhost:3000\"))\n",
                closed.profile(),
                connect(3000)
            )
        );
    }

    #[test]
    fn an_edit_runs_the_halter_binary_s_edit_mode_under_the_same_profile() {
        let seatbelt = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE);
        let arguments = seatbelt.mode_arguments("made-up-mode");
        let command = seatbelt.arguments(2000, ONLY_A_STATUS);
        let profile_part = &command[..command.len() - 5];
        assert_eq!(&arguments[..arguments.len() - 2], profile_part);
        assert_eq!(arguments[arguments.len() - 2], ENTRY);
        assert_eq!(arguments[arguments.len() - 1], "made-up-mode");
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
                workspace_access: WorkspaceAccess::Writable,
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
        let seatbelt = Seatbelt::new(&workspace.rules(), Path::new(ENTRY), Network::NONE);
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
        let seatbelt = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE);
        assert!(left_out_of_writes(
            &seatbelt,
            Path::new("/nonexistent/work/.git")
        ));
    }

    #[test]
    fn the_folders_on_the_way_to_a_protected_path_are_pinned() {
        let workspace = GitWorkspace::new("pinned");
        let seatbelt = Seatbelt::new(&workspace.rules(), Path::new(ENTRY), Network::NONE);
        let names = parameter_for(&seatbelt, &workspace.0.join(".git").to_string_lossy());
        assert!(names.iter().any(|name| seatbelt.profile().contains(&format!(
            "(deny file-write-unlink file-write-create (require-all (literal (param \"{name}\")) (vnode-type DIRECTORY)))"
        ))));
    }

    #[test]
    fn a_read_only_workspace_is_readable_and_not_writable() {
        // A writable folder above the workspace must not open it.
        let read_only = FileRules {
            workspace_access: WorkspaceAccess::ReadOnly,
            protected: Vec::new(),
            writable: vec![PathBuf::from("/nonexistent")],
            ..rules()
        };

        let seatbelt = Seatbelt::new(&read_only, Path::new(ENTRY), Network::NONE);

        let names = parameter_for(&seatbelt, "/nonexistent/work");
        assert!(
            !names.iter().any(|name| name.starts_with("WRITABLE")),
            "{names:?}"
        );
        let read_only = names
            .iter()
            .find(|name| name.starts_with("READ_ONLY"))
            .expect("the workspace has a read-only parameter");
        let profile = seatbelt.profile();
        let above = parameter_for(&seatbelt, "/nonexistent");
        let above = above.first().expect("the folder above has a parameter");
        let opened = profile
            .find(&format!(
                "(allow file-write* (subpath (param \"{above}\")))"
            ))
            .expect("the folder above is writable");
        let denied = profile
            .find(&format!(
                "(deny file-write* (subpath (param \"{read_only}\")))"
            ))
            .expect("writes to the workspace are denied");
        assert!(
            opened < denied,
            "a later rule wins, so the denial comes after"
        );
        assert!(profile.contains(&format!(
            "(allow file-read* (subpath (param \"{read_only}\")))"
        )));
        let temp = parameter_for(&seatbelt, "/nonexistent/temp");
        let temp = temp.first().expect("the temporary folder has a parameter");
        assert!(
            seatbelt
                .profile()
                .contains(&format!("(allow file-write* (subpath (param \"{temp}\")))"))
        );
    }

    #[test]
    fn a_hidden_path_is_denied_to_reads_and_writes() {
        let seatbelt = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE);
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

    #[test]
    fn with_no_network_no_address_is_open() {
        let seatbelt = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE);
        assert!(!seatbelt.profile().contains("(remote ip"));
        assert!(!seatbelt.profile().contains("(local ip"));
        assert!(!seatbelt.profile().contains("trustd"));
    }

    #[test]
    fn only_the_proxy_s_port_is_open_when_loopback_is_closed() {
        let network = Network {
            proxy_port: Some(4321),
            loopback: false,
        };
        let profile = Seatbelt::new(&rules(), Path::new(ENTRY), network)
            .profile()
            .to_owned();
        assert!(profile.contains("(allow network-outbound (remote ip \"localhost:4321\"))"));
        assert!(profile.contains("com.apple.trustd.agent"));
        assert!(!profile.contains("com.apple.SecurityServer"));
        assert!(!profile.contains("localhost:*"));
    }

    #[test]
    fn an_open_loopback_lets_commands_serve_and_reach_any_local_port() {
        let network = Network {
            proxy_port: Some(4321),
            loopback: true,
        };
        let profile = Seatbelt::new(&rules(), Path::new(ENTRY), network)
            .profile()
            .to_owned();
        for rule in [
            "(allow network-bind (local ip \"*:*\"))",
            "(allow network-inbound (local ip \"localhost:*\"))",
            "(allow network-outbound (remote ip \"localhost:*\"))",
        ] {
            assert!(profile.contains(rule), "{rule}");
        }
    }

    fn position(profile: &str, rule: &str) -> usize {
        profile
            .find(rule)
            .unwrap_or_else(|| panic!("{rule} is not in the profile"))
    }

    #[test]
    fn the_terminal_is_denied_after_every_rule_that_opens_files() {
        let profile = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE)
            .profile()
            .to_owned();
        let terminal = position(&profile, "(deny file-read* file-write* file-ioctl");
        for device in [
            "(literal \"/dev/tty\")",
            "(literal \"/dev/ptmx\")",
            "^/dev/ttys[0-9]+$",
        ] {
            assert!(position(&profile, device) > terminal, "{device}");
        }
        assert!(terminal > profile.rfind("(allow file-").unwrap());
    }

    #[test]
    fn a_writable_folder_inside_a_hidden_one_is_ruled_after_it() {
        let seatbelt = Seatbelt::new(
            &FileRules {
                temp: PathBuf::from("/nonexistent/home/sessions/temp"),
                hidden: vec![PathBuf::from("/nonexistent/home")],
                ..rules()
            },
            Path::new(ENTRY),
            Network::NONE,
        );
        let hidden = &parameter_for(&seatbelt, "/nonexistent/home")[0];
        let temp = &parameter_for(&seatbelt, "/nonexistent/home/sessions/temp")[0];
        let profile = seatbelt.profile();
        let hidden_at = position(profile, &format!("(subpath (param \"{hidden}\"))"));
        let temp_at = position(profile, &format!("(subpath (param \"{temp}\"))"));
        assert!(temp_at > hidden_at);
    }

    #[test]
    fn a_hidden_path_inside_the_workspace_is_ruled_after_it() {
        let seatbelt = Seatbelt::new(
            &FileRules {
                hidden: vec![PathBuf::from("/nonexistent/work/.env")],
                ..rules()
            },
            Path::new(ENTRY),
            Network::NONE,
        );
        let work = &parameter_for(&seatbelt, "/nonexistent/work")[0];
        let hidden = &parameter_for(&seatbelt, "/nonexistent/work/.env")[0];
        let profile = seatbelt.profile();
        let work_at = position(profile, &format!("(subpath (param \"{work}\"))"));
        let hidden_at = position(profile, &format!("(subpath (param \"{hidden}\"))"));
        assert!(hidden_at > work_at);
    }

    /// The profile of a program that sees `/nonexistent/install` and, below it, not `private`.
    fn extension(proxy_port: Option<u16>) -> Seatbelt {
        extension_with(proxy_port, CertificateCheck::Program)
    }

    /// As `extension`, for a program whose certificates are checked by `certificate_check`.
    fn extension_with(proxy_port: Option<u16>, certificate_check: CertificateCheck) -> Seatbelt {
        let files = ExtensionFiles {
            rules: FileRules {
                workspace: "/nonexistent/home/.halter/own".into(),
                temp: "/nonexistent/home/.halter/own".into(),
                writable: Vec::new(),
                readable: vec!["/nonexistent/install".into()],
                protected: Vec::new(),
                hidden: vec![
                    "/nonexistent/home/.halter".into(),
                    "/nonexistent/install/private".into(),
                ],
                ..rules()
            },
            links: BTreeMap::from([(
                "/nonexistent/bin/serve".into(),
                "/nonexistent/install".into(),
            )]),
        };
        Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE).for_extension(
            &files,
            proxy_port,
            certificate_check,
        )
    }

    /// Where the profile has `rule`, with the parameter for `path` where the rule says `PATH`.
    fn rule_for(seatbelt: &Seatbelt, rule: &str, path: &str) -> Option<usize> {
        parameter_for(seatbelt, path).iter().find_map(|name| {
            let filter = format!("(param \"{name}\")");
            seatbelt.profile().find(&rule.replace("PATH", &filter))
        })
    }

    #[test]
    fn a_program_reads_and_starts_only_its_files_and_the_systems() {
        let seatbelt = extension(None);
        let profile = seatbelt.profile();
        assert!(!profile.contains("(allow file-read*)"), "{profile}");
        assert!(!profile.contains("(allow process-exec)"), "{profile}");
        let opened = "(allow file-read* process-exec (subpath PATH))";
        for path in ["/nonexistent/install", "/nonexistent/home/.halter/own"] {
            assert!(rule_for(&seatbelt, opened, path).is_some(), "{path}");
        }
        assert!(system_folders().count() > 3);
        for folder in system_folders() {
            let folder = folder.display().to_string();
            assert!(rule_for(&seatbelt, opened, &folder).is_some(), "{folder}");
        }
        let data = position(
            profile,
            "(deny file-read* process-exec (subpath \"/System/Volumes/Data\"))",
        );
        assert!(rule_for(&seatbelt, opened, "/usr/bin") < Some(data));
        assert!(rule_for(&seatbelt, opened, "/nonexistent/install") > Some(data));
    }

    #[test]
    fn what_is_hidden_from_a_program_is_neither_read_nor_started() {
        let seatbelt = extension(None);
        let opened = "(allow file-read* process-exec (subpath PATH))";
        let closed = "(deny file-read* process-exec file-write* (subpath PATH))";
        let install = rule_for(&seatbelt, opened, "/nonexistent/install");
        let private = rule_for(&seatbelt, closed, "/nonexistent/install/private");
        assert!(private > install, "{}", seatbelt.profile());
        // Its own folder lies in a hidden one.
        let halter = rule_for(&seatbelt, closed, "/nonexistent/home/.halter");
        let own = rule_for(&seatbelt, opened, "/nonexistent/home/.halter/own");
        assert!(halter.is_some() && own > halter, "{}", seatbelt.profile());
    }

    #[test]
    fn a_program_can_look_at_the_folders_above_its_files_and_read_the_links_to_them() {
        let seatbelt = extension(None);
        let looked_at = "(allow file-read-metadata (literal PATH))";
        for folder in ["/", "/nonexistent", "/nonexistent/home", "/nonexistent/bin"] {
            assert!(rule_for(&seatbelt, looked_at, folder).is_some(), "{folder}");
        }
        let link = "(allow file-read* (literal PATH))";
        assert!(rule_for(&seatbelt, link, "/nonexistent/bin/serve").is_some());
        // The rule that hides this one would close it again if it came later.
        let hidden = seatbelt
            .profile()
            .rfind("(deny file-read* process-exec file-write*");
        let shown = parameter_for(&seatbelt, "/nonexistent/home/.halter")
            .iter()
            .filter_map(|name| {
                let rule = format!("(allow file-read-metadata (literal (param \"{name}\")))");
                seatbelt.profile().find(&rule)
            })
            .max();
        assert!(shown > hidden, "{}", seatbelt.profile());
    }

    #[test]
    fn a_program_reaches_nothing_but_the_port_of_its_proxy() {
        assert!(!extension(None).profile().contains("(remote ip"));
        let with_proxy = extension(Some(4321));
        let profile = with_proxy.profile();
        assert!(profile.contains("(allow network-outbound (remote ip \"localhost:4321\"))"));
        assert_eq!(profile.matches(" ip \"").count(), 1, "{profile}");
    }

    #[test]
    fn only_a_program_with_a_proxy_that_needs_it_asks_the_system_about_certificates() {
        let asks = |port, check| extension_with(port, check).profile().contains("trustd");
        assert!(asks(Some(4321), CertificateCheck::System));
        assert!(!asks(Some(4321), CertificateCheck::Program));
        assert!(!asks(None, CertificateCheck::System));
    }

    #[test]
    fn a_program_is_started_by_the_halter_binary() {
        let arguments = extension(None).program_arguments(None);
        assert!(arguments.ends_with(&[ENTRY.into(), PROGRAM_MODE.into(), "--".into()]));
        let arguments = extension(None).program_arguments(Some(7));
        assert!(arguments.ends_with(&["--status-fd=7".into(), "--".into()]));
        assert_eq!(arguments[0], "-p");
    }

    fn pinned(seatbelt: &Seatbelt, path: &str) -> bool {
        parameter_for(seatbelt, path).iter().any(|name| {
            seatbelt.profile().contains(&format!(
                "(deny file-write-unlink file-write-create (require-all (literal (param \"{name}\")) (vnode-type DIRECTORY)))"
            ))
        })
    }

    #[test]
    fn the_workspace_and_the_folders_above_hidden_paths_are_pinned() {
        let seatbelt = Seatbelt::new(
            &FileRules {
                hidden: vec![PathBuf::from("/nonexistent/work/config/secret.txt")],
                ..rules()
            },
            Path::new(ENTRY),
            Network::NONE,
        );
        assert!(pinned(&seatbelt, "/nonexistent/work"));
        assert!(pinned(&seatbelt, "/nonexistent/work/config"));
        assert!(pinned(&seatbelt, "/nonexistent"));
        assert!(!pinned(&seatbelt, "/nonexistent/work/config/secret.txt"));
    }

    #[test]
    fn every_writable_folder_is_kept_in_place_after_it_is_opened() {
        let seatbelt = Seatbelt::new(&rules(), Path::new(ENTRY), Network::NONE);
        for folder in ["/nonexistent/cache", "/nonexistent/temp"] {
            let names = parameter_for(&seatbelt, folder);
            let kept = names
                .iter()
                .find(|name| name.starts_with("KEPT"))
                .expect("the folder has a rule that keeps it");
            let opened = names
                .iter()
                .find(|name| name.starts_with("WRITABLE"))
                .expect("the folder is writable");
            let opened_at = seatbelt
                .profile()
                .find(&format!(
                    "(allow file-write* (require-all (subpath (param \"{opened}\"))"
                ))
                .expect("the writes are opened");
            for rule in [
                format!("(deny file-write-unlink (literal (param \"{kept}\")))"),
                format!(
                    "(deny file-write-create (require-all (literal (param \"{kept}\")) (vnode-type SYMLINK)))"
                ),
            ] {
                assert!(position(seatbelt.profile(), &rule) > opened_at, "{rule}");
            }
        }
    }

    #[test]
    fn a_missing_folder_above_a_writable_one_is_kept_and_one_that_exists_is_pinned() {
        let above = std::env::temp_dir();
        let mut open = rules();
        open.writable = vec![above.join("halter-no-such-folder/cache")];
        let seatbelt = Seatbelt::new(&open, Path::new(ENTRY), Network::NONE);
        let kept = |path: &Path| {
            parameter_for(&seatbelt, &path.to_string_lossy())
                .iter()
                .any(|name| name.starts_with("KEPT"))
        };
        assert!(kept(&above.join("halter-no-such-folder")));
        assert!(!kept(&above));
        assert!(pinned(&seatbelt, &above.to_string_lossy()));
    }
}
