//! Which MCP servers a session may use: those the policy names for its project and the user
//! approved as they are now.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::sync::Arc;

use halter_core::added_tool::{AddedTool, RunTool, ToolRunner};
use halter_core::clock::SystemClock;
use halter_core::event::CalledServer;
use halter_core::extensions::{Extensions, OfferedServer, OfferedTool};
use halter_core::grant::SHORTEST_MASKED;
use halter_core::manifest::Manifest;
use halter_core::pins::{ApprovedServer, Pin, PinChange, Pins};
use halter_core::policy::{
    LocalServer, Policy, ServerPlace, ServerSettings, ServerWorkspace, offered_tool_name,
};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::tool::ToolSpec;
use halter_core::tool_word::ToolWord;
use halter_mcp::{HostedServerError, ServerLife, StartServer};

use crate::credentials::Credentials;
use crate::exit::Outcome;
use crate::github_grant::{GitHubServer, NoSignIn};
use crate::halter_home::pins_path;
use crate::hosted_servers::hosted_server;
use crate::sandboxed_server::SandboxedServer;

/// The most tools of servers one session offers. Models choose worse among more.
const MOST_TOOLS: usize = 20;

/// The most bytes that one tool's name, description and input may take in each request.
pub(crate) const MOST_TOOL_BYTES: usize = 4 * 1024;

/// The most bytes that the tools of all servers may take together.
pub(crate) const MOST_BYTES: usize = 16 * 1024;

/// The servers of one session.
#[derive(Debug, Default)]
pub(crate) struct Servers {
    /// What line 0 says of each.
    pub(crate) offered: Vec<OfferedServer>,
    /// Their tools, for the session to call.
    pub(crate) tools: Vec<AddedTool>,
    /// A sentence for the user about each server or tool that is left out.
    pub(crate) notices: Vec<String>,
}

/// Why a server of the project is not used.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LeftOut {
    /// The user has not said yes to it.
    NotApproved,
    /// Its settings are not those the user said yes to.
    Changed(PinChange),
    /// Its address can't be used.
    Address(HostedServerError),
    /// The GitHub sign-in can't be used.
    GitHub(NoSignIn),
    /// The policy lists none of its tools.
    NoTools,
    /// The user has not said yes to any tool that the policy lists.
    NoToolApproved,
    /// One of its credentials can't be given to it.
    Credential(CredentialProblem),
}

/// Why a variable can't serve as a server's credential.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CredentialProblem {
    /// It is not set, or empty.
    NotSet(String),
    /// It is not set, and the store can't be read.
    NotRead {
        /// Its name.
        name: String,
        /// Why the store can't be read.
        problem: String,
    },
    /// Its value holds a line break, which hiding it in what the server answers could miss.
    LineBreak(String),
    /// Its value holds a character that no request can carry.
    NotSendable(String),
    /// Its value starts or ends with a space.
    OuterSpace(String),
}

impl fmt::Display for CredentialProblem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialProblem::NotSet(name) => write!(formatter, "{name} is not set or empty"),
            CredentialProblem::NotRead { name, problem } => {
                write!(formatter, "{name} is not set or empty, and {problem}")
            }
            CredentialProblem::LineBreak(name) => write!(
                formatter,
                "the value of {name} holds a line break, so it cannot be masked in output"
            ),
            CredentialProblem::NotSendable(name) => write!(
                formatter,
                "the value of {name} holds a character that can't be sent in a request"
            ),
            CredentialProblem::OuterSpace(name) => {
                write!(formatter, "the value of {name} starts or ends with a space")
            }
        }
    }
}

/// The servers of the project that can be used now, and why each other one can't.
type Found = (Servers, Vec<(String, LeftOut)>);

/// The servers a new session in `sandbox` gets, which are none without a sandbox of Halter's.
///
/// Fails when a credential of an approved server is not set or cannot be masked, and when the
/// tools would take too much of every request.
pub(crate) fn servers_for_a_new_session(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
) -> Result<Servers, Outcome> {
    let Some(sandbox) = sandbox else {
        return Ok(Servers::default());
    };
    let (mut servers, others) = match servers(policy, sandbox, credentials) {
        Ok(found) => found,
        Err(problem) => return Ok(none_used(&problem)),
    };
    for (server, why) in &others {
        if let LeftOut::Credential(problem) = why {
            return Err(Outcome::CannotRun(format!(
                "the MCP server {server} cannot get its credential: {problem}; set it to \
                 the credential on one line, or take {server} out of the project's mcp list in \
                 the policy"
            )));
        }
        servers.notices.push(left_out(server, why));
    }
    let specs = servers.tools.iter().map(|tool| &tool.spec);
    check_sizes(&sizes(specs)).map_err(Outcome::CannotRun)?;
    let unmasked = unmasked(policy, &servers.offered, credentials);
    servers.notices.extend(unmasked);
    Ok(servers)
}

