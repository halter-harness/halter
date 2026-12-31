//! Halter's client for tools that run in another program, over the Model Context Protocol, and the
//! life of such a program in a session.
//!
//! No type or error of the protocol library leaves this crate.

mod answer;
mod client;
mod fault;
mod first_look;
mod hosted_server;
mod message_lines;
mod plain_request;
mod posted_messages;
mod server_life;
mod server_start;
mod watched;
mod web_search;

pub use answer::{Answer, AnswerPart};
pub use client::{CallEnd, Client, ServerTool};
pub use fault::{Fault, ServerError};
pub use first_look::{NoOffer, Offer, first_look};
pub use hosted_server::{HostedServer, HostedServerError};
pub use plain_request::{NoReply, PlainRequest};
pub use server_life::ServerLife;
pub use server_start::{
    EndingProgram, Input, NotStarted, Output, ReuseServer, ServerProgram, StartServer,
    StartedServer, StartingServer,
};
pub use web_search::{WebSearch, search_server};
