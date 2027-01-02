//! A session's sandbox in the `os` setting: its file rules, the program that applies them and
//! the clean environment, made once when the session starts.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::boundary::{Boundary, SandboxTool};
use crate::checkpoint_store::serve_job::StorePaths;
use crate::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use crate::clock::Clock;
use crate::copy_out::CopyPlaces;
use crate::extension_install::{CertificateCheck, ExtensionInstall, named_files};
use crate::extensions::HookTime;
use crate::file_reader::FileReader;
use crate::grant::{GrantError, GrantedValues, Grants, Mask, mask_for};
use crate::grant_use::GrantUse;
use crate::helper_run::{HelperRole, helper_folder};
use crate::host_rule::{BadHost, HostRule};
use crate::install_files::{NODE_PACKAGES, PYTHON_ENVIRONMENT};
use crate::key_filler::{KeyFiller, KeyFilling, certificates_named_in};
use crate::key_reach::KeyRule;
use crate::manifest::{Credit, PromptFacts};
use crate::page_store::PAGES_VARIABLE;
use crate::policy::{HookSettings, LocalServer, Policy, PolicyRule, ServerPlace, ServerWorkspace};
use crate::proxy::certificates::CertificateError;
use crate::proxy::password::ProxyPassword;
use crate::proxy::public_hosts::PublicHosts;
use crate::proxy::running_proxy::RunningProxy;
use crate::push::look_job::PushLookJob;
use crate::python_library::folders_added_in;
use crate::sandbox::bubblewrap::{BRIDGE_PORT, Bubblewrap};
use crate::sandbox::clean_environment::{CleanEnvironment, clean_environment, paths_that};
use crate::sandbox::extension_files::{ExtensionFiles, extension_files, refuse_without_repository};
use crate::sandbox::file_rules::{
    FileRules, FileRulesError, PolicyPaths, SessionPaths, WorkspaceAccess, protects_git, resolved,
};
use crate::sandbox::job_ports::{JobPorts, PortFolder};
use crate::sandbox::missing_places::MissingPlaces;
use crate::sandbox::outside_folder::UserFolders;
use crate::sandbox::own_ports::OwnPorts;
use crate::sandbox::running_program::{ProgramLauncher, ProgramSandbox};
use crate::sandbox::seatbelt::{Network, SANDBOX_EXEC, Seatbelt};
use crate::sandbox::stand_in::{StandInLock, is_empty_stand_in_folder};
use crate::sandbox::startup_check::{LoopbackPorts, StartupCheckError, check_sandbox};
use crate::session_checkpoints::CheckpointSetup;
use crate::sha256::sha256_hex;
use crate::shared_watch::SharedWatch;
use crate::skills::SKILLS_VARIABLE;
use crate::tool::output_file::{OUTPUTS_FOLDER, OUTPUTS_VARIABLE, OutputFolder, OutputLimits};
use crate::tool::shell::{GIT_PROMPT_VARIABLE, SharedLook, Shell};
use crate::workspace_path::WorkspacePath;

/// The program that builds the sandbox on this system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxProgram {
    /// bubblewrap, on Linux.
    Bubblewrap {
        /// Where the `bwrap` program is.
        program: PathBuf,
        /// What `bwrap --version` printed, such as `bubblewrap 0.9.0`.
        version: String,
        /// The `halter` binary, which runs inside each sandbox to start the command.
        entry: PathBuf,
    },
    /// `sandbox-exec` with a Seatbelt profile, on macOS.
    Seatbelt {
        /// The `halter` binary, which runs first under the profile to start each command.
        entry: PathBuf,
    },
}

/// How the commands start: in a fresh bubblewrap sandbox each, or under a Seatbelt profile.
#[derive(Clone)]
enum Launcher {
    Bubblewrap(Bubblewrap),
    Seatbelt(Seatbelt),
}

/// What the name of the hooks' temporary folder has after that of the session's own, beside which it
/// lies. No server's folder has this name.
pub const HOOK_FOLDER_ENDING: &str = ".hook";

/// A session's sandbox in the `os` setting.
///
/// Its environment holds the values of the variables commands get, so `Debug` shows only
/// their names. The proxy runs until the last clone, and the last shell made from it, is
/// dropped.
#[derive(Clone)]
pub struct SessionSandbox {
    rules: FileRules,
    launcher: Launcher,
    environment: CleanEnvironment,
    tool: SandboxTool,
    halter_home: PathBuf,
    /// The user's home folder, with links followed.
    home: PathBuf,
    loopback: LoopbackPorts,
    /// What commands reach over the network on macOS. On Linux the launcher holds it.
    network: Network,
    proxy: Arc<RunningProxy>,
    grants: Grants,
    granted: GrantedValues,
    file_reader: FileReader,
    /// Where the ports of its jobs are, for a session that has jobs. None on macOS.
    job_ports: Option<Arc<PortFolder>>,
    /// The look at Git repositories that the shells of this sandbox go by.
    git_look: SharedLook,
    /// The one that its helpers share that may not write the workspace, since they can run side by
    /// side.
    explorers_git_look: SharedLook,
    /// What tells them where something changed since the last look.
    watch: SharedWatch,
    /// The folders outside the project that the user opened to commands for the session.
    opened: Vec<PathBuf>,
    /// The files that Halter itself runs or goes by, as they were named. No folder on the way to one is
    /// opened.
    relied_on: Vec<PathBuf>,
    /// The folders of programs that Halter starts outside the sandbox. None of them is opened, and
    /// neither is one inside or around it.
    programs: Vec<PathBuf>,
    /// What the user froze in the workspace.
    frozen: Vec<PathBuf>,
}

/// Why a session's sandbox cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum SessionSandboxError {
    /// A path the sandbox needs is in the wrong place.
    #[error(transparent)]
    Files(#[from] FileRulesError),
    /// A host in the policy cannot be read.
    #[error(transparent)]
    Hosts(#[from] BadHost),
    /// The proxy could not start.
    #[error("cannot start the proxy: {0}")]
    Proxy(io::Error),
}

/// The ports that matter to one job.
#[derive(Debug, Clone, Copy, Default)]
pub struct JobShellPorts<'a> {
    /// Those that it serves.
    pub serves: &'a [u16],
    /// Those of other jobs that it reaches on macOS, for as long as it runs. On Linux it reaches all
    /// of them, each while it answers.
    pub reaches: &'a [u16],
}

/// Why the shell of a job cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum JobShellError {
    /// Its proxy could not start.
    #[error("its proxy did not start: {0}")]
    Proxy(io::Error),
    /// A port that it names cannot be had.
    #[error("{0}")]
    Port(io::Error),
    /// The session's sandbox leads to no port of a job.
    #[error("a job in this session can't serve a port")]
    NoPorts,
}

/// A server on this machine whose sandbox is to be made.
#[derive(Debug)]
pub struct ServerProgram<'a> {
    /// Its name in the policy file, which no other server of the session has.
    pub name: &'a str,
    /// What the policy file says about it.
    pub settings: &'a LocalServer,
    /// The files it is made of, as the user approved them.
    pub install: &'a ExtensionInstall,
    /// A new password for its proxy.
    pub password: ProxyPassword,
}

