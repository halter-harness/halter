//! What can go wrong between Halter and a server.

use thiserror::Error;

/// Why a connection to a server can no longer be used.
///
/// The connection is closed by the time a caller sees one of these. What to do with the program
/// behind it is the caller's choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Fault {
    /// The server closed its output, or stopped reading its input.
    #[error("the server closed the connection")]
    Closed,
    /// The server sent a line or a result that is not part of the protocol.
    #[error("the server sent something that is not the protocol")]
    NotTheProtocol,
    /// The server sent a message over the limit.
    #[error("the server sent a message over 16 MiB")]
    MessageTooLong,
    /// The server sent request after request and did not read the answers.
    #[error("the server sent too many requests without reading the answers")]
    TooManyRequests,
    /// Nothing answers at a hosted server's address, or its certificate is not accepted.
    #[error("the server could not be reached, or its certificate was not accepted")]
    Unreachable,
    /// The name of a hosted server leads to an address that Halter never connects to.
    #[error("the server's name leads to an address that Halter doesn't connect to")]
    AddressRefused,
    /// A hosted server no longer knows the session its calls belong to.
    #[error("the server has forgotten the session it opened")]
    SessionForgotten,
}

/// Why a server could not be opened, or did not list its tools.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ServerError {
    /// The connection broke.
    #[error(transparent)]
    Fault(#[from] Fault),
    /// The server answered with an error of its own. The text is the server's.
    #[error("the server refused: {0}")]
    Refused(String),
    /// The server named the versions of the protocol it speaks, and this opening offers none of
    /// them.
    #[error("the server speaks other versions of the protocol: {}", .0.join(", "))]
    NoSharedVersion(Vec<String>),
    /// The server kept adding pages to its list of tools.
    #[error("the server's list of tools runs past {0} pages")]
    TooManyPages(usize),
}
