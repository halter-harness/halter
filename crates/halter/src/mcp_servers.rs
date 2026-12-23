//! Which MCP servers a session may use: those the policy names for its project and the user
//! approved as they are now.

use std::sync::Arc;

use halter_core::added_tool::{AddedTool, RunTool};
use halter_core::clock::SystemClock;
use halter_core::event::CalledServer;
use halter_core::extensions::{Extensions, OfferedServer, OfferedTool};
use halter_core::manifest::Manifest;
use halter_core::pins::{ApprovedServer, Pin, PinChange, Pins};
use halter_core::policy::{
    LocalServer, Policy, ServerPlace, ServerSettings, ServerWorkspace, offered_tool_name,
};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::tool::ToolSpec;
use halter_mcp::{ServerLife, StartServer};

use crate::exit::Outcome;
use crate::halter_home::pins_path;
use crate::sandboxed_server::SandboxedServer;

/// The most tools of servers one session offers. Models choose worse among more.
const MOST_TOOLS: usize = 20;

/// The most bytes that one tool's name, description and input may take in each request.
const MOST_TOOL_BYTES: usize = 4 * 1024;

/// The most bytes that the tools of all servers may take together.
const MOST_BYTES: usize = 16 * 1024;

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
enum LeftOut {
    /// The user has not said yes to it.
    NotApproved,
    /// Its settings are not those the user said yes to.
    Changed(PinChange),
    /// It runs on another machine.
    Hosted,
    /// The variable that holds a credential of its is not set.
    NoCredential(String),
}

/// The servers a new session in `sandbox` gets, which are none without a sandbox of Halter's.
///
/// Fails when a credential of an approved server is not set, and when the tools would take too
/// much of every request.
pub(crate) fn servers_for_a_new_session(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
) -> Result<Servers, Outcome> {
    let Some(sandbox) = sandbox else {
        return Ok(Servers::default());
    };
    let (servers, without_credential) = servers(policy, sandbox);
    if let Some((server, variable)) = without_credential.first() {
        return Err(Outcome::CannotRun(format!(
            "the MCP server {server} needs the credential {variable}, and that variable is not \
             set or empty; set it, or take {server} out of the project's mcp list in the policy"
        )));
    }
    check_sizes(&servers.tools).map_err(Outcome::CannotRun)?;
    Ok(servers)
}

