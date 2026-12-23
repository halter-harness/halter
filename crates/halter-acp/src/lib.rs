//! Lets an editor run Halter: the agent's side of the Agent Client Protocol, version 1.
//!
//! The editor starts Halter as a program and the two exchange JSON lines. This crate turns what
//! the editor asks into the core's commands, and the core's events into what the editor shows.
//! No type or error of the protocol library leaves it.

mod connection;
mod editor_lines;
mod event_updates;
mod markdown;
mod offered_servers;
mod prompt_words;
mod question;
mod tool_call_view;

pub use connection::{
    CallableSkill, ConnectionError, NewSession, Opening, Questions, TakesAnAnswer, serve,
};
pub use question::{AskedQuestion, QuestionPart, QuestionWords};