/// The servers that a session which started with those in `line_0` can still use: the ones that
/// are approved now with the same content. The model keeps reading line 0's list, so a server
/// that changed since can't answer for its old self.
pub(crate) fn servers_for_a_resume(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    line_0: &Manifest,
) -> Servers {
    let at_start = line_0
        .extensions
        .as_ref()
        .map_or(&[][..], |extensions| &extensions.servers);
    let (Some(sandbox), false) = (sandbox, at_start.is_empty()) else {
        return Servers::default();
    };
    match servers(policy, sandbox, credentials) {
        Ok((now, others)) => {
            let mut servers = as_at_start(at_start, now, &others);
            let unmasked = unmasked(policy, &servers.offered, credentials);
            servers.notices.extend(unmasked);
            servers
        }
        Err(problem) => none_used(&problem),
    }
}

/// The server `name` with its tools, for a session that is as `manifest` says and gets `others`
/// too. It is none when the session had that server before, since it gets that back by itself.
///
/// Fails with the reason when the server can't be used, or when its tools with those that the
/// session has would take too much of every request.
pub(crate) fn servers_to_add(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    name: &str,
    manifest: &Manifest,
    others: &[AddedTool],
) -> Result<Servers, String> {
    let sandbox = sandbox.ok_or("the session runs without Halter's sandbox")?;
    let found = servers(policy, sandbox, credentials)?;
    let mut servers = not_there_yet(name, found, manifest, others)?;
    servers.notices = unmasked(policy, &servers.offered, credentials);
    Ok(servers)
}

/// The server `name` of those that were `found`, for a session that is as `manifest` says and gets
/// `others` too, or none when the session had it before.
fn not_there_yet(
    name: &str,
    found: Found,
    manifest: &Manifest,
    others: &[AddedTool],
) -> Result<Servers, String> {
    let extensions = manifest.extensions.iter();
    let mut had = extensions.flat_map(|extensions| &extensions.servers);
    if let Some(server) = had.find(|server| server.name == name) {
        return comes_back(server, found).map(|()| Servers::default());
    }
    let servers = only_server(name, found)?;
    let others = others.iter().filter(|tool| tool.server.is_some());
    let more = others.chain(&servers.tools).map(|tool| &tool.spec);
    check_sizes(&sizes(tools_of_servers(manifest).chain(more)))?;
    Ok(servers)
}

/// Checks that a session which had `server` can use it again, with those that were `found` now, and
/// says why where it can't.
fn comes_back(server: &OfferedServer, found: Found) -> Result<(), String> {
    let (now, others) = found;
    let back = as_at_start(std::slice::from_ref(server), now, &others);
    if back.offered.is_empty() {
        return Err(back.notices.join(" "));
    }
    Ok(())
}

/// The server `name` of those that were `found`, or why it can't be used.
fn only_server(name: &str, found: Found) -> Result<Servers, String> {
    let (mut servers, left_out) = found;
    if let Some((_, why)) = left_out.iter().find(|(other, _)| other == name) {
        return Err(reason(name, why));
    }
    servers.offered.retain(|server| server.name == name);
    servers.tools.retain(|tool| {
        let server = tool.server.as_ref();
        server.is_some_and(|server| server.name == name)
    });
    if servers.offered.is_empty() {
        return Err(format!("{name} is not on in this project"));
    }
    Ok(servers)
}

/// What the model is told of each tool of an MCP server in a session that is as `manifest` says.
fn tools_of_servers(manifest: &Manifest) -> impl Iterator<Item = &ToolSpec> {
    let of_servers: Vec<&str> = manifest
        .extensions
        .iter()
        .flat_map(|extensions| &extensions.servers)
        .flat_map(|server| &server.tools)
        .map(|tool| tool.name.as_str())
        .collect();
    let specs = manifest.tools.iter();
    specs.filter(move |spec| of_servers.contains(&spec.name.as_str()))
}

/// Of the servers and tools that can be used `now`, those the session has had `at_start`, with a
/// sentence for the user about each one that it had and can't use any more. `others` says why a
/// server can't be used at all.
fn as_at_start(
    at_start: &[OfferedServer],
    mut now: Servers,
    others: &[(String, LeftOut)],
) -> Servers {
    let mut notices = Vec::new();
    let mut kept = Vec::new();
    for server in at_start {
        let name = &server.name;
        let same_name = now.offered.iter().find(|offered| offered.name == *name);
        let why = others.iter().find(|(other, _)| other == name);
        match (same_name, why) {
            (Some(offered), _) if offered.pin_sha256 == server.pin_sha256 => {
                for tool in &server.tools {
                    if offered
                        .tools
                        .iter()
                        .any(|offered| offered.name == tool.name)
                    {
                        kept.push(tool.name.as_str());
                    } else {
                        notices.push(format!(
                            "The tool {} of the MCP server {name} is off: the policy switches \
                             it off or does not list it any more.",
                            tool.tool
                        ));
                    }
                }
            }
            (Some(_), _) => notices.push(format!(
                "The MCP server {name} is off in this session: you approved a change to it since \
                 the session started. A new session can use it."
            )),
            (None, Some((_, why))) => notices.push(left_out(name, why)),
            (None, None) => notices.push(format!(
                "The MCP server {name} is off: the policy does not give this project any of its \
                 tools any more."
            )),
        }
    }
    now.tools
        .retain(|tool| kept.contains(&tool.spec.name.as_str()));
    now.offered.retain(|server| {
        let mut tools = server.tools.iter();
        tools.any(|tool| kept.contains(&tool.name.as_str()))
    });
    now.notices = notices;
    now
}

