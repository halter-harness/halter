//! Which web tools a session gets: Halter's own two when the user turned the web search on.

use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::{AddedTool, RunTool};
use halter_core::clock::SystemClock;
use halter_core::event::{Entry, Line};
use halter_core::extensions::{Extensions, SearchService};
use halter_core::grant::SHORTEST_MASKED;
use halter_core::manifest::Manifest;
use halter_core::policy::{Policy, PolicyRule, SearchSettings};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::tool_word::ToolWord;
use halter_core::web_tools::WebTool;
use halter_mcp::{HostedServer, HostedServerError, WebSearch, search_server};

use crate::exit::Outcome;
use crate::mcp_servers::credential_problem;

/// How long one search or one page may take.
const CALL_LIMIT: Duration = Duration::from_secs(60);

/// What the user is told the first time a session uses a web tool.
pub(crate) const WHAT_IS_SENT: &str = "Searches and page addresses go to Parallel, which may keep \
    them and train models on them.";

/// The web tools of one session.
#[derive(Debug, Default)]
pub(crate) struct WebTools {
    /// The service behind them, for line 0, or none when the session has no web tools.
    pub(crate) service: Option<SearchService>,
    /// The tools, for the session to call.
    pub(crate) tools: Vec<AddedTool>,
    /// A sentence for the user about each thing they should know of the search.
    pub(crate) notices: Vec<String>,
}

/// Why a search that is turned on can't be used.
enum Unusable {
    /// The key can't be sent, for this reason.
    Key(String),
    /// Anything else, as the end of a sentence.
    Other(String),
}

/// The web tools a new session in `sandbox` gets, which are none without a sandbox of Halter's or
/// when the user has not turned the search on.
///
/// Fails when the policy names a variable for the search's key that holds none.
pub(crate) fn web_tools_for_a_new_session(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
) -> Result<WebTools, Outcome> {
    let (Some(_), Some(settings)) = (sandbox, turned_on(policy)) else {
        return Ok(WebTools::default());
    };
    match server(settings, policy) {
        Ok(server) => Ok(web_tools(settings, server)),
        Err(Unusable::Key(why)) => Err(Outcome::CannotRun(format!(
            "the web search cannot get its key: {why}; set it to the key on one line, or take key \
             out of [search] in the policy file to search without an account"
        ))),
        Err(Unusable::Other(why)) => Ok(none_used(&why)),
    }
}

/// The web tools that a session which started as `line_0` says can still use. One that started
/// without them gets none, since the model was never told of them.
pub(crate) fn web_tools_for_a_resume(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    line_0: &Manifest,
) -> WebTools {
    let extensions = line_0.extensions.as_ref();
    let had_them = extensions.is_some_and(|extensions| extensions.search.is_some());
    if sandbox.is_none() || !had_them {
        return WebTools::default();
    }
    let Some(settings) = turned_on(policy) else {
        return none_used("the policy file doesn't turn it on any more");
    };
    match server(settings, policy) {
        Ok(server) => web_tools(settings, server),
        Err(Unusable::Key(why) | Unusable::Other(why)) => none_used(&why),
    }
}

/// What line 0 says of a session whose web tools `service` answers.
pub(crate) fn with_search(
    extensions: Option<Extensions>,
    service: Option<SearchService>,
) -> Option<Extensions> {
    if service.is_none() {
        return extensions;
    }
    Some(Extensions {
        search: service,
        ..extensions.unwrap_or_default()
    })
}

/// Whether `line` is the first call to a web tool in the session `record`, which can hold later
/// lines too.
pub(crate) fn is_first_web_call(record: &[Line], line: &Line) -> bool {
    let is_web_call = |line: &Line| match &line.entry {
        Entry::ToolCallStarted { name, .. } => WebTool::named(name).is_some(),
        _ => false,
    };
    let mut earlier = record.iter().filter(|other| other.seq < line.seq);
    is_web_call(line) && !earlier.any(is_web_call)
}

fn turned_on(policy: &Policy) -> Option<&SearchSettings> {
    let search = policy.extensions.search.as_ref();
    search.filter(|search| search.enabled)
}

/// The search service's server, with the user's key when the policy names one.
fn server(settings: &SearchSettings, policy: &Policy) -> Result<HostedServer, Unusable> {
    let key = settings.key.as_deref().map(key_in).transpose()?;
    let rules = policy.rules.iter();
    let refused_hosts: Vec<String> = rules
        .filter_map(|sourced| match &sourced.rule {
            PolicyRule::RefusedHost(host) => Some(host.clone()),
            PolicyRule::Frozen(_) | PolicyRule::Refuse(_) | PolicyRule::Ask(_) => None,
        })
        .collect();
    let server = search_server(settings.provider, key.as_deref(), &refused_hosts);
    server.map_err(|error| match error {
        HostedServerError::Key => Unusable::Key(error.to_string()),
        HostedServerError::Address
        | HostedServerError::AddressRefused(_)
        | HostedServerError::HostRefused(_)
        | HostedServerError::BadHost(_)
        | HostedServerError::Setup(_) => Unusable::Other(error.to_string()),
    })
}

/// The key in the variable `name`.
fn key_in(name: &str) -> Result<String, Unusable> {
    let value = std::env::var_os(name).unwrap_or_default();
    if let Some(problem) = credential_problem(name, &value) {
        return Err(Unusable::Key(problem.to_string()));
    }
    let not_text = |_| Unusable::Key(format!("the value of {name} is not text"));
    value.into_string().map_err(not_text)
}

fn web_tools(settings: &SearchSettings, server: HostedServer) -> WebTools {
    let service = settings.provider;
    let runner: Arc<dyn RunTool> = Arc::new(WebSearch::new(service, server, SystemClock));
    let tools = WebTool::ALL.into_iter().map(|web| AddedTool {
        spec: web.spec(),
        server: None,
        web: Some(web),
        word: ToolWord::Read,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: Arc::clone(&runner),
    });
    WebTools {
        service: Some(service),
        tools: tools.collect(),
        notices: settings
            .key
            .iter()
            .filter_map(|key| unmasked(key))
            .collect(),
    }
}

/// A sentence that says so when the key in the variable `name` is too short to look for in what
/// the service answers.
fn unmasked(name: &str) -> Option<String> {
    let value = std::env::var_os(name)?;
    (value.len() < SHORTEST_MASKED).then(|| {
        format!(
            "The value of {name}, the key of the web search, is shorter than {SHORTEST_MASKED} \
             characters, so it is not masked in output."
        )
    })
}

/// No web tools, for this reason.
fn none_used(why: &str) -> WebTools {
    WebTools {
        notices: vec![format!("The web search is off in this session: {why}.")],
        ..WebTools::default()
    }
}
