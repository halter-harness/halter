//! What went out of the machine in a session, and what took it there.

use std::path::Path;

use crate::event::{CalledServer, Entry, Line};
use crate::helper_run::HelperRole;
use crate::outside_actions::outside_reach;
use crate::push::push_tool::push_as_a_server_call;
use crate::tool_findings::never_sent;
use crate::web_tools::WebTool;

/// What a session reached outside the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftMachine {
    /// Each command, run of the check, call to a tool and question to the advisor that did, in the
    /// record's order. One on a branch that a rewind left is here too, since what it sent stays sent.
    pub calls: Vec<Reaching>,
    /// Whether the record has the hosts of every command and background job. Where Halter's proxy
    /// did not see them, or nobody saw the end, `calls` may lack some.
    pub hosts_known: bool,
}

/// A call that reached out of the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reaching {
    /// The line that starts it.
    pub seq: u64,
    /// What it was.
    pub by: ReachedBy,
    /// The hosts it reached.
    pub hosts: Vec<String>,
    /// How many more requests it sent, whose hosts are not in the record.
    pub requests_unnamed: u64,
    /// The names of the credentials it held.
    pub credentials: Vec<String>,
}

/// What reached out of the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReachedBy {
    /// A command, also one that ran as a background job, or a run of the user's check.
    Command(String),
    /// A call to a tool of an MCP server, or a push to GitHub.
    Server(CalledServer),
    /// One of Halter's own web tools.
    Web(WebTool),
    /// A question to the advisor, with the model that got it. The user's messages, what ran and what
    /// changed went with it.
    Advisor(String),
}

/// What left the machine in the session of `lines`, which works in `workspace`.
pub(super) fn left_machine(lines: &[Line], workspace: &Path) -> LeftMachine {
    let reach = outside_reach(lines, 0, workspace);
    // The line that ends a command or a job is the one that names its hosts.
    let all_ended = !reach.actions.iter().any(|action| action.cut_off);
    let commands = reach.actions.into_iter().map(|action| Reaching {
        seq: action.call_seq,
        by: ReachedBy::Command(action.command),
        hosts: action.hosts,
        requests_unnamed: action.requests_unnamed,
        credentials: action.credentials,
    });
    // Requests go unnamed only beside as many hosts as one line holds.
    let reached = |call: &Reaching| !call.hosts.is_empty() || !call.credentials.is_empty();
    let mut calls: Vec<Reaching> = commands.filter(reached).collect();
    calls.extend(tool_calls(lines));
    calls.extend(questions_to_the_advisor(lines));
    calls.sort_by_key(|call| call.seq);
    LeftMachine {
        calls,
        hosts_known: reach.network_known && all_ended,
    }
}

/// The questions to the advisor. One counts once its helper started, since nobody sees whether its
/// model got it.
fn questions_to_the_advisor(lines: &[Line]) -> impl Iterator<Item = Reaching> {
    lines.iter().filter_map(|line| match &line.entry {
        Entry::HelperStarted {
            role: HelperRole::Advisor,
            model,
            ..
        } => Some(Reaching {
            seq: line.seq,
            by: ReachedBy::Advisor(model.clone()),
            hosts: Vec::new(),
            requests_unnamed: 0,
            credentials: Vec::new(),
        }),
        _ => None,
    })
}

/// The calls to MCP servers that reached a host, the pushes to GitHub and the web tools' calls that
/// were sent.
fn tool_calls(lines: &[Line]) -> Vec<Reaching> {
    let mut calls = Vec::new();
    // Calls run one at a time, so a result belongs to the call that started last.
    let mut started = None;
    for line in lines {
        match &line.entry {
            Entry::ToolCallStarted {
                name,
                server,
                input,
                ..
            } => {
                let server = server.clone();
                let server = server.or_else(|| push_as_a_server_call(name, input));
                let by = server.map(ReachedBy::Server);
                let by = by.or_else(|| WebTool::named(name).map(ReachedBy::Web));
                started = by.map(|by| (line.seq, by));
            }
            Entry::ToolCallFinished {
                status,
                duration_ms,
                network,
                ..
            } => {
                let Some((seq, by)) = started.take() else {
                    continue;
                };
                if never_sent(*status, *duration_ms) {
                    continue;
                }
                let mut hosts = network
                    .as_deref()
                    .map_or_else(Vec::new, |used| used.reached.clone());
                if let ReachedBy::Server(CalledServer {
                    host: Some(host), ..
                }) = &by
                    && !hosts.contains(host)
                {
                    hosts.insert(0, host.clone());
                }
                if !hosts.is_empty() || matches!(by, ReachedBy::Web(_)) {
                    calls.push(Reaching {
                        seq,
                        by,
                        hosts,
                        requests_unnamed: 0,
                        credentials: Vec::new(),
                    });
                }
            }
            _ => {}
        }
    }
    calls
}
