//! Lets an editor run Halter: the agent's side of the Agent Client Protocol, version 1.
//!
//! The editor starts Halter as a program and the two exchange JSON lines. This crate turns what
//! the editor asks into the core's commands, and the core's events into what the editor shows.
//! No type or error of the protocol library leaves it.

mod connection;
mod editor_lines;
mod event_updates;
mod listed_sessions;
mod markdown;
mod offered_servers;
mod prompt_pictures;
mod prompt_words;
mod question;
mod shown_pictures;
mod tool_call_view;

pub use connection::{
    AtWork, CallableSkill, ConnectionError, OpenedSession, Opening, Questions, TakesAnAnswer, serve,
};
pub use listed_sessions::EarlierSession;
pub use prompt_pictures::ReadsPicture;
pub use question::{AskedQuestion, QuestionPart, QuestionWords};