/// The servers that a session which started with those in `line_0` can still use: the ones that
/// are approved now with the same content. The model keeps reading line 0's list, so a server
/// that changed since can't answer for its old self.
pub(crate) fn servers_for_a_resume(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    line_0: &Manifest,
) -> Servers {
    let at_start = line_0
        .extensions
        .as_ref()
        .map_or(&[][..], |extensions| &extensions.servers);
    let (Some(sandbox), false) = (sandbox, at_start.is_empty()) else {
        return Servers::default();
    };
    let (mut now, _) = servers(policy, sandbox);
    let is_as_at_start = |name: &str| {
        let pin_in = |list: &[OfferedServer]| {
            let server = list.iter().find(|server| server.name == name);
            server.map(|server| server.pin_sha256.clone())
        };
        let before = pin_in(at_start);
        before.is_some() && before == pin_in(&now.offered)
    };
    let mut notices = Vec::new();
    for server in at_start
        .iter()
        .filter(|server| !is_as_at_start(&server.name))
    {
        notices.push(format!(
            "The tools of the MCP server {} are off in this session: it is not set up and \
             approved now as it was when the session started.",
            server.name
        ));
    }
    now.tools.retain(|tool| {
        let server = tool.server.as_ref();
        server.is_some_and(|server| is_as_at_start(&server.name))
    });
    now.notices = notices;
    now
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

/// The servers of the project that are approved and complete, and those that lack a credential,
/// each with the variable.
fn servers(policy: &Policy, sandbox: &SessionSandbox) -> (Servers, Vec<(String, String)>) {
    let mut servers = Servers::default();
    let mut without_credential = Vec::new();
    let extensions = &policy.extensions;
    if extensions.project_servers.is_empty() {
        return (servers, without_credential);
    }
    let pins =
        match pins_path().and_then(|path| Pins::read(&path).map_err(|error| error.to_string())) {
            Ok(pins) => pins,
            Err(problem) => {
                servers
                    .notices
                    .push(format!("No MCP server is used: {problem}."));
                return (servers, without_credential);
            }
        };
    let shared_policy = Arc::new(policy.clone());
    for name in &extensions.project_servers {
        let Some(settings) = extensions.servers.get(name) else {
            continue;
        };
        match usable(settings, pins.servers.get(name)) {
            Ok((local, approved)) => {
                let starter = SandboxedServer {
                    name: name.clone(),
                    settings: local.clone(),
                    approved: approved.pin.clone(),
                    policy: Arc::clone(&shared_policy),
                    sandbox: sandbox.clone(),
                };
                servers.add(name, settings, approved, Box::new(starter));
            }
            Err(LeftOut::NoCredential(variable)) => {
                without_credential.push((name.clone(), variable));
            }
            Err(why) => servers.notices.push(left_out(name, &why)),
        }
    }
    (servers, without_credential)
}

/// A server that may be started, or why it may not.
fn usable<'a>(
    settings: &'a ServerSettings,
    approved: Option<&'a ApprovedServer>,
) -> Result<(&'a LocalServer, &'a ApprovedServer), LeftOut> {
    let ServerPlace::Local(local) = &settings.place else {
        return Err(LeftOut::Hosted);
    };
    let approved = approved.ok_or(LeftOut::NotApproved)?;
    let now = Pin {
        settings: settings.pinned(),
        ..approved.pin.clone()
    };
    if let Some(change) = now.changes_since(&approved.pin).into_iter().next() {
        return Err(LeftOut::Changed(change));
    }
    let is_set = |name: &&String| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    match local.credentials.iter().find(|name| !is_set(name)) {
        Some(name) => Err(LeftOut::NoCredential(name.clone())),
        None => Ok((local, approved)),
    }
}

fn left_out(server: &str, why: &LeftOut) -> String {
    let review = format!("Look at it with `halter mcp review {server}`.");
    match why {
        LeftOut::NotApproved => {
            format!("The MCP server {server} is off: you have not approved it. {review}")
        }
        LeftOut::Changed(change) => {
            format!("The MCP server {server} is off: {change} since you approved it. {review}")
        }
        LeftOut::Hosted => format!(
            "The MCP server {server} is off: this version of Halter does not use servers on \
             other machines yet."
        ),
        LeftOut::NoCredential(variable) => {
            format!("The MCP server {server} is off: {variable} is not set.")
        }
    }
}

impl Servers {
    /// Adds the server `name` with each of its tools that the policy lists and the user approved.
    fn add(
        &mut self,
        name: &str,
        settings: &ServerSettings,
        approved: &ApprovedServer,
        starter: Box<dyn StartServer>,
    ) {
        let (listed, unseen): (Vec<_>, Vec<_>) = settings
            .tools
            .iter()
            .partition(|(tool, _)| approved.pin.tools.contains_key(*tool));
        for (tool, _) in unseen {
            self.notices.push(format!(
                "The tool {tool} of the MCP server {name} is off: you have not approved it. Look \
                 at it with `halter mcp review {name}`."
            ));
        }
        if listed.is_empty() {
            return;
        }
        let pinned = |tool: &String| (tool.clone(), approved.pin.tools[tool].clone());
        let life: Arc<dyn RunTool> = Arc::new(ServerLife::new(
            name.to_owned(),
            listed.iter().map(|(tool, _)| pinned(tool)).collect(),
            approved.opening,
            starter,
            SystemClock,
        ));
        let writes_workspace = matches!(
            &settings.place,
            ServerPlace::Local(local) if local.workspace == ServerWorkspace::Write
        );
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
                }),
                word: *word,
                writes_workspace,
                limit: settings.time_limit,
                runner: Arc::clone(&life),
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
fn size(spec: &ToolSpec) -> usize {
    spec.name.len() + spec.description.len() + spec.input_schema.to_string().len()
}

