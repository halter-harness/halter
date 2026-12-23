//! What Halter's reader process does with a file: it works out what the file is.
//!
//! It works on bytes alone and opens nothing, so the process that runs it can be kept from files,
//! the network and other programs.

mod file_kind;

pub use file_kind::file_kind;
