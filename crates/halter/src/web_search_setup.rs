//! Which web tools a session gets: Halter's own two when the user turned the web search on.

use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::{AddedTool, RunTool};
use halter_core::clock::SystemClock;
use halter_core::extensions::{Extensions, SearchService};
use halter_core::grant::SHORTEST_MASKED;
use halter_core::host_rule::HostRule;
use halter_core::manifest::Manifest;
use halter_core::policy::{Policy, PolicyRule, SearchSettings};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::tool_word::ToolWord;
use halter_core::web_tools::WebTool;
use halter_mcp::{HostedServerError, WebSearch, search_server};

use crate::exit::Outcome;
use crate::mcp_servers::credential_problem;

/// How long one search or one page may take.
const CALL_LIMIT: Duration = Duration::from_secs(60);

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

/// Why a search that is turned on can't be used, as the end of a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SearchProblem {
    /// The key can't be sent, so no new session starts.
    Key(String),
    /// Anything else. New sessions start without the search.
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
    match web_tools(settings, policy) {
        Ok(tools) => Ok(tools),
        Err(SearchProblem::Key(why)) => Err(Outcome::CannotRun(format!(
            "the web search cannot get its key: {why}; set it to the key on one line, or take key \
             out of [search] in the policy file to search without an account"
        ))),
        Err(SearchProblem::Other(why)) => Ok(none_used(&why)),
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
    match web_tools(settings, policy) {
        Ok(tools) => tools,
        Err(SearchProblem::Key(why) | SearchProblem::Other(why)) => none_used(&why),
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

/// What would keep new sessions from the search with it turned on, or none where nothing would.
pub(crate) fn search_problem(policy: &Policy) -> Option<SearchProblem> {
    let without_an_account = SearchSettings {
        enabled: true,
        provider: SearchService::default(),
        key: None,
    };
    let settings = policy.extensions.search.as_ref();
    web_tools(settings.unwrap_or(&without_an_account), policy).err()
}

fn turned_on(policy: &Policy) -> Option<&SearchSettings> {
    let search = policy.extensions.search.as_ref();
    search.filter(|search| search.enabled)
}

/// Halter's two tools over the search service, which gets the user's key when the policy names one.
fn web_tools(settings: &SearchSettings, policy: &Policy) -> Result<WebTools, SearchProblem> {
    let key = settings.key.as_deref().map(key_in).transpose()?;
    let refused_hosts = refused_hosts(policy);
    let service = settings.provider;
    let server =
        search_server(service, key.as_deref(), &refused_hosts).map_err(|error| match error {
            HostedServerError::Key => SearchProblem::Key(error.to_string()),
            HostedServerError::Address
            | HostedServerError::AddressRefused(_)
            | HostedServerError::HostRefused(_)
            | HostedServerError::BadHost(_)
            | HostedServerError::Setup(_) => SearchProblem::Other(error.to_string()),
        })?;
    let rule = HostRule::new(&[], &refused_hosts)
        .map_err(|error| SearchProblem::Other(error.to_string()))?;
    let runner: Arc<dyn RunTool> = Arc::new(WebSearch::new(service, server, rule, SystemClock));
    let tools = WebTool::ALL.into_iter().map(|web| AddedTool {
        spec: web.spec(),
        server: None,
        web: Some(web),
        word: ToolWord::Read,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: Arc::clone(&runner),
    });
    Ok(WebTools {
        service: Some(service),
        tools: tools.collect(),
        notices: settings
            .key
            .iter()
            .filter_map(|key| unmasked(key))
            .collect(),
    })
}

/// The hosts that the user or the project refuses.
fn refused_hosts(policy: &Policy) -> Vec<String> {
    let rules = policy.rules.iter();
    let hosts = rules.filter_map(|sourced| match &sourced.rule {
        PolicyRule::RefusedHost(host) => Some(host.clone()),
        PolicyRule::Frozen(_) | PolicyRule::Refuse(_) | PolicyRule::Ask(_) => None,
    });
    hosts.collect()
}

/// The key in the variable `name`.
fn key_in(name: &str) -> Result<String, SearchProblem> {
    let value = std::env::var_os(name).unwrap_or_default();
    if let Some(problem) = credential_problem(name, &value) {
        return Err(SearchProblem::Key(problem.to_string()));
    }
    let unusable = |problem| SearchProblem::Key(format!("the value of {name} {problem}"));
    let key = value.into_string().map_err(|_| unusable("is not text"))?;
    // The service would get it without the space, and what hides it looks for it with the space.
    if key.trim() != key {
        return Err(unusable("starts or ends with a space"));
    }
    Ok(key)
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