/// Fails with the sizes when the tools take more of every request than the limits allow.
fn check_sizes(tools: &[AddedTool]) -> Result<(), String> {
    if tools.len() > MOST_TOOLS {
        return Err(format!(
            "the MCP servers of this project offer {} tools and a session takes {MOST_TOOLS}: \
             list fewer under tools in the policy",
            tools.len()
        ));
    }
    let sizes: Vec<(&str, usize)> = tools
        .iter()
        .map(|tool| (tool.spec.name.as_str(), size(&tool.spec)))
        .collect();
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
mod tests {
    use super::*;
    use halter_core::pins::{Opening, PinnedTool};
    use halter_core::tool_word::ToolWord;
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

    fn settings(workspace: ServerWorkspace, credentials: &[&str]) -> ServerSettings {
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
    fn approved(settings: &ServerSettings) -> ApprovedServer {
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
    fn a_server_is_usable_only_as_it_was_approved_and_with_its_credentials() {
        let with = |credentials: &[&str]| settings(ServerWorkspace::None, credentials);
        let plain = with(&[]);
        let yes = approved(&plain);
        assert!(usable(&plain, Some(&yes)).is_ok());
        assert_eq!(usable(&plain, None).unwrap_err(), LeftOut::NotApproved);
        let missing = with(&["HALTER_TEST_NOT_SET"]);
        assert!(matches!(
            usable(&missing, Some(&yes)),
            Err(LeftOut::Changed(change)) if change.name == "credentials"
        ));
        assert_eq!(
            usable(&missing, Some(&approved(&missing))).unwrap_err(),
            LeftOut::NoCredential("HALTER_TEST_NOT_SET".to_owned())
        );
        // Every test run has this one.
        let set = with(&["PATH"]);
        assert!(usable(&set, Some(&approved(&set))).is_ok());
        let hosted = ServerSettings {
            place: ServerPlace::Hosted {
                url: "https://tracker.example/mcp".parse().unwrap(),
                token: None,
            },
            ..plain
        };
        assert_eq!(usable(&hosted, None).unwrap_err(), LeftOut::Hosted);
    }

    /// Tools that take `sizes` bytes of each request.
    fn tools_of(sizes: &[usize]) -> Vec<AddedTool> {
        let settings = settings(ServerWorkspace::None, &[]);
        let approved = approved(&settings);
        let mut servers = Servers::default();
        servers.add("tracker", &settings, &approved, Box::new(NeverStarted));
        let tool = |size: &usize| {
            let mut tool = servers.tools[0].clone();
            let more = size - super::size(&tool.spec);
            tool.spec.description.push_str(&"x".repeat(more));
            tool
        };
        sizes.iter().map(tool).collect()
    }

    #[test]
    fn tools_past_a_limit_stop_the_start_with_their_sizes() {
        assert_eq!(check_sizes(&tools_of(&[200; MOST_TOOLS])), Ok(()));
        assert_eq!(check_sizes(&tools_of(&[MOST_TOOL_BYTES; 4])), Ok(()));
        let too_many = check_sizes(&tools_of(&[200; MOST_TOOLS + 1])).unwrap_err();
        assert!(too_many.contains("offer 21 tools"), "{too_many}");
        let one = check_sizes(&tools_of(&[200, MOST_TOOL_BYTES + 1])).unwrap_err();
        assert!(one.contains("tracker__change_it 4097"), "{one}");
        let all = check_sizes(&tools_of(&[MOST_BYTES / 5 + 1; 5])).unwrap_err();
        assert!(all.contains("16385 bytes"), "{all}");
    }
}
