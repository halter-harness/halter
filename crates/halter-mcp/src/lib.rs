//! Halter's client for tools that run in another program, over the Model Context Protocol.
//!
//! No type or error of the protocol library leaves this crate.

mod answer;
mod client;
mod fault;
mod message_lines;

pub use answer::{Answer, AnswerPart};
pub use client::{CallEnd, Client, Opening, ServerTool};
pub use fault::{Fault, ServerError};
