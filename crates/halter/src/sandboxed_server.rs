//! Starts the program of an approved MCP server in its sandbox, as often as a session needs it.

use std::ffi::OsString;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use crate::credentials::environment_with;
use halter_core::clock::SystemClock;
use halter_core::extension_install::ExtensionInstall;
use halter_core::key_store::KeyStore;
use halter_core::network_use::NetworkUse;
use halter_core::pins::{Pin, PinChange};
use halter_core::policy::{LocalServer, Policy};
use halter_core::proxy::password::ProxyPassword;
use halter_core::sandbox::running_program::RunningProgram;
use halter_core::sandbox::session_sandbox::{ServerProgram as Program, SessionSandbox};
use halter_mcp::{
    EndingProgram, NotStarted, ServerProgram, StartServer, StartedServer, StartingServer,
};
use uuid::Uuid;

/// A server the user approved, with all it takes to start it.
#[derive(Debug)]
pub(crate) struct SandboxedServer {
    /// Its name in the policy file.
    pub(crate) name: String,
    /// Its settings, which equal those of the approval.
    pub(crate) settings: LocalServer,
    /// What the user approved.
    pub(crate) approved: Pin,
    /// The session's policy, whose refused hosts are refused to the server too.
    pub(crate) policy: Arc<Policy>,
    /// The session's sandbox, from which the server's is made.
    pub(crate) sandbox: SessionSandbox,
    /// Where the credentials are that the environment lacks.
    pub(crate) stored: Option<KeyStore>,
}

impl StartServer for SandboxedServer {
    fn start(&self) -> StartingServer<'_> {
        Box::pin(async move {
            let search_path = std::env::var_os("PATH").unwrap_or_default();
            let search_path =
                self.sandbox
                    .server_search_path(&search_path, &self.policy, &self.name);
            let install = self.approved_install(search_path).await?;
            self.start_from(&install, self.environment().await?)
                .map_err(NotStarted::Failed)
        })
    }
}

impl SandboxedServer {
    /// The server's files, read just now, when they are still those the user approved.
    async fn approved_install(
        &self,
        search_path: OsString,
    ) -> Result<ExtensionInstall, NotStarted> {
        let (command, read) = (self.settings.command.clone(), self.settings.read.clone());
        // An install can hold up to 1 GiB, and the session goes on meanwhile.
        let reading = tokio::task::spawn_blocking(move || {
            ExtensionInstall::read(&command, &read, &search_path)
        });
        let install = reading
            .await
            .map_err(|error| NotStarted::Failed(error.to_string()))?
            .map_err(|error| NotStarted::Failed(error.to_string()))?
            .with_approved_caches(&self.approved.files);
        match first_changed_file(&install, &self.approved) {
            Some(change) => Err(NotStarted::Changed(change.to_string())),
            None => Ok(install),
        }
    }

    /// Halter's own environment with the value of each of the server's credentials.
    async fn environment(&self) -> Result<Vec<(OsString, OsString)>, NotStarted> {
        let (names, stored) = (self.settings.credentials.clone(), self.stored.clone());
        // A Mac can ask the user about the store, and the session goes on meanwhile.
        let reading =
            tokio::task::spawn_blocking(move || environment_with(&names, stored.as_ref()));
        reading
            .await
            .map_err(|error| NotStarted::Failed(error.to_string()))
    }

    fn start_from(
        &self,
        install: &ExtensionInstall,
        environment: Vec<(OsString, OsString)>,
    ) -> Result<StartedServer, String> {
        let program = Program {
            name: &self.name,
            settings: &self.settings,
            install,
            // 122 of its bits are drawn from the system's source for secrets.
            password: ProxyPassword::new(Uuid::new_v4().into_bytes()),
        };
        let sandbox = self
            .sandbox
            .for_server(program, &self.policy, environment)
            .map_err(|error| error.to_string())?;
        let (running, pipes) = sandbox.start()?;
        Ok(StartedServer::Program {
            output: Box::new(pipes.output),
            input: Box::new(pipes.input),
            program: Box::new(SandboxedProgram(running)),
        })
    }
}

/// The first file of `install` that is not as the user `approved` it.
pub(crate) fn first_changed_file(install: &ExtensionInstall, approved: &Pin) -> Option<PinChange> {
    let now = Pin {
        files: install.pinned().clone(),
        ..approved.clone()
    };
    now.changes_since(approved).into_iter().next()
}

/// The program of a server in its sandbox.
struct SandboxedProgram(RunningProgram);

impl fmt::Debug for SandboxedProgram {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SandboxedProgram")
            .finish_non_exhaustive()
    }
}

impl ServerProgram for SandboxedProgram {
    fn first_opened_path(&self) -> Option<&Path> {
        self.0.first_opened_path()
    }

    fn take_network_use(&self) -> NetworkUse {
        self.0.take_network_use()
    }

    fn hide_secrets(&self, written: &[u8]) -> Vec<u8> {
        self.0.hide_secrets(written)
    }

    fn end(self: Box<Self>) -> EndingProgram {
        Box::pin(self.0.end(&SystemClock))
    }
}
