//! What starts a server and what a program that runs can be asked, so that a server's life in a
//! session does not depend on how its sandbox is made, or on whether it runs on this machine.

use std::fmt::Debug;
use std::path::Path;
use std::pin::Pin;

use halter_core::network_use::NetworkUse;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::hosted_server::HostedServer;

/// The start of a server under way.
pub type StartingServer<'a> =
    Pin<Box<dyn Future<Output = Result<StartedServer, NotStarted>> + Send + 'a>>;

/// The end of a server's program under way.
pub type EndingProgram = Pin<Box<dyn Future<Output = String> + Send>>;

/// Starts one server's program, as often as it is asked. A hosted server runs already, so its
/// start does nothing.
///
/// Each start first checks that what would run is still what the user approved. Dropping the
/// future leaves nothing running.
pub trait StartServer: Debug + Send + Sync {
    /// Starts the program. It returns once the program runs, which says nothing yet of whether
    /// it speaks the protocol.
    fn start(&self) -> StartingServer<'_>;
}

/// A server that was just started.
#[derive(Debug)]
pub struct StartedServer {
    /// How Halter talks to it.
    pub connection: Connection,
    /// The program itself.
    pub program: Box<dyn ServerProgram>,
}

/// How Halter and a server exchange their messages.
#[derive(Debug)]
pub enum Connection {
    /// Over the pipes of a program on this machine.
    Pipes {
        /// What the program writes.
        output: Box<dyn Output>,
        /// What the program reads.
        input: Box<dyn Input>,
    },
    /// Over HTTPS.
    Hosted(HostedServer),
}

/// The end of a pipe that Halter reads a server's messages from.
pub trait Output: AsyncRead + Debug + Send + Unpin {}

impl<T: AsyncRead + Debug + Send + Unpin> Output for T {}

/// The end of a pipe that Halter writes its messages to a server to.
pub trait Input: AsyncWrite + Debug + Send + Unpin {}

impl<T: AsyncWrite + Debug + Send + Unpin> Input for T {}

/// Why a server's program was not started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    /// It is not what the user approved any more. The text names the change, as in "the file
    /// /opt/server/index.js has changed". Asking again changes nothing.
    Changed(String),
    /// It could not be started this time, for the reason in the text.
    Failed(String),
}

/// A server's program that runs. Dropping it kills the program.
pub trait ServerProgram: Debug + Send + Sync {
    /// The first path hidden from the program, or closed to its writes, that may be open to it
    /// now because a file there was replaced since it started.
    fn first_opened_path(&self) -> Option<&Path>;

    /// The hosts the program reached and was refused since the last time this was asked.
    fn take_network_use(&self) -> NetworkUse;

    /// Ends the program and all it started, and returns the last of what it wrote to its error
    /// output, with its credentials hidden. The caller has dropped the program's pipes, so a
    /// server that ends when its input closes gets a moment to.
    fn end(self: Box<Self>) -> EndingProgram;
}

/// A program that runs on somebody else's machine, where Halter has nothing to watch or end.
#[derive(Debug)]
struct RunsElsewhere;

impl StartServer for HostedServer {
    fn start(&self) -> StartingServer<'_> {
        let started = StartedServer {
            connection: Connection::Hosted(self.clone()),
            program: Box::new(RunsElsewhere),
        };
        Box::pin(std::future::ready(Ok(started)))
    }
}

impl ServerProgram for RunsElsewhere {
    fn first_opened_path(&self) -> Option<&Path> {
        None
    }

    fn take_network_use(&self) -> NetworkUse {
        NetworkUse::default()
    }

    fn end(self: Box<Self>) -> EndingProgram {
        Box::pin(std::future::ready(String::new()))
    }
}