/// A sentence for each credential of the servers `used` that is too short to look for in what
/// they answer.
fn unmasked(policy: &Policy, used: &[OfferedServer], credentials: &Credentials) -> Vec<String> {
    let mut notices = Vec::new();
    for server in used {
        let settings = policy.extensions.servers.get(&server.name);
        let place = settings.map(|settings| &settings.place);
        for name in place
            .into_iter()
            .flat_map(|place| short_credentials(place, credentials))
        {
            notices.push(format!(
                "The value of {name}, which the MCP server {} gets, is shorter than \
                 {SHORTEST_MASKED} characters, so it is not masked in output.",
                server.name
            ));
        }
    }
    notices
}

/// The credentials of a server whose values are too short to look for in what it says.
pub(crate) fn short_credentials<'a>(
    server: &'a ServerPlace,
    credentials: &Credentials,
) -> impl Iterator<Item = &'a String> {
    let is_short = move |name: &&String| {
        let value = credentials.value(name).ok().flatten();
        value.is_some_and(|value| value.len() < SHORTEST_MASKED)
    };
    server.credentials().iter().filter(is_short)
}

/// No servers, because what the user approved can't be read, for this reason.
fn none_used(problem: &str) -> Servers {
    Servers {
        notices: vec![format!("No MCP server is used: {problem}.")],
        ..Servers::default()
    }
}

/// What line 0 says of a session that also has the servers `offered`.
pub(crate) fn with_servers(
    extensions: Option<Extensions>,
    offered: Vec<OfferedServer>,
) -> Option<Extensions> {
    if offered.is_empty() {
        return extensions;
    }
    Some(Extensions {
        servers: offered,
        ..extensions.unwrap_or_default()
    })
}

/// Looks up each server that the policy gives the project among those the user approved. Fails
/// with the reason when what the user approved can't be read.
fn servers(
    policy: &Policy,
    sandbox: &SessionSandbox,
    credentials: &Credentials,
) -> Result<Found, String> {
    let mut servers = Servers::default();
    let mut others = Vec::new();
    let extensions = &policy.extensions;
    if extensions.project_servers.is_empty() {
        return Ok((servers, others));
    }
    let pins = Pins::read(&pins_path()?).map_err(|error| error.to_string())?;
    let shared_policy = Arc::new(policy.clone());
    for name in &extensions.project_servers {
        let settings = extensions.servers.get(name);
        // One whose tools are all switched off needs neither a yes nor a credential.
        let Some(settings) = settings.filter(|settings| !is_switched_off(settings)) else {
            continue;
        };
        let used = usable(settings, pins.servers.get(name)).and_then(|approved| {
            let starter: Box<dyn StartServer> = match &settings.place {
                ServerPlace::Local(local) => Box::new(SandboxedServer {
                    name: name.clone(),
                    settings: with_credentials(local, credentials)?.clone(),
                    approved: approved.pin.clone(),
                    policy: Arc::clone(&shared_policy),
                    sandbox: sandbox.clone(),
                    credentials: credentials.clone(),
                }),
                ServerPlace::Hosted { url, token } => Box::new(hosted_server(
                    url.as_str(),
                    token.as_deref(),
                    policy,
                    credentials,
                )?),
                ServerPlace::GitHub { connection } => Box::new(GitHubServer::new(
                    connection,
                    policy,
                    credentials,
                    SystemClock,
                )?),
            };
            Ok((approved, starter))
        });
        match used {
            Ok((approved, starter)) => servers.add(name, settings, approved, starter),
            Err(why) => others.push((name.clone(), why)),
        }
    }
    Ok((servers, others))
}

/// Whether the policy lists tools of a server and switches off each of them.
pub(crate) fn is_switched_off(settings: &ServerSettings) -> bool {
    !settings.tools.is_empty() && switched_on(settings).next().is_none()
}

/// The tools of a server that the policy lists and does not switch off.
pub(crate) fn switched_on(settings: &ServerSettings) -> impl Iterator<Item = (&String, &ToolWord)> {
    let tools = settings.tools.iter();
    tools.filter(|(_, word)| **word != ToolWord::Off)
}