/// Why a server's sandbox cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum ServerSandboxError {
    /// A file the server needs is in the wrong place.
    #[error(transparent)]
    Files(#[from] FileRulesError),
    /// One of its hosts cannot be read.
    #[error(transparent)]
    Hosts(#[from] BadHost),
    /// A credential its settings list is missing in Halter's environment, or empty.
    #[error("the variable {0} is not set, and the server's settings list it under credentials")]
    NoCredential(String),
    /// Its proxy could not start.
    #[error("cannot start the server's proxy: {0}")]
    Proxy(io::Error),
}

/// The variable that tells Apple's compilers where the system's headers and libraries are. A server
/// or a hook does not get it, since the place can be one that it may not read.
pub const SDK_VARIABLE: &str = "SDKROOT";

impl SessionSandbox {
    /// The value a command in this sandbox gets for `name`, when it gets one that is text.
    pub(crate) fn passed_value(&self, name: &str) -> Option<String> {
        let value = self.passed_as_it_is(name)?;
        value.to_str().map(str::to_owned)
    }

    /// The value of the variable `name` in the environment of commands, which may not be text.
    fn passed_as_it_is(&self, name: &str) -> Option<&OsStr> {
        let mut passed = self.environment.passed.iter();
        let (_, value) = passed.find(|(passed, _)| passed == name)?;
        Some(value)
    }

    /// The sandbox `program` builds for a session in `paths`, under the user's `policy`, when
    /// Halter's own environment is `current`. The variables in `hidden_env`, such as the API
    /// key's, are held back even when the policy names them. `workspace_access` says whether
    /// commands and edits may change the workspace.
    ///
    /// Fails when Halter's home folder, the session's folder, the profile, bubblewrap or the
    /// halter binary lies inside a writable folder. A command that could change bubblewrap
    /// would decide what the next command's sandbox allows.
    ///
    /// It starts the session's proxy, which lets commands reach the policy's allowed hosts, and
    /// fails when the proxy cannot start. On Linux the proxy listens on a Unix socket beside
    /// the session's temporary folder, inside Halter's home, which commands cannot see.
    pub fn new(
        program: SandboxProgram,
        paths: &SessionPaths,
        policy: &Policy,
        hidden_env: &[String],
        current: impl IntoIterator<Item = (OsString, OsString)>,
        workspace_access: WorkspaceAccess,
    ) -> Result<SessionSandbox, SessionSandboxError> {
        let named = PolicyPaths::from_policy(policy);
        let rules = FileRules::for_session(paths, &named, workspace_access)?;
        let frozen = named.frozen.iter();
        let frozen = frozen.map(|path| rules.workspace.join(path)).collect();
        let also_pass = names_to_pass(policy, hidden_env);
        let current: Vec<(OsString, OsString)> = current.into_iter().collect();
        let search_path = search_path_in(&current);
        let mut environment = clean_environment(current, &also_pass, &paths.cache, &paths.temp);
        if let Some(skills) = &paths.skills {
            // Commands start in the workspace, so a path from Halter's own folder would mislead.
            let variable = (SKILLS_VARIABLE.into(), resolved(skills).into_os_string());
            environment.passed.push(variable);
        }
        if let Some(pages) = &rules.pages {
            let variable = (PAGES_VARIABLE.into(), pages.clone().into_os_string());
            environment.passed.push(variable);
        }
        let mut loopback = LoopbackPorts::Closed;
        let mut network = Network::NONE;
        let proxy;
        let file_reader = FileReader::sandboxed(program.clone());
        let relied_on = files_of_halter(&program, &paths.profile, policy);
        let (launcher, tool) = match program {
            SandboxProgram::Bubblewrap {
                program,
                version,
                entry,
            } => {
                let program = rules.outside_writable("bubblewrap", &program)?;
                let entry = rules.outside_writable("the halter binary", &entry)?;
                let socket =
                    rules.outside_writable("the proxy's socket", &proxy_socket(&rules.temp))?;
                let running = RunningProxy::at_socket(commands_host_rule(policy)?, &socket)
                    .map_err(SessionSandboxError::Proxy)?;
                environment = environment.through_proxy(BRIDGE_PORT);
                proxy = Arc::new(running);
                let bubblewrap = Bubblewrap::new(program, entry, &rules)
                    .through_proxy(socket)
                    .sharing_the_workspace(StandInLock::new(&paths.halter_home, &paths.workspace));
                (
                    Launcher::Bubblewrap(bubblewrap),
                    SandboxTool {
                        name: "bubblewrap".to_owned(),
                        version,
                    },
                )
            }
            SandboxProgram::Seatbelt { entry } => {
                let entry = rules.outside_writable("the halter binary", &entry)?;
                let (running, port) = RunningProxy::on_port(commands_host_rule(policy)?)
                    .map_err(SessionSandboxError::Proxy)?;
                environment = environment.through_proxy(port);
                network = Network {
                    proxy_port: Some(port),
                    loopback: policy.loopback,
                };
                if policy.loopback {
                    loopback = LoopbackPorts::Open;
                }
                proxy = Arc::new(running);
                (
                    Launcher::Seatbelt(Seatbelt::new(&rules, &entry, network)),
                    SandboxTool {
                        name: SANDBOX_EXEC.to_owned(),
                        version: "unknown".to_owned(),
                    },
                )
            }
        };
        let watch = SharedWatch::new(
            rules.workspace.clone(),
            beside(&rules.temp, WATCH_FOLDER_ENDING),
            "session".to_owned(),
        );
        let mut sandbox = SessionSandbox {
            rules,
            watch,
            launcher,
            environment,
            tool,
            halter_home: paths.halter_home.clone(),
            home: resolved(&paths.home),
            loopback,
            network,
            proxy,
            grants: Grants::default(),
            granted: GrantedValues::default(),
            file_reader,
            job_ports: None,
            git_look: SharedLook::default(),
            explorers_git_look: SharedLook::default(),
            opened: Vec::new(),
            relied_on,
            programs: Vec::new(),
            frozen,
        };
        let of_extensions = sandbox.files_of_extensions(policy, &search_path);
        sandbox.relied_on.extend(of_extensions);
        Ok(sandbox)
    }

    /// The files and folders of the user's servers and hooks under `policy`, when Halter's own `PATH` is
    /// `search_path`, with the folders from which a Python of theirs loads modules. They run outside the
    /// sandbox of commands.
    fn files_of_extensions(&self, policy: &Policy, search_path: &OsStr) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut add = |command: &[String], read: &[PathBuf], search_path: &OsStr| {
            let named = named_files(command, read, search_path);
            files.extend(folders_added_in(&named));
            files.extend(named);
        };
        for (name, server) in &policy.extensions.servers {
            match &server.place {
                ServerPlace::Local(local) => {
                    let search_path = self.server_search_path(search_path, policy, name);
                    add(&local.command, &local.read, &search_path);
                }
                ServerPlace::Hosted { .. } | ServerPlace::GitHub { .. } => {}
            }
        }
        let search_path = self.hook_search_path(search_path, policy);
        for hook in &policy.extensions.hooks {
            add(&hook.command, &hook.read, &search_path);
        }
        files
    }

    /// This sandbox for a session with these `checkpoints`. The look at Git repositories goes by the
    /// watch that they have, when they have one, so that there are not two. The user isn't asked to
    /// open the folder of the git program that they run.
    #[must_use]
    pub(crate) fn beside_checkpoints(mut self, checkpoints: &CheckpointSetup) -> SessionSandbox {
        let of_the_same_files = |watch: &&SharedWatch| watch.workspace() == self.rules.workspace;
        if let Some(watch) = checkpoints.shared_watch().filter(of_the_same_files) {
            self.watch = watch.clone();
        }
        self.relied_on
            .extend(checkpoints.git_program().map(Path::to_owned));
        self
    }

    /// This sandbox for a session in which Halter starts the programs in `folders` outside of it. The
    /// user isn't asked to open one of those.
    #[must_use]
    pub(crate) fn beside_programs(
        mut self,
        folders: impl Iterator<Item = PathBuf>,
    ) -> SessionSandbox {
        self.programs.extend(folders);
        self
    }

    /// The files that Halter runs or goes by itself in this session, as they were named.
    pub fn relied_on(&self) -> &[PathBuf] {
        &self.relied_on
    }

    /// The files and folders in the workspace that hold the project's own rules or that the user froze, as
    /// far as they are there, and the places of the others. No command may change or make them, wherever
    /// it runs.
    pub fn kept_in_the_workspace(&self) -> (Vec<PathBuf>, MissingPlaces) {
        let workspace = &self.rules.workspace;
        let protected = self.rules.protected.iter();
        let kept =
            protected.filter(|path| self.frozen.contains(path) || !protects_git(workspace, path));
        // An empty folder can be another sandbox's, which takes it away again.
        let is_there = |path: &PathBuf| path.exists() && !is_empty_stand_in_folder(workspace, path);
        let (there, mut missing): (Vec<PathBuf>, Vec<PathBuf>) = kept.cloned().partition(is_there);
        // Nothing can be made in a folder that is kept as a whole.
        missing.retain(|path| !there.iter().any(|kept| path.starts_with(kept)));
        let missing = MissingPlaces::new(&self.halter_home, workspace, missing);
        (there, missing)
    }

    /// Whether commands may change the workspace.
    pub fn lets_the_workspace_change(&self) -> bool {
        self.rules.workspace_access == WorkspaceAccess::Writable
    }

    /// Whether commands can write in `folder` or in one inside or around it.
    pub fn is_open_around(&self, folder: &Path) -> bool {
        self.rules
            .all_writable()
            .chain([self.rules.workspace.as_path()])
            .any(|open| folder.starts_with(open) || open.starts_with(folder))
    }

    /// This sandbox for a session that offers background jobs. On Linux its commands and its jobs
    /// reach the ports that a job serves, from a command that starts now on.
    #[must_use]
    pub(crate) fn with_jobs(mut self) -> SessionSandbox {
        if let Launcher::Bubblewrap(bubblewrap) = self.launcher {
            let folder = PortFolder::new(beside(&self.rules.temp, ".ports"));
            self.launcher = Launcher::Bubblewrap(bubblewrap.reaching_job_ports(folder.answering()));
            self.job_ports = Some(Arc::new(folder));
        }
        self
    }

    /// Closes the ports that jobs serve to commands and to other jobs, until
    /// [`SessionSandbox::open_job_ports`].
    pub(crate) fn close_job_ports(&self) {
        if let Some(folder) = &self.job_ports {
            folder.close();
        }
    }

    /// Opens the ports that jobs serve again.
    pub(crate) fn open_job_ports(&self) {
        if let Some(folder) = &self.job_ports {
            folder.open();
        }
    }

    /// This sandbox with the credentials named in `names` granted, with their values from
    /// `current`, Halter's own environment, and their use settings from `uses`, the policy's.
    /// A command gets a grant only when its call lists it, so no command gets one here.
    ///
    /// Fails for a name that cannot be granted: one that is not set, that `hidden_env` holds
    /// back, that every command gets already, or whose value holds a line break.
    pub fn granting(
        mut self,
        names: &[String],
        current: impl IntoIterator<Item = (OsString, OsString)>,
        uses: &BTreeMap<String, GrantUse>,
        hidden_env: &[String],
    ) -> Result<SessionSandbox, GrantError> {
        let current: Vec<(OsString, OsString)> = current.into_iter().collect();
        self.granted = GrantedValues::new(names, &current);
        self.grants = Grants::new(names, current, uses, hidden_env, &self.environment.passed)?;
        self.environment
            .held_back
            .retain(|name| !self.grants.names().contains(name));
        Ok(self)
    }

    /// This sandbox for a session whose commands get a stand-in for each granted credential that is
    /// not in `handed_over`. The credential itself goes only to its servers, which `rules`, the user's
    /// policy, name before Halter's own list and the model do. The session's proxy fills it in with
    /// what `filling` makes, which is not called when no credential gets a stand-in.
    ///
    /// Commands then trust the certificates in a new file beside the session's temporary folder,
    /// which they can read and not change. Call this once, before a shell is made.
    ///
    /// # Errors
    ///
    /// Fails for a credential that no stand-in can take the place of, when `filling` fails, when a file
    /// that the commands' environment names for certificates can't be read, and when the new file can't
    /// be written.
    pub fn giving_stand_ins(
        mut self,
        rules: &BTreeMap<String, KeyRule>,
        handed_over: &[String],
        filling: impl FnOnce() -> Result<KeyFilling, CertificateError>,
    ) -> Result<SessionSandbox, GrantError> {
        if !self.grants.can_be_stood_in_for(handed_over)? {
            return Ok(self);
        }
        let filling = filling()?;
        let more = certificates_named_in(&self.environment.passed, &self.rules.workspace)
            .map_err(|(variable, why)| GrantError::CertificatesVariable { variable, why })?;
        let certificates = filling.certificates_file(&self.rules.temp, &more);
        certificates
            .write_if_missing()
            .map_err(|error| GrantError::CertificatesFile(error.to_string()))?;
        let mut file_rules = self.rules.clone();
        file_rules.readable.push(certificates.path.clone());
        let (opened, look) = (self.opened.clone(), self.git_look.clone());
        self = self.with_opened(file_rules, opened, look);
        let KeyFilling {
            authority,
            trusted,
            usual_certificates,
            random,
        } = filling;
        let keys = self.proxy.fill_in_keys(authority, trusted);
        let filler = KeyFiller::new(keys, random, certificates, usual_certificates.unread);
        self.grants = self.grants.with_stand_ins(rules, handed_over, filler);
        Ok(self)
    }

    /// This sandbox for a session whose commands may start Chromium for a test. On macOS that opens
    /// the names its processes find each other by, and the system value that says whether the
    /// machine is a virtual one, to commands and jobs alike. On Linux it changes nothing, since
    /// Chromium needs neither there. Servers and hooks get nothing by it.
    #[must_use]
    pub fn with_test_browsers(mut self) -> SessionSandbox {
        self.launcher = match self.launcher {
            Launcher::Seatbelt(seatbelt) => Launcher::Seatbelt(seatbelt.with_test_browsers()),
            Launcher::Bubblewrap(bubblewrap) => Launcher::Bubblewrap(bubblewrap),
        };
        self
    }

    /// This sandbox for a session that was granted the credentials `names` when it started, with
    /// their values from `current`, Halter's own environment. No command gets one by this. They
    /// are hidden all the same wherever this process tells of what commands print or leave, since
    /// an earlier command can have written one to a file or made a file of that name.
    #[must_use]
    pub fn hiding(
        mut self,
        names: &[String],
        current: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> SessionSandbox {
        let current: Vec<(OsString, OsString)> = current.into_iter().collect();
        self.granted = GrantedValues::new(names, &current);
        self
    }

    /// The mask for the credentials the session was granted at its start.
    pub(crate) fn mask(&self) -> &Mask {
        self.granted.mask()
    }

    /// The credentials granted to the session.
    pub fn grants(&self) -> &Grants {
        &self.grants
    }

    /// Whether a command is told of a place for the session's skills. It is given what is there when
    /// it starts.
    pub fn has_a_place_for_skills(&self) -> bool {
        self.passed_value(SKILLS_VARIABLE).is_some()
    }

    /// The folder where commands write the files of pages, when the session shows any.
    pub fn pages_folder(&self) -> Option<&Path> {
        self.rules.pages.as_deref()
    }

    /// Whether commands are kept from reading `path`.
    pub fn hides(&self, path: &Path) -> bool {
        self.rules.hides(path)
    }

    /// The values of the credentials the session was granted, now or at its start.
    pub fn granted_values(&self) -> GrantedValues {
        self.granted.clone()
    }

    /// What the session's prompt says about the grants and the workspace, with no word on added
    /// tools and on crediting Halter, which the sandbox does not know of.
    pub(crate) fn prompt_facts(&self) -> PromptFacts {
        let handed_over = self.grants.handed_over();
        let mut stood_in_for = self.grants.names();
        stood_in_for.retain(|name| !handed_over.contains(name));
        PromptFacts {
            handed_over,
            stood_in_for,
            workspace_access: self.rules.workspace_access,
            credit: Credit::Nobody,
            has_added_tools: false,
            has_explorer: false,
            has_job_tool: false,
        }
    }

    /// This sandbox with the variables in `names` held back from every command, also those that the
    /// policy passes on and those that were granted.
    #[must_use]
    pub(crate) fn holding_back(mut self, names: &[String]) -> SessionSandbox {
        let is_hidden = |name: &OsStr| names.iter().any(|hidden| name == hidden.as_str());
        self.environment.passed.retain(|(name, _)| !is_hidden(name));
        self.grants = self.grants.without(names);
        self
    }

    /// The public hosts that commands may reach, to change while the session runs.
    pub fn public_hosts(&self) -> PublicHosts {
        self.proxy.public_hosts()
    }

    /// Runs the start-up checks: a command the sandbox must allow, then the ones it must stop.
    /// A session must not start when this fails.
    ///
    /// The checks run as one command in a fresh shell, each in a subshell of its own, and
    /// nothing they start outlives that command. Its programs are not taken from a folder that
    /// commands may write, where one could answer for a sandbox that stops nothing.
    pub async fn check(&self, clock: &impl Clock) -> Result<(), StartupCheckError> {
        // The checks print a line at most, so the outputs folder is never made.
        let outputs = OutputFolder::new(&self.rules.temp, OutputLimits::DEFAULT);
        let mut environment = self.environment.passed.clone();
        for (name, value) in &mut environment {
            if name == "PATH" {
                *value = paths_that(value, |path| self.is_out_of_reach(path, &[]));
            }
        }
        let workspace = self.rules.workspace.clone();
        let mut shell = self.shell_with(environment, workspace, outputs);
        check_sandbox(
            &mut shell,
            &self.rules,
            &self.halter_home,
            self.loopback,
            clock,
        )
        .await
    }

    /// A shell that runs every command in this sandbox, starting in `workspace`, and saves long
    /// outputs in `outputs`. The shell keeps the session's proxy running, so it may outlive
    /// this value.
    pub(crate) fn shell(&self, workspace: PathBuf, outputs: OutputFolder) -> Shell {
        let mut shell = self.shell_with(self.environment.passed.clone(), workspace, outputs);
        shell.keep_rules(&self.rules, &self.git_look, &self.watch);
        shell
    }

    fn shell_with(
        &self,
        environment: Vec<(OsString, OsString)>,
        workspace: PathBuf,
        outputs: OutputFolder,
    ) -> Shell {
        self.bare_shell(environment, workspace, outputs)
            .keeping_open(Arc::clone(&self.proxy))
            .masking(self.mask().clone())
            .writing_only_in(self.rules.all_writable().map(Path::to_path_buf).collect())
    }

    fn bare_shell(
        &self,
        environment: Vec<(OsString, OsString)>,
        workspace: PathBuf,
        outputs: OutputFolder,
    ) -> Shell {
        match &self.launcher {
            Launcher::Bubblewrap(bubblewrap) => {
                Shell::in_bubblewrap(bubblewrap.clone(), environment, outputs)
            }
            Launcher::Seatbelt(seatbelt) => {
                Shell::in_seatbelt(workspace, seatbelt.clone(), environment, outputs)
            }
        }
    }

    /// A shell for reading and editing single files, under this sandbox's rules for them. It has no
    /// way to the network and doesn't keep the session's proxy running.
    pub(crate) fn file_shell(&self, workspace: PathBuf, outputs: OutputFolder) -> Shell {
        self.bare_shell(Vec::new(), workspace, outputs)
    }

    /// A shell for the job with the number `job`, a command that runs for hours beside others. It
    /// starts in `workspace` and saves its output in `outputs`.
    ///
    /// The job may read, write and reach what a command may, with these differences:
    ///
    /// - It gets no credential.
    /// - All of `.git` is read-only.
    /// - On Linux the home folder is put together without its hidden files, unless commands may
    ///   write it. An entry that is made there later doesn't show.
    /// - While it runs, Halter looks once a second at every path that its sandbox closes. The job
    ///   ends as [`Ending::ClosedFileOpened`](crate::tool::shell::Ending) when one may be open.
    /// - It has a proxy of its own, so what it reaches is told apart from what commands reach. A
    ///   host that the user allows for the session is open to it at once.
    /// - Its server on one of `ports` is reached from the computer itself, and from the commands and
    ///   the other jobs of the session, on macOS from those jobs that `ports` says so of. No other
    ///   port of it is. On Linux nothing else can listen on them on the computer from now on.
    /// - It can't write the `repositories`, folders of Git repositories in the project. One of them
    ///   may be removed or replaced while it runs, which doesn't end the job. What comes in its place
    ///   is open to the job on Linux and stays closed on macOS.
    ///
    /// Use it for this one job. Its proxy runs until the shell is dropped.
    ///
    /// # Errors
    ///
    /// Fails when the proxy cannot start or one of the ports cannot be had, and says which it was.
    pub fn job_shell(
        &self,
        job: u32,
        ports: JobShellPorts<'_>,
        repositories: &[PathBuf],
        workspace: PathBuf,
        outputs: OutputFolder,
    ) -> Result<Shell, JobShellError> {
        let JobShellPorts { serves, reaches } = ports;
        let rules = self.rules.for_job();
        let repositories = rules.still_open(repositories);
        let environment = self.environment.clone();
        let (shell, proxy, ports) = match &self.launcher {
            Launcher::Bubblewrap(bubblewrap) => {
                let ports = match &self.job_ports {
                    _ if serves.is_empty() => None,
                    Some(folder) => {
                        let led = folder.listen(serves).map_err(JobShellError::Port)?;
                        Some(JobPorts::LedThrough(led))
                    }
                    None => return Err(JobShellError::NoPorts),
                };
                let socket = job_proxy_socket(&self.rules.temp, job);
                let proxy = self
                    .proxy
                    .another_at_socket(&socket)
                    .map_err(JobShellError::Proxy)?;
                let bubblewrap = bubblewrap.for_job(self.home.clone(), socket, &repositories);
                let shell = Shell::in_bubblewrap(bubblewrap, environment.passed, outputs);
                (shell, proxy, ports)
            }
            Launcher::Seatbelt(seatbelt) => {
                let (proxy, port) = self.proxy.another_on_port().map_err(JobShellError::Proxy)?;
                let network = Network {
                    proxy_port: Some(port),
                    loopback: self.loopback == LoopbackPorts::Open,
                };
                let seatbelt = seatbelt
                    .for_job(&rules.also_protecting(&repositories), network)
                    .reaching(reaches)
                    .serving(serves);
                let ports = if serves.is_empty() {
                    None
                } else {
                    let (own, inside) = OwnPorts::new(serves).map_err(JobShellError::Port)?;
                    Some(JobPorts::OnTheComputer(Arc::new(own), inside))
                };
                let environment = environment.through_proxy(port).passed;
                (
                    Shell::in_seatbelt(workspace, seatbelt, environment, outputs),
                    proxy,
                    ports,
                )
            }
        };
        Ok(shell
            .keeping_open(Arc::new(proxy))
            .masking(self.mask().clone())
            .writing_only_in(rules.all_writable().map(Path::to_path_buf).collect())
            .watching(&rules)
            .serving(ports))
    }

    /// The sandbox for the commands of the session's helper number `helper`, when the session's
    /// folder is `session`. It differs from this one in four ways:
    ///
    /// - All of the workspace's `.git` is read-only, so the helper can't move the repository. With a
    ///   `role` that only reads, so is the whole workspace.
    /// - No credential is granted. The values of the session's are hidden in what it prints.
    /// - Its commands can read the outputs that were saved for the helper, and not the session's own.
    /// - It has a proxy of its own, so what the helper reaches is told apart from what the session's
    ///   commands reach. A host that the user allows for the session is open to it at once.
    ///
    /// The proxy runs until the last clone, and the last shell made from it, is dropped.
    ///
    /// # Errors
    ///
    /// Fails when the proxy cannot start.
    pub(crate) fn for_helper(
        &self,
        helper: u32,
        role: HelperRole,
        session: &Path,
    ) -> io::Result<SessionSandbox> {
        let session = resolved(session);
        let own = session.join(helper_folder(helper));
        let mut sandbox = self.clone();
        sandbox.grants = Grants::default();
        // Only the session shows pages.
        sandbox = sandbox.holding_back(&[PAGES_VARIABLE.to_owned()]);
        // What a helper changes in the project is looked at when it has ended, and nothing would look
        // at what it changed in a folder that the user opened.
        let closed = self.rules_with_none_opened();
        sandbox.opened.clear();
        (sandbox.rules, sandbox.git_look) = if role.writes_workspace() {
            (closed.for_job(), SharedLook::default())
        } else {
            (closed.read_only(), self.explorers_git_look.clone())
        };
        sandbox.rules.pages = None;
        let readable = &mut sandbox.rules.readable;
        readable.retain(|path| *path != session.join(OUTPUTS_FOLDER));
        readable.push(own.join(OUTPUTS_FOLDER));
        sandbox.launcher = match &self.launcher {
            Launcher::Bubblewrap(bubblewrap) => {
                let socket = beside(&self.rules.temp, &format!(".helper-{helper}.proxy"));
                sandbox.proxy = Arc::new(self.proxy.another_at_socket(&socket)?);
                Launcher::Bubblewrap(bubblewrap.for_helper(sandbox.rules.clone(), socket))
            }
            Launcher::Seatbelt(seatbelt) => {
                let (proxy, port) = self.proxy.another_on_port()?;
                sandbox.proxy = Arc::new(proxy);
                sandbox.environment = sandbox.environment.through_proxy(port);
                let network = Network {
                    proxy_port: Some(port),
                    loopback: self.loopback == LoopbackPorts::Open,
                };
                Launcher::Seatbelt(seatbelt.for_job(&sandbox.rules, network))
            }
        };
        Ok(sandbox)
    }

    /// Where the session's files may be copied to outside the project.
    pub(crate) fn copy_places(&self) -> CopyPlaces {
        CopyPlaces {
            rules: self.rules.clone(),
            folders: self.user_folders(),
        }
    }

    fn user_folders(&self) -> UserFolders {
        let path = self.passed_as_it_is("PATH");
        let mut folders = UserFolders::new(&self.home, path, &self.relied_on);
        folders.programs.extend_from_slice(&self.programs);
        folders
    }

    /// The folders to ask the user about after a command could not write `files`, each once and without
    /// those that are never opened. It looks at the disk, which may be slow or gone.
    pub(crate) fn folders_to_open(&self, files: &[PathBuf]) -> Vec<PathBuf> {
        let closed = self.rules_with_none_opened();
        self.user_folders().to_open_for_all(files, &closed)
    }

    /// The rules as they are when the user opened no folder.
    fn rules_with_none_opened(&self) -> FileRules {
        let mut rules = self.rules.clone();
        // A folder is only opened when no other rule names anything in it.
        let is_of_an_opened = |path: &PathBuf| self.opened.iter().any(|at| path.starts_with(at));
        rules.writable.retain(|path| !is_of_an_opened(path));
        rules.protected.retain(|path| !is_of_an_opened(path));
        rules
    }

    /// The folders outside the project that commands write since the user opened them.
    pub(crate) fn opened(&self) -> &[PathBuf] {
        &self.opened
    }

    /// Whether everything that a command or a job added to Git repositories so far was looked after.
    /// Until then no folder can be opened: the settings and hooks that the user has in it would
    /// count as new.
    pub(crate) fn git_is_looked_after(&self) -> bool {
        self.git_look.is_settled()
    }

    /// This sandbox, whose commands may write in those of `folders` that can be opened as they are
    /// now, and in no other folder that was opened before. What runs already keeps the rules it
    /// started with. Opening one needs [`SessionSandbox::git_is_looked_after`]. It looks at the disk.
    #[must_use]
    pub(crate) fn opening(&self, folders: &[PathBuf]) -> SessionSandbox {
        let closed = self.rules_with_none_opened();
        let places = self.user_folders();
        // A link can have taken the place of one since the user saw it.
        let is_there = |folder: &&PathBuf| {
            folder.is_dir() && folder.canonicalize().is_ok_and(|at| at == **folder)
        };
        let there = folders.iter().filter(is_there).cloned().collect();
        let opened = places.that_can_open(there, &closed);
        let rules = opened
            .iter()
            .fold(closed, |rules, folder| rules.opening(folder));
        self.with_opened(rules, opened, self.next_git_look())
    }

    /// This sandbox with no folder open but those that the policy names.
    #[must_use]
    pub(crate) fn opening_none(&self) -> SessionSandbox {
        let look = self.next_git_look();
        self.with_opened(self.rules_with_none_opened(), Vec::new(), look)
    }

    /// The look for commands that write other folders from here on. What was not looked after yet
    /// stays to be undone.
    fn next_git_look(&self) -> SharedLook {
        if self.git_is_looked_after() {
            SharedLook::default()
        } else {
            self.git_look.clone()
        }
    }

    /// This sandbox with the folders that are open in `other`, one of the same session. Their
    /// commands share what they saw of the Git repositories.
    #[must_use]
    pub(crate) fn opened_like(&self, other: &SessionSandbox) -> SessionSandbox {
        let (rules, opened) = (other.rules.clone(), other.opened.clone());
        self.with_opened(rules, opened, other.git_look.clone())
    }

    fn with_opened(
        &self,
        rules: FileRules,
        opened: Vec<PathBuf>,
        git_look: SharedLook,
    ) -> SessionSandbox {
        let mut sandbox = self.clone();
        sandbox.launcher = match &self.launcher {
            Launcher::Bubblewrap(bubblewrap) => {
                Launcher::Bubblewrap(bubblewrap.keeping(rules.clone()))
            }
            Launcher::Seatbelt(seatbelt) => {
                Launcher::Seatbelt(seatbelt.for_job(&rules, self.network))
            }
        };
        sandbox.rules = rules;
        sandbox.opened = opened;
        sandbox.git_look = git_look;
        sandbox
    }

    /// Has `shell`, one that [`SessionSandbox::shell`] made, start its next commands in this sandbox.
    pub(crate) fn take_over(&self, shell: &mut Shell) {
        match &self.launcher {
            Launcher::Bubblewrap(bubblewrap) => shell.start_in_bubblewrap(bubblewrap.clone()),
            Launcher::Seatbelt(seatbelt) => shell.start_in_seatbelt(seatbelt.clone()),
        }
        shell.keep_rules(&self.rules, &self.git_look, &self.watch);
    }

    /// The rules on which files a command can reach.
    pub(crate) fn rules(&self) -> &FileRules {
        &self.rules
    }

    /// What opens a stranger's file for this session, in a sandbox of its own.
    pub(crate) fn file_reader(&self) -> &FileReader {
        &self.file_reader
    }

    /// The jobs on the workspace's checkpoint store in the folder `store`, done with the git at
    /// `git` in a sandbox of their own. It reads what a command here may read, writes the store
    /// alone and has no network. The store's folder exists. A snapshot says of what is hidden
    /// here that it is left out.
    ///
    /// Fails when either lies inside a folder commands may write. A command could then replace
    /// the program or change what a rewind puts back.
    pub fn store_jobs(&self, git: &Path, store: &Path) -> Result<StoreJobs, FileRulesError> {
        let git = self.rules.outside_writable("the git program", git)?;
        let store = self.rules.outside_writable("the checkpoint store", store)?;
        let rules = self.rules.for_checkpoint_store(&store);
        let place = self.place_under(&rules);
        let paths = StorePaths {
            git,
            store,
            workspace: self.rules.workspace.clone(),
        };
        let workspace = &self.rules.workspace;
        let hidden = self.rules.hidden.iter().filter_map(|path| {
            let inside = path.strip_prefix(workspace).ok()?;
            WorkspacePath::new(inside.as_os_str().as_bytes())
        });
        Ok(StoreJobs::new(place, paths).hiding(hidden.collect()))
    }

    /// The look at a push from the session's repository with the `git` program, in a sandbox that reads
    /// what a command may read and has no network. Fails when a command can change that program.
    pub fn push_look(&self, git: &Path) -> Result<PushLookJob, FileRulesError> {
        let git = self.rules.outside_writable("the git program", git)?;
        let folder = beside(&self.rules.temp, PUSH_FOLDER_ENDING);
        let rules = self.rules.for_checkpoint_store(&folder);
        let workspace = self.rules.workspace.clone();
        Ok(PushLookJob::new(
            self.place_under(&rules),
            git,
            folder,
            workspace,
        ))
    }

    /// Where a program starts under these `rules` instead of the session's own.
    fn place_under(&self, rules: &FileRules) -> StorePlace {
        match &self.launcher {
            Launcher::Bubblewrap(bubblewrap) => StorePlace::Bubblewrap(bubblewrap.under(rules)),
            Launcher::Seatbelt(seatbelt) => StorePlace::Seatbelt(seatbelt.under(rules)),
        }
    }

    /// The `PATH` that the server `name` gets when Halter's own is `search_path`: without the
    /// folders that commands may write, where one could put a program that the server then starts.
    /// Read the server's install with this one.
    ///
    /// Those are the folders of every session that has the server by `policy`, so the server is
    /// made of the same programs in each of them.
    pub fn server_search_path(&self, search_path: &OsStr, policy: &Policy, name: &str) -> OsString {
        let written = self.written_beside(policy, name);
        paths_that(search_path, |path| self.is_out_of_reach(path, &written))
    }

    /// The `PATH` that every hook gets when Halter's own is `search_path`, made as
    /// `server_search_path` makes a server's. Read the hook's install with this one.
    ///
    /// The programs of one project's packages are left out too. A hook is approved once for all
    /// its projects, and an environment that is active in one terminal is not in the next.
    pub fn hook_search_path(&self, search_path: &OsStr, policy: &Policy) -> OsString {
        let written = self.written_beside_hooks(policy);
        paths_that(search_path, |path| self.is_for_hooks(path, &written))
    }

    /// The first folder of `search_path` that the hooks of this session alone don't get, since its
    /// commands can write there. A review can't know of it, so a hook that needs a program from
    /// there is another one here than the one that was approved.
    pub fn hidden_from_hooks_here(&self, search_path: &OsStr, policy: &Policy) -> Option<PathBuf> {
        let written = self.written_beside_hooks(policy);
        std::env::split_paths(search_path).find(|path| {
            !self.rules.is_out_of_commands_reach(path)
                && !is_written(path, &written)
                && !is_of_one_project(path)
        })
    }

    /// The real paths of the folders that commands may write in some session that has the server
    /// `name` by `policy`. The files of the server have to lie outside them.
    pub fn written_beside(&self, policy: &Policy, name: &str) -> Vec<PathBuf> {
        self.of_sessions(policy.extensions.written_beside(name))
    }

    /// The real paths of the folders that commands may write in the session of any project of
    /// `policy`. The files of a hook have to lie outside them.
    pub fn written_beside_hooks(&self, policy: &Policy) -> Vec<PathBuf> {
        self.of_sessions(policy.extensions.written_beside_hooks())
    }

    /// Those of the folders `written` by the sessions of project tables that a session can open in.
    fn of_sessions(&self, mut written: Vec<PathBuf>) -> Vec<PathBuf> {
        let halter_home = fs::canonicalize(&self.halter_home);
        let halter_home = halter_home.as_ref().unwrap_or(&self.halter_home);
        // No session opens in a folder that holds Halter's own, such as the home folder. Its table
        // is there for the projects below it.
        written.retain(|folder| !halter_home.starts_with(folder));
        written
    }

    /// Whether `path` lies outside what this session's commands may write and outside `written`.
    fn is_out_of_reach(&self, path: &Path, written: &[PathBuf]) -> bool {
        self.rules.is_out_of_commands_reach(path) && !is_written(path, written)
    }

    fn is_for_hooks(&self, path: &Path, written: &[PathBuf]) -> bool {
        self.is_out_of_reach(path, written) && !is_of_one_project(path)
    }

    /// A sandbox for the program of `server`, which stays up for many calls. The program sees the
    /// system's own folders, the files of its install, and of the workspace what its settings
    /// say. It reaches only its own hosts, through a proxy that takes nobody else's requests,
    /// and gets only its own credentials, with their values from `current`, Halter's own
    /// environment. A host the `policy` refuses stays refused. On macOS a program with a host may
    /// also ask the system to check a certificate, when `ExtensionInstall::certificate_check` says
    /// that the system does so. The program starts in its own temporary folder. No variable but its credentials names a folder that commands may write.
    /// Nothing starts here but the proxy.
    ///
    /// Fails when a file of the install lies where a command can write or in a hidden place,
    /// when the server may write a workspace with no repository of its own, when a credential is
    /// not set, and when the proxy cannot start.
    pub fn for_server(
        &self,
        server: ServerProgram<'_>,
        policy: &Policy,
        current: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Result<ProgramSandbox, ServerSandboxError> {
        let settings = server.settings;
        let temp = beside(&self.rules.temp, &format!(".mcp-{}", server.name));
        let files = extension_files(&self.rules, server.install, settings.workspace, &temp)?;
        refuse_without_repository(&files.rules)?;
        let current: Vec<(OsString, OsString)> = current.into_iter().collect();
        let password = server.password;
        let mask = mask_for(&settings.credentials, &current)
            .also_hiding(&password.forms(), "[proxy password]");
        let written = self.written_beside(policy, server.name);
        let mut environment =
            clean_environment(current, &settings.credentials, &temp.join("cache"), &temp)
                .with_paths_that(
                    |path| self.is_out_of_reach(path, &written),
                    &settings.credentials,
                );
        for name in &settings.credentials {
            let is_set =
                |(set, value): &(OsString, OsString)| set == name.as_str() && !value.is_empty();
            if !environment.passed.iter().any(is_set) {
                return Err(ServerSandboxError::NoCredential(name.clone()));
            }
        }
        let way_out = if settings.hosts.is_empty() {
            None
        } else {
            let rule = host_rule(&settings.hosts, policy)?;
            Some((rule, password.clone()))
        };
        let (launcher, proxy) = self
            .server_launcher(
                &files,
                server.name,
                server.install.certificate_check(),
                way_out,
            )
            .map_err(ServerSandboxError::Proxy)?;
        let proxy = proxy.map(|(proxy, port)| {
            environment = environment
                .clone()
                .through_own_proxy(port, &password, &settings.hosts);
            Arc::new(proxy)
        });
        Ok(ProgramSandbox {
            launcher,
            command: settings.command.clone(),
            environment: environment.passed,
            temp,
            proxy,
            mask,
        })
    }

    /// A sandbox for a hook, which runs once and is made of `install`. The hook sees what a server
    /// would: the system's own folders, the files of its install, and the workspace, which it may
    /// change only when it runs after a call. It reaches no host and gets no credential. It starts
    /// in a temporary folder that the session's hooks share, so only one may run at a time.
    ///
    /// Fails when a file of the install lies where a command can write or in a hidden place.
    pub fn for_hook(
        &self,
        hook: &HookSettings,
        install: &ExtensionInstall,
        policy: &Policy,
        current: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Result<ProgramSandbox, FileRulesError> {
        let temp = beside(&self.rules.temp, HOOK_FOLDER_ENDING);
        let workspace = match hook.when {
            HookTime::BeforeCall => ServerWorkspace::Read,
            HookTime::AfterCall => ServerWorkspace::Write,
        };
        let files = extension_files(&self.rules, install, workspace, &temp)?;
        let written = self.written_beside_hooks(policy);
        let environment = clean_environment(current, &[], &temp.join("cache"), &temp)
            .with_paths_that(|path| self.is_for_hooks(path, &written), &[]);
        Ok(ProgramSandbox {
            launcher: self.offline_launcher(&files, install.certificate_check()),
            command: hook.command.clone(),
            environment: environment.passed,
            temp,
            proxy: None,
            // It gets no credential, and can still print one that it reads in a call.
            mask: self.mask().clone(),
        })
    }

    /// What starts a program that sees `files` and has no way to any host.
    fn offline_launcher(&self, files: &ExtensionFiles, check: CertificateCheck) -> ProgramLauncher {
        match &self.launcher {
            Launcher::Bubblewrap(bubblewrap) => {
                ProgramLauncher::Bubblewrap(bubblewrap.for_extension(files))
            }
            Launcher::Seatbelt(seatbelt) => ProgramLauncher::Seatbelt(
                seatbelt.for_extension(files, None, check),
                Box::new(files.rules.clone()),
            ),
        }
    }

    /// What starts the server `name`, which sees `files`. With a `way_out` it has a proxy that
    /// keeps to the rule and asks for the password. The proxy comes with the port of the loopback
    /// address where the server finds it.
    fn server_launcher(
        &self,
        files: &ExtensionFiles,
        name: &str,
        certificate_check: CertificateCheck,
        way_out: Option<(HostRule, ProxyPassword)>,
    ) -> io::Result<(ProgramLauncher, Option<(RunningProxy, u16)>)> {
        let Some((rule, password)) = way_out else {
            return Ok((self.offline_launcher(files, certificate_check), None));
        };
        match &self.launcher {
            Launcher::Bubblewrap(bubblewrap) => {
                let bubblewrap = bubblewrap.for_extension(files);
                let socket = server_proxy_socket(&self.rules.temp, name);
                let proxy = RunningProxy::at_socket_with_password(rule, password, &socket)?;
                let bubblewrap = bubblewrap.through_proxy(socket);
                Ok((
                    ProgramLauncher::Bubblewrap(bubblewrap),
                    Some((proxy, BRIDGE_PORT)),
                ))
            }
            Launcher::Seatbelt(seatbelt) => {
                let (proxy, port) = RunningProxy::on_port_with_password(rule, password)?;
                let seatbelt = seatbelt.for_extension(files, Some(port), certificate_check);
                let rules = Box::new(files.rules.clone());
                Ok((
                    ProgramLauncher::Seatbelt(seatbelt, rules),
                    Some((proxy, port)),
                ))
            }
        }
    }

    /// Writes what this sandbox does into `boundary`: the program, the folders and the
    /// variables commands get.
    pub(crate) fn describe(&self, boundary: &mut Boundary) {
        boundary.sandbox_tool = Some(self.tool.clone());
        boundary.read_only = self.rules.workspace_access == WorkspaceAccess::ReadOnly;
        boundary.writable = self.rules.all_writable().map(path_text).collect();
        boundary.protected = self
            .rules
            .protected
            .iter()
            .map(|path| path_text(path))
            .collect();
        boundary.hidden = self
            .rules
            .hidden
            .iter()
            .map(|path| path_text(path))
            .collect();
        let mut passed: Vec<String> = self
            .environment
            .passed
            .iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .chain([GIT_PROMPT_VARIABLE.to_owned(), OUTPUTS_VARIABLE.to_owned()])
            .collect();
        passed.sort();
        passed.dedup();
        boundary.environment.passed = passed;
        boundary
            .environment
            .held_back
            .clone_from(&self.environment.held_back);
        boundary.environment.granted = self.grants.names();
        boundary.environment.handed_over = self.grants.handed_over();
    }
}

impl fmt::Debug for SessionSandbox {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self
            .environment
            .passed
            .iter()
            .map(|(name, _)| name)
            .collect();
        formatter
            .debug_struct("SessionSandbox")
            .field("rules", &self.rules)
            .field("tool", &self.tool)
            .field("passed", &names)
            .field("proxy", &self.proxy)
            .finish_non_exhaustive()
    }
}

/// The rule of the proxy that commands go through in a session under `policy`.
///
/// # Errors
///
/// Fails when an entry does not read as a host, which no policy that was read from a file has.
pub fn commands_host_rule(policy: &Policy) -> Result<HostRule, BadHost> {
    host_rule(&policy.allowed_hosts, policy)?.with_public_hosts(&policy.public_hosts)
}

/// The variables that commands get under `policy` besides the usual ones, without those in
/// `hidden_env`.
fn names_to_pass(policy: &Policy, hidden_env: &[String]) -> Vec<String> {
    let named = policy.pass.iter();
    let not_hidden = named.filter(|name| !hidden_env.contains(name));
    let sdk = SDK_VARIABLE.to_owned();
    not_hidden.cloned().chain([sdk]).collect()
}

/// A proxy's rule from the hosts it is to allow and the refused-host rules of `policy`.
fn host_rule(allowed: &[String], policy: &Policy) -> Result<HostRule, BadHost> {
    let refused: Vec<String> = policy
        .rules
        .iter()
        .filter_map(|sourced| match &sourced.rule {
            PolicyRule::RefusedHost(host) => Some(host.clone()),
            PolicyRule::Frozen(_) | PolicyRule::Refuse(_) | PolicyRule::Ask(_) => None,
        })
        .collect();
    HostRule::new(allowed, &refused)
}

/// Where the session's proxy listens on Linux: beside its temporary folder `temp`, so each
/// session has its own, and none is inside a folder commands can write.
fn proxy_socket(temp: &Path) -> PathBuf {
    beside(temp, ".proxy")
}

/// Where the proxy of the job with the number `job` listens in the session with the temporary folder
/// `temp`.
fn job_proxy_socket(temp: &Path, job: u32) -> PathBuf {
    beside(temp, &format!(".job-{job}.proxy"))
}

/// Where the proxy of the server `name` listens in the session with the temporary folder `temp`.
/// A socket's path may have about 100 bytes, so the name, which can be long, is not in it.
fn server_proxy_socket(temp: &Path, name: &str) -> PathBuf {
    let hash = sha256_hex(name.as_bytes());
    beside(temp, &format!(".mcp-{}.proxy", &hash[..8]))
}

/// What the name of the folder for the watch's markers has after that of the session's temporary
/// folder, which it lies beside, where no command can write.
pub const WATCH_FOLDER_ENDING: &str = ".watch";

/// The same for the folder in which the commits of a push are looked at.
pub const PUSH_FOLDER_ENDING: &str = ".push";

/// The path beside `folder` whose name is the folder's with `ending` after it.
fn beside(folder: &Path, ending: &str) -> PathBuf {
    let mut name = folder.as_os_str().to_owned();
    name.push(ending);
    PathBuf::from(name)
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Whether `path` leads into one of the folders `written` by commands.
fn is_written(path: &Path, written: &[PathBuf]) -> bool {
    let real = fs::canonicalize(path);
    let real = real.as_deref().unwrap_or(path);
    written.iter().any(|folder| real.starts_with(folder))
}

/// Whether the folder `path` holds the programs of a Python virtual environment or of Node
/// packages.
fn is_of_one_project(path: &Path) -> bool {
    let is_environment = path
        .parent()
        .is_some_and(|folder| folder.join(PYTHON_ENVIRONMENT).is_file());
    is_environment || path.iter().any(|step| step == NODE_PACKAGES)
}

/// The value of `PATH` in the environment `current`.
fn search_path_in(current: &[(OsString, OsString)]) -> OsString {
    let path = current.iter().find(|(name, _)| name == "PATH");
    path.map_or_else(OsString::new, |(_, value)| value.clone())
}

/// The files that Halter runs or goes by itself in a session in the sandbox `program` builds, with this
/// `profile` and `policy`, beside those of the user's servers and hooks. A command that could change one
/// would run outside the sandbox, or send the user's key elsewhere.
fn files_of_halter(program: &SandboxProgram, profile: &Path, policy: &Policy) -> Vec<PathBuf> {
    let mut files = match program {
        SandboxProgram::Bubblewrap { program, entry, .. } => vec![program.clone(), entry.clone()],
        SandboxProgram::Seatbelt { entry } => vec![entry.clone()],
    };
    files.push(profile.to_owned());
    files.extend(policy.review.as_ref().map(|review| review.profile.clone()));
    let advisor = policy.advisor.as_ref();
    files.extend(advisor.map(|advisor| advisor.profile.clone()));
    files.extend(policy.inspector.clone());
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::HookTime;
    use crate::network_use::HostRefusal;
    use crate::policy::{ProjectExtensions, SourcedRule};
    use crate::request_target::connect_target;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    fn paths() -> SessionPaths {
        SessionPaths {
            pages: None,
            workspace: PathBuf::from("/no-such-root/work"),
            temp: PathBuf::from("/no-such-root/home/.halter/temp/s1"),
            cache: PathBuf::from("/no-such-root/home/.halter/cache/work"),
            home: PathBuf::from("/no-such-root/home"),
            halter_home: PathBuf::from("/no-such-root/home/.halter"),
            sessions: PathBuf::from("/no-such-root/home/.halter/sessions"),
            outputs: PathBuf::from("/no-such-root/home/.halter/sessions/s1/outputs"),
            skills: None,
            profile: PathBuf::from("/no-such-root/home/.halter/profile.toml"),
        }
    }

    #[test]
    fn a_folder_of_programs_is_not_offered_when_another_in_the_path_is_not_text() {
        use std::os::unix::ffi::OsStringExt;
        let home = std::env::temp_dir().join(format!("halter-path-bytes-{}", std::process::id()));
        for folder in ["tools/bin", "Desktop"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        let home = home.canonicalize().unwrap();
        let mut path = home.join("tools/bin").into_os_string();
        path.push(OsString::from_vec(b":/no-such/caf\xe9/bin".to_vec()));
        let paths = SessionPaths {
            home: home.clone(),
            ..paths()
        };
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let (policy, access) = (Policy::default(), WorkspaceAccess::Writable);
        let current = [(OsString::from("PATH"), path)];
        let sandbox = SessionSandbox::new(program, &paths, &policy, &[], current, access).unwrap();
        let files = ["tools/bin/git", "Desktop/note"].map(|file| home.join(file));
        let offered = sandbox.folders_to_open(&files);
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(offered, [home.join("Desktop")]);
    }

    #[test]
    fn a_folder_that_holds_a_writable_one_of_the_policy_is_not_offered() {
        let home = std::env::temp_dir().join(format!("halter-offered-{}", std::process::id()));
        for folder in ["builds/cache", "Desktop"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        let home = home.canonicalize().unwrap();
        let policy = Policy {
            writable: vec![home.join("builds/cache")],
            ..Policy::default()
        };
        let paths = SessionPaths {
            home: home.clone(),
            ..paths()
        };
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let access = WorkspaceAccess::Writable;
        let sandbox = SessionSandbox::new(program, &paths, &policy, &[], [], access).unwrap();
        let files = ["builds/note", "Desktop/note", "Desktop/plan"].map(|file| home.join(file));
        let offered = sandbox.folders_to_open(&files);
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(offered, [home.join("Desktop")]);
    }

    #[test]
    fn what_took_the_place_of_a_folder_since_the_question_is_not_opened() {
        let home = std::env::temp_dir().join(format!("halter-replaced-{}", std::process::id()));
        for folder in ["Desktop", "Documents"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        let home = home.canonicalize().unwrap();
        std::fs::write(home.join("a file"), "").unwrap();
        std::os::unix::fs::symlink(home.join("Documents"), home.join("a link")).unwrap();
        let paths = SessionPaths {
            home: home.clone(),
            ..paths()
        };
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let (policy, access) = (Policy::default(), WorkspaceAccess::Writable);
        let sandbox = SessionSandbox::new(program, &paths, &policy, &[], [], access).unwrap();
        let agreed = ["a file", "a link", "Desktop"].map(|name| home.join(name));
        let opened = sandbox.opening(&agreed).opened().to_vec();
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(opened, [home.join("Desktop")]);
    }

    #[test]
    fn closing_the_folders_forgets_nothing_that_is_still_to_be_looked_after() {
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let (policy, access) = (Policy::default(), WorkspaceAccess::Writable);
        let mut sandbox = SessionSandbox::new(program, &paths(), &policy, &[], [], access).unwrap();
        assert!(sandbox.opening_none().git_is_looked_after());
        sandbox.git_look = SharedLook::before_a_job();
        assert!(!sandbox.opening_none().git_is_looked_after());
    }

    #[test]
    fn an_opened_folder_takes_no_protection_away_and_leaves_no_rule_once_it_is_closed() {
        let home = std::env::temp_dir().join(format!("halter-closed-{}", std::process::id()));
        std::fs::create_dir_all(home.join("Desktop/.halter")).unwrap();
        let home = home.canonicalize().unwrap();
        let paths = SessionPaths {
            home: home.clone(),
            ..paths()
        };
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let (policy, access) = (Policy::default(), WorkspaceAccess::Writable);
        let sandbox = SessionSandbox::new(program, &paths, &policy, &[], [], access).unwrap();
        let opened = sandbox.opening(&[home.join("Desktop")]);
        std::fs::remove_dir_all(&home).unwrap();
        let mut protected = sandbox.rules.protected.clone();
        assert_ne!(protected, [] as [PathBuf; 0]);
        protected.push(home.join("Desktop/.halter"));
        assert_eq!(opened.rules.protected, protected);
        assert_eq!(opened.opening_none().rules, sandbox.rules);
    }

    #[test]
    fn debug_output_names_the_variables_without_their_values() {
        let paths = paths();
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let current = [("PATH".into(), "/made/up/value".into())];
        let sandbox = SessionSandbox::new(
            program,
            &paths,
            &Policy::default(),
            &[],
            current,
            WorkspaceAccess::Writable,
        )
        .unwrap();
        let shown = format!("{sandbox:?}");
        assert!(shown.contains("\"PATH\""), "{shown}");
        assert!(!shown.contains("/made/up/value"), "{shown}");
    }

    #[test]
    fn the_prompt_is_told_of_the_grants_and_of_a_workspace_that_stays_as_it_is() {
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let current = Vec::new();
        let access = WorkspaceAccess::ReadOnly;
        let sandbox =
            SessionSandbox::new(program, &paths(), &Policy::default(), &[], current, access);
        let value = [("CI_TOKEN".into(), "made-up".into())];
        let sandbox = sandbox
            .unwrap()
            .granting(&["CI_TOKEN".to_owned()], value, &BTreeMap::new(), &[])
            .unwrap();
        let facts = sandbox.prompt_facts();
        assert_eq!(facts.handed_over, ["CI_TOKEN"]);
        assert_eq!(facts.stood_in_for, [] as [&str; 0]);
        assert_eq!(facts.workspace_access, WorkspaceAccess::ReadOnly);
    }

    #[tokio::test]
    async fn the_proxy_for_commands_lets_a_public_host_through_and_a_refused_one_not() {
        let policy = Policy {
            public_hosts: vec!["docs.example".to_owned(), "uploads.example".to_owned()],
            rules: vec![SourcedRule {
                rule: PolicyRule::RefusedHost("uploads.example".to_owned()),
                from: "/no-such-root/home/.halter/policy.toml".into(),
            }],
            ..Policy::default()
        };
        let rule = commands_host_rule(&policy).unwrap();
        let answer = async |target| {
            let address = "203.0.113.7".parse().unwrap();
            let target = connect_target(target).unwrap();
            let found = |_, _| std::future::ready(Ok(vec![address]));
            rule.check(&target, found)
                .await
                .map(|reached| reached.len())
        };
        assert_eq!(answer("docs.example:443").await, Ok(1));
        assert_eq!(answer("uploads.example:443").await, Err(HostRefusal::Rule));
    }

    #[test]
    fn a_server_finds_no_program_in_a_folder_that_commands_may_write() {
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let access = WorkspaceAccess::Writable;
        let policy = Policy::default();
        let sandbox = SessionSandbox::new(program, &paths(), &policy, &[], [], access).unwrap();
        let path = OsStr::new("/no-such-root/work/bin:/usr/bin:/no-such-root/tools");
        assert_eq!(
            sandbox.server_search_path(path, &policy, "tracker"),
            "/usr/bin:/no-such-root/tools"
        );
    }

    #[test]
    fn the_python_that_a_hook_finds_by_its_name_keeps_its_library_closed() {
        let scratch = std::env::temp_dir().join(format!("halter-hook-lib-{}", std::process::id()));
        let packages = scratch.join("tools/lib/python3.13/site-packages");
        for folder in [&packages, &scratch.join("tools/bin"), &scratch.join("own")] {
            fs::create_dir_all(folder).unwrap();
        }
        let scratch = scratch.canonicalize().unwrap();
        fs::write(scratch.join("tools/lib/python3.13/os.py"), "").unwrap();
        fs::write(
            packages.join("own.pth"),
            scratch.join("own").to_str().unwrap(),
        )
        .unwrap();
        fs::write(scratch.join("check.py"), "#!/usr/bin/env python3.13\n").unwrap();
        let python = scratch.join("tools/bin/python3.13");
        fs::write(&python, "").unwrap();
        fs::set_permissions(&python, fs::Permissions::from_mode(0o755)).unwrap();
        let mut policy = Policy::default();
        policy.extensions.hooks.push(HookSettings {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec![scratch.join("check.py").display().to_string()],
            read: Vec::new(),
            time_limit: Duration::from_secs(10),
            enabled: true,
        });
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let path = ("PATH".into(), scratch.join("tools/bin").into_os_string());
        let access = WorkspaceAccess::Writable;
        let sandbox = SessionSandbox::new(program, &paths(), &policy, &[], [path], access).unwrap();
        for file in ["check.py", "tools/lib/python3.13", "own"] {
            assert!(sandbox.relied_on.contains(&scratch.join(file)), "{file}");
        }
        fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn a_server_finds_the_same_programs_in_every_session_that_has_it() {
        let scratch = std::env::temp_dir().join(format!("halter-same-path-{}", std::process::id()));
        for folder in ["code/bin", "other/bin", "extra", "free/bin", "home/.halter"] {
            fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        let table = |folder: &str, server: &str, writable: &[&str]| ProjectExtensions {
            folder: scratch.join(folder),
            on: vec![server.to_owned()],
            off: Vec::new(),
            hooks: Vec::new(),
            writable: writable.iter().map(|path| scratch.join(path)).collect(),
        };
        let mut policy = Policy::default();
        policy.extensions.projects = vec![
            table("code", "tracker", &["extra"]),
            table("home", "tracker", &[]),
            table("other", "wiki", &[]),
        ];
        let paths = SessionPaths {
            halter_home: scratch.join("home/.halter"),
            ..paths()
        };
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let access = WorkspaceAccess::Writable;
        // Its own workspace is none of these.
        let sandbox = SessionSandbox::new(program, &paths, &policy, &[], [], access).unwrap();
        let found = |server: &str| {
            let folders = ["code/bin", "other/bin", "extra", "free/bin", "home"];
            let path = std::env::join_paths(folders.map(|folder| scratch.join(folder))).unwrap();
            let kept = sandbox.server_search_path(&path, &policy, server);
            let kept: Vec<_> = std::env::split_paths(&kept).collect();
            let inside = kept.iter().map(|path| path.strip_prefix(&scratch).unwrap());
            let inside = inside.map(|path| path.display().to_string());
            inside.collect::<Vec<_>>()
        };
        assert_eq!(found("tracker"), ["other/bin", "free/bin", "home"]);
        assert_eq!(found("wiki"), ["code/bin", "extra", "free/bin", "home"]);
        fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn only_a_session_that_is_given_a_folder_for_skills_has_a_place_for_them() {
        for skills in [None, Some(PathBuf::from("/no-such-root/skills"))] {
            let paths = SessionPaths { skills, ..paths() };
            let program = SandboxProgram::Seatbelt {
                entry: PathBuf::from("/usr/bin/halter"),
            };
            let access = WorkspaceAccess::Writable;
            let policy = Policy::default();
            let sandbox = SessionSandbox::new(program, &paths, &policy, &[], [], access).unwrap();
            assert_eq!(sandbox.has_a_place_for_skills(), paths.skills.is_some());
        }
    }

    #[test]
    fn halter_s_home_is_hidden_from_commands_and_the_workspace_is_not() {
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let access = WorkspaceAccess::Writable;
        let policy = Policy::default();
        let sandbox = SessionSandbox::new(program, &paths(), &policy, &[], [], access).unwrap();
        assert!(sandbox.hides(Path::new("/no-such-root/home/.halter/policy.toml")));
        assert!(!sandbox.hides(Path::new("/no-such-root/work/notes.txt")));
    }

    #[test]
    fn the_store_and_its_git_must_lie_where_no_command_can_write() {
        let paths = paths();
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let sandbox = SessionSandbox::new(
            program,
            &paths,
            &Policy::default(),
            &[],
            [],
            WorkspaceAccess::Writable,
        )
        .unwrap();
        let git = Path::new("/usr/bin/git");
        let store = paths.halter_home.join("checkpoints/work-1");
        assert!(sandbox.store_jobs(git, &store).is_ok());
        assert!(
            sandbox
                .store_jobs(&paths.workspace.join("git"), &store)
                .is_err()
        );
        assert!(
            sandbox
                .store_jobs(git, &paths.workspace.join("store"))
                .is_err()
        );

        // A link on the way is followed once, so nobody can turn it to another program later.
        let scratch = std::env::temp_dir().canonicalize().unwrap();
        let scratch = scratch.join(format!("halter-store-jobs-{}", std::process::id()));
        std::fs::create_dir_all(scratch.join("real/store")).unwrap();
        std::fs::write(scratch.join("real/git"), "").unwrap();
        let link = scratch.join("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(scratch.join("real"), &link).unwrap();
        let through_link = sandbox.store_jobs(&link.join("git"), &link.join("store"));
        let direct = sandbox.store_jobs(&scratch.join("real/git"), &scratch.join("real/store"));
        std::fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(through_link.unwrap(), direct.unwrap());
    }

    #[test]
    fn a_snapshot_is_told_what_is_hidden_in_the_workspace() {
        let paths = paths();
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let policy = Policy {
            hidden: vec![
                paths.workspace.join("private/key"),
                PathBuf::from("/no-such-root/elsewhere"),
            ],
            ..Policy::default()
        };
        let access = WorkspaceAccess::Writable;
        let sandbox = SessionSandbox::new(program, &paths, &policy, &[], [], access).unwrap();
        let store = paths.halter_home.join("checkpoints/work-1");
        let jobs = sandbox.store_jobs(Path::new("/usr/bin/git"), &store);
        let jobs = jobs.unwrap();
        let hidden = WorkspacePath::new("private/key").unwrap();
        assert_eq!(jobs.clone().hiding(vec![hidden]), jobs);
        assert_ne!(jobs.clone().hiding(Vec::new()), jobs);
    }

    #[test]
    fn the_shell_reads_script_files_against_the_sandboxs_writable_folders() {
        let paths = paths();
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let sandbox = SessionSandbox::new(
            program,
            &paths,
            &Policy::default(),
            &[],
            [],
            WorkspaceAccess::Writable,
        )
        .unwrap();
        let outputs = OutputFolder::new(&paths.outputs, OutputLimits::DEFAULT);
        let shown = format!("{:?}", sandbox.shell(paths.workspace.clone(), outputs));
        let writable: Vec<&Path> = sandbox.rules.all_writable().collect();
        assert!(
            writable.contains(&paths.workspace.as_path()),
            "{writable:?}"
        );
        assert!(
            shown.contains(&format!("writable: Some({writable:?})")),
            "{shown}"
        );
    }

    /// The sandbox of a server that may reach `hosts`, in a session under Seatbelt whose commands may
    /// start Chromium.
    fn server_under_seatbelt(hosts: &[&str]) -> (ProgramSandbox, Seatbelt) {
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let policy = Policy::default();
        let session = SessionSandbox::new(
            program,
            &paths(),
            &policy,
            &[],
            [],
            WorkspaceAccess::Writable,
        )
        .unwrap()
        .with_test_browsers();
        let settings = LocalServer {
            command: vec!["/bin/sh".to_owned()],
            credentials: Vec::new(),
            hosts: hosts.iter().map(ToString::to_string).collect(),
            workspace: ServerWorkspace::None,
            read: Vec::new(),
        };
        let install = ExtensionInstall::read(&settings.command, &[], OsStr::new("")).unwrap();
        let server = ServerProgram {
            name: "example",
            settings: &settings,
            install: &install,
            password: ProxyPassword::new([7; 16]),
        };
        let sandbox = session.for_server(server, &policy, []).unwrap();
        let ProgramLauncher::Seatbelt(seatbelt, _) = &sandbox.launcher else {
            panic!("the launcher is not Seatbelt");
        };
        let seatbelt = seatbelt.clone();
        (sandbox, seatbelt)
    }

    #[test]
    fn a_server_under_seatbelt_gets_the_one_port_its_profile_opens() {
        use std::io::{Read, Write};

        let (sandbox, seatbelt) = server_under_seatbelt(&["example.com"]);
        let (_, address) = sandbox
            .environment
            .iter()
            .find(|(name, _)| name == "https_proxy")
            .unwrap();
        let address = address.to_string_lossy();
        let port = address.rsplit(':').next().unwrap();
        let opened = format!("(remote ip \"localhost:{port}\")");
        assert!(seatbelt.profile().contains(&opened), "{address}");

        let mut client =
            std::net::TcpStream::connect(("127.0.0.1", port.parse().unwrap())).unwrap();
        client
            .write_all(b"CONNECT example.com:443 HTTP/1.1\r\n\r\n")
            .unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 407"), "{answer}");
    }

    #[test]
    fn a_server_under_seatbelt_with_no_hosts_gets_no_proxy() {
        let (sandbox, seatbelt) = server_under_seatbelt(&[]);
        assert!(sandbox.proxy.is_none());
        assert!(!seatbelt.profile().contains("(remote ip"));
    }

    #[test]
    fn test_browsers_open_a_name_and_a_value_to_commands_and_jobs_and_none_to_servers() {
        let name = "MachPortRendezvousServer";
        let sandbox = |program| {
            let policy = Policy::default();
            let access = WorkspaceAccess::Writable;
            SessionSandbox::new(program, &paths(), &policy, &[], [], access).unwrap()
        };
        let entry = PathBuf::from("/usr/bin/halter");
        let plain = sandbox(SandboxProgram::Seatbelt { entry });
        let profile = |sandbox: &SessionSandbox| match &sandbox.launcher {
            Launcher::Seatbelt(seatbelt) => seatbelt.profile().to_owned(),
            Launcher::Bubblewrap(_) => panic!("the launcher is not Seatbelt"),
        };
        assert!(!profile(&plain).contains(name));

        let opened = plain.clone().with_test_browsers();

        let added = profile(&opened).replacen(&profile(&plain), "", 1);
        assert_eq!(
            added,
            "(allow mach-register mach-lookup\n  (global-name-regex \
             #\"^org\\.chromium\\.Chromium\\.MachPortRendezvousServer\\.[0-9]+$\"))\n\
             (allow sysctl-read (sysctl-name \"kern.hv_vmm_present\"))\n"
        );
        let Launcher::Seatbelt(seatbelt) = &opened.launcher else {
            panic!("the launcher is not Seatbelt");
        };
        assert!(!seatbelt.under(&opened.rules).profile().contains(name));
        let job = |sandbox: &SessionSandbox| {
            let Launcher::Seatbelt(seatbelt) = &sandbox.launcher else {
                panic!("the launcher is not Seatbelt");
            };
            seatbelt.for_job(&sandbox.rules.for_job(), Network::NONE)
        };
        assert!(job(&opened).profile().contains(name));
        assert!(!job(&plain).profile().contains(name));
        let (_, server) = server_under_seatbelt(&[]);
        for asked_for in [name, "kern.hv_vmm_present"] {
            assert!(!server.profile().contains(asked_for), "{asked_for}");
        }
    }

    #[test]
    fn commands_are_told_where_the_systems_headers_are_and_a_server_is_not() {
        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let policy = Policy::default();
        let current = [(SDK_VARIABLE.into(), "/developer/sdk".into())];
        let access = WorkspaceAccess::Writable;
        let sandbox =
            SessionSandbox::new(program, &paths(), &policy, &[], current.clone(), access).unwrap();
        let told = sandbox.passed_value(SDK_VARIABLE);
        assert_eq!(told.as_deref(), Some("/developer/sdk"));

        let settings = LocalServer {
            command: vec!["/bin/sh".to_owned()],
            credentials: Vec::new(),
            hosts: Vec::new(),
            workspace: ServerWorkspace::None,
            read: Vec::new(),
        };
        let install = ExtensionInstall::read(&settings.command, &[], OsStr::new("")).unwrap();
        let server = ServerProgram {
            name: "example",
            settings: &settings,
            install: &install,
            password: ProxyPassword::new([7; 16]),
        };
        let server = sandbox.for_server(server, &policy, current).unwrap();
        let mut names = server.environment.iter().map(|(name, _)| name);
        assert!(names.all(|name| name != SDK_VARIABLE));
    }

    #[test]
    fn a_seatbelt_session_sends_its_commands_to_a_running_proxy_that_follows_the_policy() {
        use std::io::{Read, Write};

        let program = SandboxProgram::Seatbelt {
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let policy = Policy {
            loopback: true,
            ..Policy::default()
        };
        let sandbox = SessionSandbox::new(
            program,
            &paths(),
            &policy,
            &[],
            [],
            WorkspaceAccess::Writable,
        )
        .unwrap();
        let Launcher::Seatbelt(seatbelt) = &sandbox.launcher else {
            panic!("the launcher is not Seatbelt");
        };
        let port: u16 = seatbelt
            .profile()
            .split("localhost:")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|port| port.parse().ok())
            .unwrap();
        let value = |wanted: &str| {
            sandbox
                .environment
                .passed
                .iter()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.to_string_lossy().into_owned())
        };
        assert_eq!(
            value("https_proxy"),
            Some(format!("http://127.0.0.1:{port}"))
        );
        assert_eq!(sandbox.loopback, LoopbackPorts::Open);

        // Nothing is allowed, so the proxy refuses the host.
        let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        client
            .write_all(b"CONNECT pypi.org:443 HTTP/1.1\r\n\r\n")
            .unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 403 Forbidden"), "{answer}");

        // The session drops its sandbox once it has made its shell, and the proxy runs on
        // until the shell is gone.
        let outputs = OutputFolder::new(Path::new("/no-such-root/outputs"), OutputLimits::DEFAULT);
        let shell = sandbox.shell(PathBuf::from("/no-such-root/work"), outputs);
        let proxy = Arc::downgrade(&sandbox.proxy);
        drop(sandbox);
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
        drop(shell);
        // Another test may take the freed port at once, so the proxy's end is checked by
        // whether anything still holds it, not by connecting.
        assert!(proxy.upgrade().is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_folder_of_a_program_that_halter_starts_outside_is_offered() {
        let scratch = std::env::temp_dir().join(format!("halter-programs-{}", std::process::id()));
        for name in [
            "work",
            ".halter/temp/s1",
            "tools/homebrew/bin",
            "tools/other",
        ] {
            std::fs::create_dir_all(scratch.join(name)).unwrap();
        }
        let home = scratch.canonicalize().unwrap();
        let paths = SessionPaths {
            workspace: home.join("work"),
            temp: home.join(".halter/temp/s1"),
            halter_home: home.join(".halter"),
            home: home.clone(),
            ..paths()
        };
        let program = SandboxProgram::Bubblewrap {
            program: PathBuf::from("/usr/bin/bwrap"),
            version: "bubblewrap 0.9.0".to_owned(),
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let access = WorkspaceAccess::Writable;
        let sandbox =
            SessionSandbox::new(program, &paths, &Policy::default(), &[], [], access).unwrap();
        let files = [
            "tools/note",
            "tools/homebrew/note",
            "tools/homebrew/bin/x",
            "tools/other/x",
        ];
        let offered = |sandbox: &SessionSandbox| {
            files.map(|file| !sandbox.folders_to_open(&[home.join(file)]).is_empty())
        };
        let before = offered(&sandbox);
        let beside = sandbox.beside_programs([home.join("tools/homebrew")].into_iter());
        let after = offered(&beside);
        std::fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(before, [true; 4]);
        assert_eq!(after, [false, false, false, true]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_bubblewrap_session_listens_on_a_socket_beside_its_temporary_folder() {
        use crate::sandbox::bubblewrap::PROXY_SOCKET_INSIDE;
        use std::io::{Read, Write};
        use std::os::unix::net::UnixStream;

        let scratch =
            std::env::temp_dir().join(format!("halter-session-sandbox-{}", std::process::id()));
        let halter_home = scratch.join(".halter");
        let temp = halter_home.join("temp").join("s1");
        let workspace = scratch.join("work");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        let paths = SessionPaths {
            workspace,
            temp: temp.clone(),
            halter_home: halter_home.clone(),
            ..paths()
        };
        let program = SandboxProgram::Bubblewrap {
            program: PathBuf::from("/usr/bin/bwrap"),
            version: "bubblewrap 0.9.0".to_owned(),
            entry: PathBuf::from("/usr/bin/halter"),
        };
        let sandbox = SessionSandbox::new(
            program,
            &paths,
            &Policy::default(),
            &[],
            [],
            WorkspaceAccess::Writable,
        )
        .unwrap();
        let socket = halter_home.join("temp").join("s1.proxy");
        let Launcher::Bubblewrap(bubblewrap) = &sandbox.launcher else {
            panic!("the launcher is not bubblewrap");
        };
        let pipes = crate::sandbox::bubblewrap::PassedPipes {
            serves_ports: false,
            status: 17,
            stop: 18,
            info: 19,
            pause: None,
        };
        let arguments = bubblewrap.start(0, pipes).unwrap().arguments().to_vec();
        assert!(arguments.windows(3).any(|three| three
            == [
                "--ro-bind".into(),
                socket.clone().into_os_string(),
                PROXY_SOCKET_INSIDE.into()
            ]));
        assert!(arguments.contains(&format!("--bridge-port={BRIDGE_PORT}").into()));
        let https_proxy = sandbox
            .environment
            .passed
            .iter()
            .find(|(name, _)| name == "https_proxy")
            .map(|(_, value)| value.clone());
        assert_eq!(
            https_proxy,
            Some(format!("http://127.0.0.1:{BRIDGE_PORT}").into())
        );

        // Nothing is allowed, so the proxy refuses the host.
        let mut client = UnixStream::connect(&socket).unwrap();
        client
            .write_all(b"CONNECT pypi.org:443 HTTP/1.1\r\n\r\n")
            .unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 403 Forbidden"), "{answer}");

        drop(sandbox);
        assert!(std::fs::symlink_metadata(&socket).is_err());
        std::fs::remove_dir_all(&scratch).unwrap();
    }
}
