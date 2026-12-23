//! `halter mcp`: runs each of its commands until it ends or the user stops it.

use crate::exit::Outcome;
use crate::mcp_list::list;
use crate::mcp_review::review;
use crate::page_command::{can_ask, unless_stopped, width};

/// Lists the servers of the policy file.
pub(crate) fn mcp() -> Outcome {
    unless_stopped(list(width()), "stopped")
}

/// Lets the user look at a server and approve it.
pub(crate) fn mcp_review(name: &str) -> Outcome {
    if !can_ask() {
        let why = "halter mcp review asks questions, so it needs a terminal and no pipe";
        return Outcome::CannotRun(why.to_owned());
    }
    unless_stopped(review(name, width()), "stopped, and nothing was approved")
}