/// The yes to a server with these settings, or why it can't be used. Neither its files nor its
/// credentials are looked at.
pub(crate) fn usable<'a>(
    settings: &ServerSettings,
    approved: Option<&'a ApprovedServer>,
) -> Result<&'a ApprovedServer, LeftOut> {
    let approved = approved.ok_or(LeftOut::NotApproved)?;
    let now = Pin {
        settings: settings.pinned(),
        ..approved.pin.clone()
    };
    if let Some(change) = now.changes_since(&approved.pin).into_iter().next() {
        return Err(LeftOut::Changed(change));
    }
    if settings.tools.is_empty() {
        return Err(LeftOut::NoTools);
    }
    if !switched_on(settings).any(|(tool, _)| approved.pin.tools.contains_key(tool)) {
        return Err(LeftOut::NoToolApproved);
    }
    Ok(approved)
}

/// The server, once each of its `credentials` is known to be one that it can be given.
pub(crate) fn with_credentials<'a>(
    local: &'a LocalServer,
    credentials: &Credentials,
) -> Result<&'a LocalServer, LeftOut> {
    for name in &local.credentials {
        usable_credential(name, credentials).map_err(LeftOut::Credential)?;
    }
    Ok(local)
}

/// The value of the one of the `credentials` with this `name`, once it is known to be one that a
/// server can be given.
pub(crate) fn usable_credential(
    name: &str,
    credentials: &Credentials,
) -> Result<OsString, CredentialProblem> {
    let value = credentials.value(name);
    let value = value.map_err(|problem| CredentialProblem::NotRead {
        name: name.to_owned(),
        problem,
    })?;
    let value = value.unwrap_or_default();
    credential_problem(name, &value).map_or(Ok(value), Err)
}

/// What is wrong with `value` as the credential in the variable `name`.
fn credential_problem(name: &str, value: &OsStr) -> Option<CredentialProblem> {
    let bytes = value.as_encoded_bytes();
    if bytes.is_empty() {
        Some(CredentialProblem::NotSet(name.to_owned()))
    } else if bytes.iter().any(|byte| b"\n\r".contains(byte)) {
        Some(CredentialProblem::LineBreak(name.to_owned()))
    } else {
        None
    }
}

fn left_out(server: &str, why: &LeftOut) -> String {
    format!("The MCP server {server} is off: {}", reason(server, why))
}

/// Why `server` is left out, in words that follow a colon.
pub(crate) fn reason(server: &str, why: &LeftOut) -> String {
    let review = format!("Look at it with `halter mcp review {server}`.");
    match why {
        LeftOut::NotApproved => {
            format!("you have not approved it. {review}")
        }
        LeftOut::Changed(change) => {
            format!("{change} since you approved it. {review}")
        }
        LeftOut::Address(problem) => {
            format!("{problem}.")
        }
        LeftOut::NoTools => format!(
            "the policy file lists none of its tools. Add the ones you want to its tools there. \
             `halter mcp review {server}` shows what it has."
        ),
        LeftOut::NoToolApproved => {
            format!("you have not approved any of the tools that the policy lists. {review}")
        }
        LeftOut::Credential(problem) => {
            format!("{problem}.")
        }
        LeftOut::GitHub(why) => why.to_string(),
    }
}

impl Servers {
    /// Adds the server `name` with each of its tools that the policy lists, does not switch off and
    /// the user approved, which is one at least.
    fn add(
        &mut self,
        name: &str,
        settings: &ServerSettings,
        approved: &ApprovedServer,
        starter: Box<dyn StartServer>,
    ) {
        let (listed, unseen): (Vec<_>, Vec<_>) =
            switched_on(settings).partition(|(tool, _)| approved.pin.tools.contains_key(*tool));
        for (tool, _) in unseen {
            self.notices.push(format!(
                "The tool {tool} of the MCP server {name} is off: you have not approved it. Look \
                 at it with `halter mcp review {name}`."
            ));
        }
        let pinned = |tool: &String| (tool.clone(), approved.pin.tools[tool].clone());
        let life: Arc<dyn RunTool> = Arc::new(ServerLife::new(
            name.to_owned(),
            listed.iter().map(|(tool, _)| pinned(tool)).collect(),
            Some(approved.opening),
            starter,
            SystemClock,
        ));
        let writes_workspace = matches!(
            &settings.place,
            ServerPlace::Local(local) if local.workspace == ServerWorkspace::Write
        );
        let host = match &settings.place {
            ServerPlace::Local(_) => None,
            ServerPlace::Hosted { url, .. } => url.host_str().map(str::to_owned),
            ServerPlace::GitHub { .. } => Some("api.githubcopilot.com".to_owned()),
        };
        let mut offered = Vec::new();
        for (tool, word) in listed {
            let (tool, pinned) = pinned(tool);
            let full_name = offered_tool_name(name, &tool);
            offered.push(OfferedTool {
                name: full_name.clone(),
                tool: tool.clone(),
                word: *word,
            });
            let mut input_schema = pinned.input_schema;
            // The start of every request has to be the same bytes.
            input_schema.sort_all_objects();
            self.tools.push(AddedTool {
                spec: ToolSpec {
                    name: full_name,
                    description: pinned.description,
                    input_schema,
                },
                server: Some(CalledServer {
                    name: name.to_owned(),
                    tool,
                    host: host.clone(),
                }),
                own: None,
                word: *word,
                writes_workspace,
                limit: settings.time_limit,
                runner: ToolRunner::Tool(Arc::clone(&life)),
            });
        }
        self.offered.push(OfferedServer {
            name: name.to_owned(),
            pin_sha256: approved.pin.sha256(),
            tools: offered,
        });
    }
}

