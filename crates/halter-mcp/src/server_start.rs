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

/// Checks whether a running server can still use the context it opened with.
pub type ReuseServer<'a> = Pin<Box<dyn Future<Output = bool> + Send + 'a>>;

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

    /// Tells before each call whether the server that runs can take it. When it can't, as after its
    /// sign-in was renewed or forgotten, it is ended and [`start`](StartServer::start) is asked for
    /// another, whose tools are compared with the approved ones again. None, as here, where one that
    /// runs always can.
    fn can_reuse(&self) -> Option<ReuseServer<'_>> {
        None
    }
}

/// A server that was just started, and how to talk to it.
#[derive(Debug)]
pub enum StartedServer {
    /// A program on this machine, with its pipes.
    Program {
        /// What the program writes.
        output: Box<dyn Output>,
        /// What the program reads.
        input: Box<dyn Input>,
        /// The program itself.
        program: Box<dyn ServerProgram>,
    },
    /// A server on somebody else's machine, where Halter has nothing to watch or end.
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
    /// Something it needs is out of reach at the moment, as the text says in whole sentences. That
    /// says nothing about the server, so it doesn't count as a failure of it.
    OutOfReach(String),
}

/// A server's program that runs. Dropping it kills the program.
pub trait ServerProgram: Debug + Send + Sync {
    /// The first path hidden from the program, or closed to its writes, that may be open to it
    /// now because a file there was replaced since it started.
    fn first_opened_path(&self) -> Option<&Path>;

    /// The hosts the program reached and was refused since the last time this was asked.
    fn take_network_use(&self) -> NetworkUse;

    /// `written`, which came from the program, with a name in place of each secret that the program
    /// was given, so that neither the model nor the record gets one.
    fn hide_secrets(&self, written: &[u8]) -> Vec<u8>;

    /// Ends the program and all it started, and returns the last of what it wrote to its error
    /// output, with its secrets hidden. The caller has dropped the program's pipes, so a
    /// server that ends when its input closes gets a moment to.
    fn end(self: Box<Self>) -> EndingProgram;
}

impl StartServer for HostedServer {
    fn start(&self) -> StartingServer<'_> {
        Box::pin(std::future::ready(Ok(StartedServer::Hosted(self.clone()))))
    }
}
