//! Which web tools a session gets: Halter's own two when the user turned the web search on.

use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::{AddedTool, OwnTool, RunTool, ToolRunner};
use halter_core::clock::SystemClock;
use halter_core::extensions::{Extensions, SearchService};
use halter_core::grant::SHORTEST_MASKED;
use halter_core::host_rule::HostRule;
use halter_core::person_at::PersonAt;
use halter_core::policy::{Policy, SearchSettings};
use halter_core::resume::{ResumeDecision, StoppedSession};
use halter_core::reviewer::Fallback;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool_word::ToolWord;
use halter_core::web_tools::{WebTool, search_was_turned_on};
use halter_core::when_asked::WhenAsked;
use halter_mcp::{HostedServerError, WebSearch, search_server};

use crate::credentials::Credentials;
use crate::exit::Outcome;
use crate::hosted_servers::{key_in, refused_hosts};
use crate::listed_servers::NEW_SESSIONS_ARE_OUTSIDE;

/// How long one search or one page may take.
const CALL_LIMIT: Duration = Duration::from_secs(60);

/// The search as it is where the policy file has no `[search]` table.
const WITHOUT_AN_ACCOUNT: SearchSettings = SearchSettings {
    enabled: false,
    provider: SearchService::Parallel,
    key: None,
};

/// Why nobody gets the search where only models on this machine are allowed.
pub(crate) const ONLY_LOCAL_MODELS: &str = "only local models are allowed, and then it is off";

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

/// Whether the user can be asked, while the session runs, if the web search is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskingAboutSearch {
    /// A person at the terminal or in an editor answers questions as they come, or the mode bypass does
    /// for them.
    Possible,
    /// Nobody does, so a search that was not chosen stays off.
    NotPossible,
}

impl AskingAboutSearch {
    /// Whether it is possible in a session with a `person` there and whose questions `when_asked`
    /// answers, with `fallback` for those that the reviewer model leaves open.
    pub(crate) fn in_a_session(
        person: &PersonAt,
        when_asked: WhenAsked,
        fallback: Option<Fallback>,
    ) -> Self {
        let asks = match when_asked {
            WhenAsked::Ask => true,
            WhenAsked::Review => fallback == Some(Fallback::Person),
            WhenAsked::Bypass => return AskingAboutSearch::Possible,
            WhenAsked::Wait | WhenAsked::Refuse | WhenAsked::Allow => false,
        };
        if asks && person.is_certain() {
            AskingAboutSearch::Possible
        } else {
            AskingAboutSearch::NotPossible
        }
    }
}

/// What the user has said about the web search.
enum Choice<'a> {
    /// It is on, as these settings say.
    On(&'a SearchSettings),
    /// It is off.
    Off,
    /// Nothing yet, so the first search asks.
    AskFirst,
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
/// when the user keeps the search off. When they have not said yet and can be asked, the session
/// gets tools that ask first.
///
/// Fails when the policy names a variable for the search's key that holds none.
pub(crate) fn web_tools_for_a_new_session(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    asking: AskingAboutSearch,
) -> Result<WebTools, Outcome> {
    if sandbox.is_none() {
        return Ok(WebTools::default());
    }
    let settings = match choice(policy, asking) {
        Choice::On(settings) => settings,
        Choice::Off => return Ok(WebTools::default()),
        // Someone who never chose it is told nothing of a search that can't be used.
        Choice::AskFirst => return Ok(asking_first(policy).unwrap_or_default()),
    };
    match web_tools(settings, policy, credentials) {
        Ok(tools) => Ok(tools),
        Err(SearchProblem::Key(why)) => Err(Outcome::CannotRun(format!(
            "the web search cannot get its key: {why}; set it to the key on one line, or take key \
             out of [search] in the policy file to search without an account"
        ))),
        Err(SearchProblem::Other(why)) => Ok(none_used(&why)),
    }
}

/// The web tools that the session `stopped` can still use, now that `decision` is given to the
/// question it waits on. One that started without them gets none, since the model was never told
/// of them. The user's yes in the session itself holds in it, though nobody can be asked now.
pub(crate) fn web_tools_for_a_resume(
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    stopped: &StoppedSession,
    asking: AskingAboutSearch,
    decision: Option<&ResumeDecision>,
) -> WebTools {
    let extensions = stopped.manifest().extensions.as_ref();
    let had_them = extensions.is_some_and(|extensions| extensions.search.is_some());
    if sandbox.is_none() || !had_them {
        return WebTools::default();
    }
    let not_chosen = policy.extensions.search.is_none();
    let tools = match choice(policy, asking) {
        Choice::On(settings) => web_tools(settings, policy, credentials),
        Choice::Off if not_chosen && search_was_turned_on(stopped.lines(), decision) => {
            asking_first(policy)
        }
        Choice::Off => return none_used("the policy file doesn't turn it on"),
        Choice::AskFirst => asking_first(policy),
    };
    match tools {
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
pub(crate) fn search_problem(policy: &Policy, credentials: &Credentials) -> Option<SearchProblem> {
    if policy.sandbox == Some(SandboxSetting::Outside) {
        return Some(SearchProblem::Other(NEW_SESSIONS_ARE_OUTSIDE.to_owned()));
    }
    let settings = policy.extensions.search.as_ref();
    web_tools(settings.unwrap_or(&WITHOUT_AN_ACCOUNT), policy, credentials).err()
}

fn choice(policy: &Policy, asking: AskingAboutSearch) -> Choice<'_> {
    match (&policy.extensions.search, asking) {
        (Some(settings), _) if settings.enabled => Choice::On(settings),
        (Some(_), _) | (None, AskingAboutSearch::NotPossible) => Choice::Off,
        (None, AskingAboutSearch::Possible) => Choice::AskFirst,
    }
}

/// The two tools for a user who has not chosen yet, whose first call asks.
fn asking_first(policy: &Policy) -> Result<WebTools, SearchProblem> {
    let mut web = web_tools(&WITHOUT_AN_ACCOUNT, policy, &Credentials::default())?;
    for tool in &mut web.tools {
        tool.word = ToolWord::Ask;
    }
    Ok(web)
}

/// Halter's two tools over the search service, which gets the user's key when the policy names one.
fn web_tools(
    settings: &SearchSettings,
    policy: &Policy,
    credentials: &Credentials,
) -> Result<WebTools, SearchProblem> {
    if policy.only_local.is_on() {
        return Err(SearchProblem::Other(ONLY_LOCAL_MODELS.to_owned()));
    }
    let key = settings.key.as_deref();
    let key = key.map(|name| key_in(name, credentials)).transpose();
    let key = key.map_err(|problem| SearchProblem::Key(problem.to_string()))?;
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
        own: Some(OwnTool::Web(web)),
        word: ToolWord::Read,
        writes_workspace: false,
        limit: CALL_LIMIT,
        runner: ToolRunner::Tool(Arc::clone(&runner)),
    });
    Ok(WebTools {
        service: Some(service),
        tools: tools.collect(),
        notices: settings
            .key
            .iter()
            .filter_map(|name| unmasked(name, key.as_deref()?))
            .collect(),
    })
}