/// The bytes a tool takes in each request, without the few its provider's format adds.
pub(crate) fn size(name: &str, description: &str, input_schema: &serde_json::Value) -> usize {
    name.len() + description.len() + input_schema.to_string().len()
}

/// The size of each tool, with the name the model calls it by.
fn sizes<'a>(tools: impl IntoIterator<Item = &'a ToolSpec>) -> Vec<(&'a str, usize)> {
    let of = |spec: &ToolSpec| size(&spec.name, &spec.description, &spec.input_schema);
    let tools = tools.into_iter();
    tools.map(|spec| (spec.name.as_str(), of(spec))).collect()
}

/// Fails with the sizes when the tools take more of every request than the limits allow.
pub(crate) fn check_sizes(sizes: &[(&str, usize)]) -> Result<(), String> {
    if sizes.len() > MOST_TOOLS {
        return Err(format!(
            "the MCP servers of this project offer {} tools and a session takes {MOST_TOOLS}: \
             list fewer under tools in the policy",
            sizes.len()
        ));
    }
    let all: usize = sizes.iter().map(|(_, size)| size).sum();
    if all <= MOST_BYTES && sizes.iter().all(|(_, size)| *size <= MOST_TOOL_BYTES) {
        return Ok(());
    }
    let listed: Vec<_> = sizes
        .iter()
        .map(|(name, size)| format!("{name} {size}"))
        .collect();
    Err(format!(
        "the tools of the MCP servers take too much of every request: {all} bytes, and {MOST_BYTES} \
         fit, with at most {MOST_TOOL_BYTES} for one ({}); list fewer under tools in the policy",
        listed.join(", ")
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::credentials::tests::{NEVER_SET, with_stored};
    use crate::hosted_servers::key_in;
    use crate::ui::sample::session_started;
    use halter_core::event::Entry;
    use halter_core::pins::{Opening, PinnedTool};
    use halter_core::session::Event;
    use halter_mcp::StartingServer;
    use serde_json::json;
    use std::time::Duration;

    /// Stands in for a server that no test here starts.
    #[derive(Debug)]
    struct NeverStarted;

    impl StartServer for NeverStarted {
        fn start(&self) -> StartingServer<'_> {
            Box::pin(std::future::pending())
        }
    }

    pub(crate) fn settings(workspace: ServerWorkspace, credentials: &[&str]) -> ServerSettings {
        ServerSettings {
            place: ServerPlace::Local(LocalServer {
                command: vec!["/opt/serve".to_owned()],
                credentials: credentials.iter().map(|&name| name.to_owned()).collect(),
                hosts: Vec::new(),
                workspace,
                read: Vec::new(),
            }),
            tools: [("read_it", ToolWord::Read), ("change_it", ToolWord::Ask)]
                .map(|(name, word)| (name.to_owned(), word))
                .into(),
            time_limit: Duration::from_secs(90),
        }
    }

    /// A yes to `settings` with both of its tools.
    pub(crate) fn approved(settings: &ServerSettings) -> ApprovedServer {
        let tool = |name: &String| {
            let tool = PinnedTool {
                description: format!("Does {name}."),
                input_schema: json!({ "type": "object", "additionalProperties": false }),
            };
            (name.clone(), tool)
        };
        ApprovedServer {
            approved_at: jiff::Timestamp::UNIX_EPOCH,
            opening: Opening::Initialize,
            pin: Pin {
                settings: settings.pinned(),
                tools: settings.tools.keys().map(tool).collect(),
                ..Pin::default()
            },
        }
    }

    #[test]
    fn a_tool_has_the_word_the_time_and_the_reach_that_the_policy_gives_its_server() {
        for (workspace, writes) in [
            (ServerWorkspace::None, false),
            (ServerWorkspace::Read, false),
            (ServerWorkspace::Write, true),
        ] {
            let settings = settings(workspace, &[]);
            let approved = approved(&settings);
            let mut servers = Servers::default();
            servers.add("tracker", &settings, &approved, Box::new(NeverStarted));
            let tools: Vec<_> = servers
                .tools
                .iter()
                .map(|tool| (tool.spec.name.as_str(), tool.word, tool.writes_workspace))
                .collect();
            let expected = [
                ("tracker__change_it", ToolWord::Ask, writes),
                ("tracker__read_it", ToolWord::Read, writes),
            ];
            assert_eq!(tools, expected);
            assert_eq!(servers.tools[0].limit, Duration::from_secs(90));
            // The keys are in the same order in every request, whatever order the server has.
            assert_eq!(
                servers.tools[0].spec.input_schema.to_string(),
                r#"{"additionalProperties":false,"type":"object"}"#
            );
            assert_eq!(servers.offered[0].pin_sha256, approved.pin.sha256());
            assert_eq!(servers.notices, [""; 0]);
        }
    }

    #[test]
    fn a_tool_that_is_switched_off_is_not_offered_and_nothing_is_said_of_it() {
        let mut settings = settings(ServerWorkspace::None, &[]);
        let approved = approved(&settings);
        settings.tools.insert("change_it".to_owned(), ToolWord::Off);
        let mut servers = Servers::default();
        servers.add("tracker", &settings, &approved, Box::new(NeverStarted));
        let tools: Vec<_> = servers.tools.iter().map(|tool| &tool.spec.name).collect();
        assert_eq!(tools, ["tracker__read_it"]);
        assert_eq!(servers.notices, [""; 0]);

        assert!(!is_switched_off(&settings));
        settings.tools.insert("read_it".to_owned(), ToolWord::Off);
        assert!(is_switched_off(&settings));
        settings.tools.clear();
        assert!(!is_switched_off(&settings));
    }

    #[test]
    fn a_server_with_no_tool_to_offer_says_what_is_missing() {
        let mut settings = settings(ServerWorkspace::None, &[]);
        let mut approved = approved(&settings);
        approved.pin.tools.clear();
        assert_eq!(
            usable(&settings, Some(&approved)).unwrap_err(),
            LeftOut::NoToolApproved
        );
        settings.tools.clear();
        let why = usable(&settings, Some(&approved)).unwrap_err();
        assert_eq!(why, LeftOut::NoTools);
        assert!(left_out("tracker", &why).contains("lists none of its tools"));
    }

    #[test]
    fn a_server_is_usable_only_as_it_was_approved() {
        let with = |credentials: &[&str]| settings(ServerWorkspace::None, credentials);
        let plain = with(&[]);
        let yes = approved(&plain);
        assert!(usable(&plain, Some(&yes)).is_ok());
        assert_eq!(usable(&plain, None).unwrap_err(), LeftOut::NotApproved);
        let more = with(&["PATH"]);
        assert!(matches!(
            usable(&more, Some(&yes)),
            Err(LeftOut::Changed(change)) if change.name == "credentials"
        ));
        let hosted = ServerSettings {
            place: ServerPlace::Hosted {
                url: "https://tracker.example/mcp".parse().unwrap(),
                token: None,
            },
            ..plain
        };
        assert!(usable(&hosted, Some(&approved(&hosted))).is_ok());
        assert!(matches!(
            usable(&hosted, Some(&yes)),
            Err(LeftOut::Changed(_))
        ));
    }

    #[test]
    fn a_stored_credential_serves_as_one_that_is_set() {
        let ServerPlace::Local(local) = settings(ServerWorkspace::None, &[NEVER_SET]).place else {
            panic!("the server runs here");
        };
        let short = |credentials: &Credentials| {
            short_credentials(&ServerPlace::Local(local.clone()), credentials).count()
        };
        with_stored(
            "server-credential",
            "made-up-credential",
            |credentials, _| {
                assert_eq!(with_credentials(&local, credentials), Ok(&local));
                assert_eq!(short(credentials), 0);
                let key = Ok("made-up-credential".to_owned());
                assert_eq!(key_in(NEVER_SET, credentials), key);
            },
        );
        for (value, how_many) in [("7 bytes", 1), ("of eight", 0)] {
            with_stored("short-credential", value, |credentials, _| {
                assert_eq!(short(credentials), how_many);
            });
        }
        assert_eq!(short(&Credentials::default()), 0);
    }

    #[test]
    fn a_store_that_can_not_be_read_is_why_a_credential_is_missing() {
        with_stored(
            "unreadable-store",
            "made-up-credential",
            |credentials, _| {
                let home = std::env::temp_dir();
                let home = home.join(format!("halter-unreadable-store-{}", std::process::id()));
                std::fs::write(home.join("keys.json"), "not a store").unwrap();
                let why = usable_credential(NEVER_SET, credentials).unwrap_err();
                let why = why.to_string();
                assert!(why.contains("is not set or empty, and"), "{why}");
                assert!(why.contains("are damaged"), "{why}");
                assert!(usable_credential("PATH", credentials).is_ok());
            },
        );
    }

    #[test]
    fn a_server_waits_for_each_of_its_credentials() {
        let with = |names: &[&str]| {
            let settings = settings(ServerWorkspace::None, names);
            let ServerPlace::Local(local) = settings.place else {
                panic!("the server runs here");
            };
            with_credentials(&local, &Credentials::default()).map(|local| local.credentials.len())
        };
        // Every test run has this one.
        assert_eq!(with(&["PATH"]), Ok(1));
        let missing = CredentialProblem::NotSet("HALTER_TEST_NOT_SET".to_owned());
        assert_eq!(
            with(&["PATH", "HALTER_TEST_NOT_SET"]),
            Err(LeftOut::Credential(missing))
        );
    }

    #[test]
    fn a_credential_that_is_empty_or_holds_a_line_break_is_no_use() {
        let problem = |value: &str| {
            let problem = credential_problem("TRACKER_TOKEN", OsStr::new(value));
            problem.map(|problem| problem.to_string())
        };
        assert_eq!(problem("made-up-token"), None);
        assert_eq!(
            problem("").as_deref(),
            Some("TRACKER_TOKEN is not set or empty")
        );
        for broken in ["made-up\ntoken", "made-up-token\r"] {
            let problem = problem(broken).unwrap();
            assert!(problem.contains("holds a line break"), "{problem}");
            assert!(!problem.contains("made-up"), "{problem}");
        }
    }

    /// The servers of a project whose one server, `tracker`, was approved with its settings.
    fn tracker(settings: &ServerSettings) -> Servers {
        let mut servers = Servers::default();
        servers.add(
            "tracker",
            settings,
            &approved(settings),
            Box::new(NeverStarted),
        );
        servers
    }

    #[test]
    fn a_resumed_session_keeps_what_it_had_and_says_why_the_rest_is_off() {
        let as_started = settings(ServerWorkspace::None, &[]);
        let at_start = tracker(&as_started).offered;
        let resumed = |now: Servers, others: &[(String, LeftOut)]| {
            let servers = as_at_start(&at_start, now, others);
            let tools = servers.tools.iter().map(|tool| tool.spec.name.clone());
            (tools.collect::<Vec<_>>(), servers.notices)
        };

        let (tools, notices) = resumed(tracker(&as_started), &[]);
        assert_eq!(tools, ["tracker__change_it", "tracker__read_it"]);
        assert_eq!(notices, [""; 0]);

        let mut other_pin = tracker(&as_started);
        other_pin.offered[0].pin_sha256 = "f".repeat(64);
        let (tools, notices) = resumed(other_pin, &[]);
        assert_eq!(tools, [""; 0]);
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0].contains("A new session can use it"),
            "{notices:?}"
        );

        let mut one_tool = tracker(&as_started);
        one_tool.offered[0].tools.remove(0);
        one_tool.tools.remove(0);
        let (tools, notices) = resumed(one_tool, &[]);
        assert_eq!(tools, ["tracker__read_it"]);
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0].starts_with("The tool change_it of"),
            "{notices:?}"
        );

        let unset = CredentialProblem::NotSet("TRACKER_TOKEN".to_owned());
        for (others, why) in [
            (
                vec![("tracker".to_owned(), LeftOut::Credential(unset))],
                "TRACKER_TOKEN is not set",
            ),
            (
                vec![("tracker".to_owned(), LeftOut::NotApproved)],
                "you have not approved it",
            ),
            (Vec::new(), "does not give this project any of its tools"),
        ] {
            let (tools, notices) = resumed(Servers::default(), &others);
            assert_eq!(tools, [""; 0]);
            assert_eq!(notices.len(), 1);
            assert!(notices[0].contains(why), "{notices:?}");
        }
    }

    #[test]
    fn a_resumed_session_gets_no_tool_that_it_did_not_start_with() {
        let settings = settings(ServerWorkspace::None, &[]);
        let mut at_start = tracker(&settings).offered;
        at_start[0].tools.remove(0);
        let mut now = tracker(&settings);
        now.offered.push(OfferedServer {
            name: "wiki".to_owned(),
            ..now.offered[0].clone()
        });
        now.offered[1].tools[0].name = "wiki__find".to_owned();
        let mut other = now.tools[0].clone();
        other.spec.name = "wiki__find".to_owned();
        now.tools.push(other);

        let servers = as_at_start(&at_start, now, &[]);
        let tools: Vec<_> = servers.tools.iter().map(|tool| &tool.spec.name).collect();
        assert_eq!(tools, ["tracker__read_it"]);
        assert_eq!(servers.notices, [""; 0]);
    }

    #[test]
    fn a_server_that_changed_since_the_session_had_it_does_not_come_back() {
        let settings = settings(ServerWorkspace::None, &[]);
        let had = tracker(&settings).offered.remove(0);
        assert_eq!(comes_back(&had, (tracker(&settings), Vec::new())), Ok(()));

        let mut changed = tracker(&settings);
        changed.offered[0].pin_sha256 = "f".repeat(64);
        let why = comes_back(&had, (changed, Vec::new())).unwrap_err();
        assert!(why.contains("you approved a change to it"), "{why}");
    }

    #[test]
    fn a_server_is_added_with_its_own_tools_or_says_why_it_cannot_be() {
        let settings = settings(ServerWorkspace::None, &[]);
        let found = |left_out: Vec<(String, LeftOut)>| {
            let mut servers = tracker(&settings);
            servers.add(
                "wiki",
                &settings,
                &approved(&settings),
                Box::new(NeverStarted),
            );
            (servers, left_out)
        };

        let wiki = only_server("wiki", found(Vec::new())).unwrap();
        assert_eq!(wiki.offered.len(), 1);
        let tools: Vec<_> = wiki.tools.iter().map(|tool| &tool.spec.name).collect();
        assert_eq!(tools, ["wiki__change_it", "wiki__read_it"]);
        let why = only_server("docs", found(Vec::new())).unwrap_err();
        assert_eq!(why, "docs is not on in this project");
        let left_out = vec![("docs".to_owned(), LeftOut::NotApproved)];
        let why = only_server("docs", found(left_out)).unwrap_err();
        assert!(why.starts_with("you have not approved it."), "{why}");
    }

    #[test]
    fn a_session_is_given_only_a_server_that_it_never_had() {
        let settings = settings(ServerWorkspace::None, &[]);
        let Event::Recorded(line) = session_started() else {
            panic!("it is a line of the record");
        };
        let Entry::SessionStarted(mut manifest) = line.entry else {
            panic!("it is the first line");
        };
        manifest.extensions = Some(Extensions {
            servers: tracker(&settings).offered,
            ..Extensions::default()
        });
        let given = |name: &str| {
            let mut servers = tracker(&settings);
            servers.add(
                "wiki",
                &settings,
                &approved(&settings),
                Box::new(NeverStarted),
            );
            not_there_yet(name, (servers, Vec::new()), &manifest, &[]).unwrap()
        };

        assert_eq!(given("wiki").tools.len(), 2);
        // It has this one's tools from its start.
        assert!(given("tracker").tools.is_empty());
    }

    #[test]
    fn only_the_tools_of_servers_count_towards_what_servers_may_take() {
        let Event::Recorded(line) = session_started() else {
            panic!("it is a line of the record");
        };
        let Entry::SessionStarted(mut manifest) = line.entry else {
            panic!("it is the first line");
        };
        let own = manifest.tools.len();
        assert_eq!(tools_of_servers(&manifest).count(), 0);
        let tracker = tracker(&settings(ServerWorkspace::None, &[]));
        let specs = tracker.tools.iter().map(|tool| tool.spec.clone());
        manifest.tools.extend(specs);
        manifest.extensions = Some(Extensions {
            servers: tracker.offered,
            ..Extensions::default()
        });

        let counted: Vec<_> = tools_of_servers(&manifest).collect();

        assert_eq!(counted, manifest.tools[own..].iter().collect::<Vec<_>>());
    }

    /// Tools that take `sizes` bytes of each request.
    fn tools_of(sizes: &[usize]) -> Vec<ToolSpec> {
        let settings = settings(ServerWorkspace::None, &[]);
        let approved = approved(&settings);
        let mut servers = Servers::default();
        servers.add("tracker", &settings, &approved, Box::new(NeverStarted));
        let tool = |size: &usize| {
            let mut tool = servers.tools[0].spec.clone();
            let more = size - super::sizes([&tool])[0].1;
            tool.description.push_str(&"x".repeat(more));
            tool
        };
        sizes.iter().map(tool).collect()
    }

    #[test]
    fn tools_past_a_limit_stop_the_start_with_their_sizes() {
        assert_eq!(check_sizes(&sizes(&tools_of(&[200; MOST_TOOLS]))), Ok(()));
        assert_eq!(
            check_sizes(&sizes(&tools_of(&[MOST_TOOL_BYTES; 4]))),
            Ok(())
        );
        let too_many = check_sizes(&sizes(&tools_of(&[200; MOST_TOOLS + 1]))).unwrap_err();
        assert!(too_many.contains("offer 21 tools"), "{too_many}");
        let one = check_sizes(&sizes(&tools_of(&[200, MOST_TOOL_BYTES + 1]))).unwrap_err();
        assert!(one.contains("tracker__change_it 4097"), "{one}");
        let all = check_sizes(&sizes(&tools_of(&[MOST_BYTES / 5 + 1; 5]))).unwrap_err();
        assert!(all.contains("16385 bytes"), "{all}");
    }
}
