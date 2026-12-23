//! What the settings page shows of each MCP server in the policy file.

use halter_core::pins::{ApprovedServer, Pins};
use halter_core::policy::{Policy, ServerPlace, ServerSettings, offered_tool_name};
use halter_core::tool_word::ToolWord;

use crate::halter_home::pins_path;
use crate::mcp_pages::first_line;
use crate::mcp_servers::{LeftOut, check_sizes, is_switched_off, reason, size, usable};

/// An MCP server of the policy file, as new sessions in the project get it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedServer {
    /// Its name.
    pub(crate) name: String,
    /// Whether the policy file gives it to the project.
    pub(crate) is_on: bool,
    /// Why a session can't use it, where it can't.
    pub(crate) problem: Option<ServerProblem>,
    /// The tools that the policy file lists.
    pub(crate) tools: Vec<ListedTool>,
    /// The hosts it may reach.
    pub(crate) hosts: Vec<String>,
    /// The names of the credentials it gets.
    pub(crate) credentials: Vec<String>,
}

/// Why a session can't use a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerProblem {
    /// Whether a yes in a review would put it right.
    pub(crate) needs_review: bool,
    /// The reason, in words that follow a colon and end in a full stop.
    pub(crate) reason: String,
}

/// A tool of a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedTool {
    /// The server's own name for it.
    pub(crate) name: String,
    /// The permission the policy file gives it.
    pub(crate) word: ToolWord,
    /// Its definition as the user approved it, or none when they did not.
    pub(crate) definition: Option<Definition>,
}

/// What the model is told of a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Definition {
    /// The bytes it takes in each request.
    pub(crate) bytes: usize,
    /// The first line that the server wrote about it, safe to show.
    pub(crate) description: String,
}

impl ListedServer {
    /// The tools that a session offers the model while the server is on.
    pub(crate) fn offered(&self) -> impl Iterator<Item = (&ListedTool, &Definition)> {
        let tools = self.tools.iter().filter(|tool| tool.word != ToolWord::Off);
        tools.filter_map(|tool| Some((tool, tool.definition.as_ref()?)))
    }
}

/// Every server in the policy file, with what the user has approved of it. The files of a server
/// are not looked at, which can take seconds.
pub(crate) fn listed_servers(policy: &Policy) -> Vec<ListedServer> {
    let extensions = &policy.extensions;
    if extensions.servers.is_empty() {
        return Vec::new();
    }
    let pins = pins_path().and_then(|path| Pins::read(&path).map_err(|error| error.to_string()));
    let servers = extensions.servers.iter();
    servers
        .map(|(name, settings)| {
            let is_on = extensions.project_servers.contains(name);
            match &pins {
                Ok(pins) => listed(name, settings, is_on, pins.servers.get(name)),
                Err(why) => ListedServer {
                    problem: Some(ServerProblem {
                        needs_review: false,
                        reason: format!("{why}."),
                    }),
                    ..listed(name, settings, is_on, None)
                },
            }
        })
        .collect()
}

/// Why sessions in the project would not start with `server` switched on beside those that are on
/// already, where their tools would take too much of every request.
pub(crate) fn past_a_limit(servers: &[ListedServer], server: &str) -> Option<String> {
    let used = |listed: &&ListedServer| {
        listed.name == server || (listed.is_on && listed.problem.is_none())
    };
    let used = servers.iter().filter(used);
    let sizes = used.flat_map(|listed| {
        let tools = listed.offered();
        tools.map(|(tool, definition)| {
            (
                offered_tool_name(&listed.name, &tool.name),
                definition.bytes,
            )
        })
    });
    let sizes: Vec<(String, usize)> = sizes.collect();
    let sizes: Vec<_> = sizes
        .iter()
        .map(|(name, size)| (name.as_str(), *size))
        .collect();
    check_sizes(&sizes).err()
}

fn listed(
    name: &str,
    settings: &ServerSettings,
    is_on: bool,
    approved: Option<&ApprovedServer>,
) -> ListedServer {
    let (hosts, credentials) = match &settings.place {
        ServerPlace::Local(local) => (local.hosts.clone(), local.credentials.clone()),
        ServerPlace::Hosted { .. } => (Vec::new(), Vec::new()),
    };
    let problem = if is_switched_off(settings) {
        Some(ServerProblem {
            needs_review: false,
            reason: "policy.toml switches off all its tools.".to_owned(),
        })
    } else {
        usable(settings, approved).err().map(|why| ServerProblem {
            needs_review: needs_review(&why),
            reason: reason(name, &why),
        })
    };
    let definition = |tool: &String| {
        let pinned = approved?.pin.tools.get(tool)?;
        let full_name = offered_tool_name(name, tool);
        Some(Definition {
            bytes: size(&full_name, &pinned.description, &pinned.input_schema),
            description: first_line(&pinned.description),
        })
    };
    let tools = settings.tools.iter().map(|(tool, word)| ListedTool {
        name: tool.clone(),
        word: *word,
        definition: definition(tool),
    });
    ListedServer {
        name: name.to_owned(),
        is_on,
        problem,
        tools: tools.collect(),
        hosts,
        credentials,
    }
}

fn needs_review(why: &LeftOut) -> bool {
    match why {
        LeftOut::NotApproved | LeftOut::Changed(_) | LeftOut::NoToolApproved => true,
        LeftOut::Hosted | LeftOut::NoTools | LeftOut::Credential(_) => false,
    }
}