/// A sentence that says so when the `key` in the variable `name` is too short to look for in what
/// the service answers.
fn unmasked(name: &str, key: &str) -> Option<String> {
    (key.len() < SHORTEST_MASKED).then(|| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::tests::{NEVER_SET, with_stored};

    #[test]
    fn new_sessions_can_not_use_a_search_without_a_sandbox_a_service_or_its_key() {
        let problem = |change: fn(&mut Policy)| {
            let mut policy = Policy::default();
            change(&mut policy);
            search_problem(&policy, &Credentials::default())
        };
        let with_a_key = |policy: &mut Policy| {
            policy.extensions.search = Some(SearchSettings {
                key: Some(NEVER_SET.to_owned()),
                ..WITHOUT_AN_ACCOUNT
            });
        };
        assert_eq!(problem(|_| {}), None);
        assert!(matches!(
            problem(|policy| policy.sandbox = Some(SandboxSetting::Outside)),
            Some(SearchProblem::Other(why)) if why == NEW_SESSIONS_ARE_OUTSIDE
        ));
        assert!(matches!(
            problem(with_a_key),
            Some(SearchProblem::Key(why)) if why.contains("NEVER_SET")
        ));
        let mut stored = Policy::default();
        with_a_key(&mut stored);
        with_stored("search-key", "made-up-search-key", |credentials, _| {
            assert_eq!(search_problem(&stored, credentials), None);
        });
    }

    #[test]
    fn the_search_is_asked_about_only_where_a_person_answers() {
        for (when_asked, fallback, expected) in [
            (WhenAsked::Ask, None, AskingAboutSearch::Possible),
            (WhenAsked::Wait, None, AskingAboutSearch::NotPossible),
            (WhenAsked::Refuse, None, AskingAboutSearch::NotPossible),
            (WhenAsked::Allow, None, AskingAboutSearch::NotPossible),
            (WhenAsked::Bypass, None, AskingAboutSearch::Possible),
            (
                WhenAsked::Review,
                Some(Fallback::Person),
                AskingAboutSearch::Possible,
            ),
            (
                WhenAsked::Review,
                Some(Fallback::Wait),
                AskingAboutSearch::NotPossible,
            ),
            (
                WhenAsked::Review,
                Some(Fallback::Refuse),
                AskingAboutSearch::NotPossible,
            ),
        ] {
            let there = AskingAboutSearch::in_a_session(&PersonAt::Terminal, when_asked, fallback);
            assert_eq!(there, expected, "{when_asked:?}, {fallback:?}");
            let perhaps = PersonAt::PerhapsEditor("Zed".to_owned());
            let unsure = AskingAboutSearch::in_a_session(&perhaps, when_asked, fallback);
            let by_itself = match when_asked {
                WhenAsked::Bypass => AskingAboutSearch::Possible,
                _ => AskingAboutSearch::NotPossible,
            };
            assert_eq!(unsure, by_itself);
        }
    }
}
