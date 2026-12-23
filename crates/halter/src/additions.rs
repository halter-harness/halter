//! What an open session can be given though it started without it: the web search, proposed notes
//! or an MCP server.

use std::collections::BTreeSet;
use std::path::Path;

use halter_core::added_tool::AddedTool;
use halter_core::clock::{Clock, SystemClock};
use halter_core::manifest::Manifest;
use halter_core::more_tools::{MoreTools, manifest_now};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::resume::StoppedSession;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session::SessionError;

use crate::exit::Outcome;
use crate::mcp_servers::servers_to_add;
use crate::note_proposals::note_proposals;
use crate::policy_file::check_policy;
use crate::resume::who_answers;
use crate::session_hooks::hooks_for_a_session;
use crate::ui::settings_page::InForce;
use crate::web_search_setup::{AskingAboutSearch, web_tools_for_a_new_session};
use crate::when_asked_choice::WhenAskedChoice;

/// Something that the user turned on in the policy file while the open session went without it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Addition {
    /// The web search.
    WebSearch,
    /// The tool with which the model proposes notes.
    ProposedNotes,
    /// The MCP server of this name.
    Server(String),
}

impl Addition {
    /// What the user reads of it in a sentence.
    fn name(&self) -> &str {
        match self {
            Addition::WebSearch => "the web search",
            Addition::ProposedNotes => "proposed notes",
            Addition::Server(name) => name,
        }
    }
}

/// Says which of `additions` the session has that goes by `in_force`, now that it was opened again
/// for them. None when it has none, and then its other notices say why.
pub(crate) fn now_here(additions: &BTreeSet<Addition>, in_force: &InForce) -> Option<String> {
    let here = additions.iter().filter(|addition| in_force.has(addition));
    let names: Vec<&str> = here.map(Addition::name).collect();
    (!names.is_empty()).then(|| format!("On in this session now: {}.", names.join(", ")))
}

/// Checks that the open session `session_id`, whose commands run in `sandbox`, could be opened again
/// at the terminal with `additions`, by the policy as it is now. `when_asked` is the flag of that
/// name. A sandbox that the policy no longer lets Halter make is found only then.
pub(crate) fn check(
    additions: &BTreeSet<Addition>,
    sessions_dir: &Path,
    session_id: &str,
    sandbox: Option<&SessionSandbox>,
    when_asked: Option<WhenAskedChoice>,
) -> Result<(), Outcome> {
    let lines = read_lines(sessions_dir, session_id).map_err(SessionError::from)?;
    let Some(manifest) = manifest_now(&lines) else {
        return Err(Outcome::Bug("an open session has no first line".to_owned()));
    };
    let policy = check_policy(Path::new(&manifest.workspace))?;
    hooks_for_a_session(&policy, sandbox)?;
    let person = &PersonAt::Terminal;
    who_answers(when_asked, &policy, person, SystemClock.now())?;
    added(additions, &policy, sandbox, &manifest, person)?;
    Ok(())
}

/// What a session is given when it is opened again.
#[derive(Debug, Default)]
pub(crate) struct Added {
    /// What the model is told of it.
    pub(crate) more: MoreTools,
    /// The tools, for the session to call.
    pub(crate) tools: Vec<AddedTool>,
    /// A sentence for the user about each thing they should know of it.
    pub(crate) notices: Vec<String>,
}

/// Gives the closed session `stopped` what it gets for `additions`, so that its model is told of it
/// with the next prompt.
///
/// Fails with the reason when one of them can't be used, and then none is given.
pub(crate) fn given(
    additions: &BTreeSet<Addition>,
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    stopped: &mut StoppedSession,
    person: &PersonAt,
) -> Result<Added, Outcome> {
    let added = added(additions, policy, sandbox, stopped.manifest(), person)?;
    if !added.tools.is_empty() {
        stopped.offer(added.more.clone(), SystemClock.now())?;
    }
    Ok(added)
}

/// What a session that is as `manifest` says gets for `additions`, by the policy as it is now. An
/// addition that the model was told of already brings nothing here, since each session that is
/// opened again gets it back.
///
/// Fails with the reason when one of them can't be used, and then none is given.
fn added(
    additions: &BTreeSet<Addition>,
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    manifest: &Manifest,
    person: &PersonAt,
) -> Result<Added, Outcome> {
    let is_told_of = |tool: &AddedTool| {
        let mut told_of = manifest.tools.iter();
        told_of.any(|spec| spec.name == tool.spec.name)
    };
    let mut added = Added::default();
    for addition in additions {
        match addition {
            Addition::WebSearch => {
                let asking = AskingAboutSearch::NotPossible;
                let web = web_tools_for_a_new_session(policy, sandbox, asking)?;
                if web.tools.is_empty() {
                    return Err(Outcome::CannotRun(web.notices.join(" ")));
                }
                if !web.tools.iter().any(is_told_of) {
                    added.more.search = web.service;
                    added.tools.extend(web.tools);
                    added.notices.extend(web.notices);
                }
            }
            Addition::ProposedNotes => {
                let workspace = Path::new(&manifest.workspace);
                let session_id = &manifest.session_id;
                let tool = note_proposals(policy, workspace, sandbox, session_id, person);
                let off = || Outcome::CannotRun("proposed notes are off".to_owned());
                let tool = tool.ok_or_else(off)?;
                added
                    .tools
                    .extend(Some(tool).filter(|tool| !is_told_of(tool)));
            }
            Addition::Server(name) => {
                let servers = servers_to_add(policy, sandbox, name, manifest, &added.tools);
                let servers = servers.map_err(Outcome::CannotRun)?;
                added.more.servers.extend(servers.offered);
                added.tools.extend(servers.tools);
                added.notices.extend(servers.notices);
            }
        }
    }
    let specs = added.tools.iter().map(|tool| tool.spec.clone());
    added.more.specs = specs.collect();
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings_page::tests::in_force;
    use crate::ui::settings_page::words_for_the_search;

    #[test]
    fn a_session_opened_again_names_only_what_it_has_now() {
        let docs = Addition::Server("docs".to_owned());
        let additions = [Addition::ProposedNotes, docs, Addition::WebSearch].into();
        let mut session = in_force();
        assert_eq!(now_here(&additions, &session), None);

        session.tools = words_for_the_search(true);
        session.servers = vec!["docs".to_owned()];
        assert_eq!(
            now_here(&additions, &session).as_deref(),
            Some("On in this session now: the web search, docs.")
        );
    }
}
