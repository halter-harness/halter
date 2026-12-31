//! What an open session can be given though it started without it: the web search, proposed notes,
//! explorers or an MCP server.

use crate::adapter::{Adapter, ForSession};
use halter_core::reviewer::Reviewer;
use std::collections::BTreeSet;
use std::path::Path;

use halter_core::added_tool::AddedTool;
use halter_core::advisor::ASK_ADVISOR;
use halter_core::clock::{Clock, SystemClock};
use halter_core::event::Line;
use halter_core::manifest::Manifest;
use halter_core::more_tools::{MoreTools, manifest_now};
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::resume::StoppedSession;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session::SessionError;

use crate::advisor_setup::advisor;
use crate::credentials::Credentials;
use crate::exit::Outcome;
use crate::explorer_setup::explorer;
use crate::mcp_servers::servers_to_add;
use crate::note_proposals::note_proposals;
use crate::os_sandbox::remove_session_temp;
use crate::price_list;
use crate::push_setup::{push_for_a_new_session, pushes_by};
use crate::resume::{prepare, who_answers};
use crate::run::utc_day;
use crate::sandbox_choice::setting_of;
use crate::session_hooks::hooks_for_a_session;
use crate::ui::settings_page::InForce;
use crate::web_search_setup::{AskingAboutSearch, web_tools_for_a_new_session};
use crate::when_asked_choice::WhoAnswers;
use crate::yes_to_own_step::YesToOwnStep;
use halter_core::tool_findings::has_outside_text;

/// Something that the user turned on in the policy file while the open session went without it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Addition {
    /// The web search.
    WebSearch,
    /// The tool with which the model proposes notes.
    ProposedNotes,
    /// The tool with which the model asks explorers.
    Explorers,
    /// The tool with which the model asks the advisor.
    Advisor,
    /// The MCP server of this name.
    Server(String),
}

impl Addition {
    /// What the user reads of it in a sentence.
    fn name(&self) -> &str {
        match self {
            Addition::WebSearch => "the web search",
            Addition::ProposedNotes => "proposed notes",
            Addition::Explorers => "explorers",
            Addition::Advisor => "the advisor",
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

/// Checks that the open session `session_id` could be opened again at the terminal with
/// `additions`, by the policy as it is now. `granted` names the credentials its commands get, and
/// `when_asked` is the flag of that name.
///
/// The session itself stays as it is.
pub(crate) fn check(
    additions: &BTreeSet<Addition>,
    sessions_dir: &Path,
    session_id: &str,
    granted: &[String],
    when_asked: Option<WhoAnswers>,
) -> Result<(), Outcome> {
    let lines = read_lines(sessions_dir, session_id).map_err(SessionError::from)?;
    let Some(manifest) = manifest_now(&lines) else {
        return Err(Outcome::Bug("an open session has no first line".to_owned()));
    };
    let credentials = Credentials::of_this_user();
    on_trial(
        &manifest,
        &lines,
        sessions_dir,
        granted,
        &credentials,
        when_asked,
        |policy, sandbox, reviewer| {
            let person = &PersonAt::Terminal;
            let session = ForSession::of(session_id, setting_of(sandbox));
            let model = Adapter::for_a_person(&manifest.profile.model, &session, person)
                .map_err(Outcome::CannotRun)?;
            model.share_with(reviewer)?;
            added(
                additions,
                policy,
                sandbox,
                &credentials,
                &OpenedAgain {
                    manifest: &manifest,
                    lines: &lines,
                    model: &model,
                },
                person,
            )
            .map(|_| ())
        },
    )
}

/// Runs `check` with the policy as it is now, a sandbox and a reviewer, when there is one, as the open session of `manifest` and
/// `lines` would get when it is opened again at the terminal, after checking that its hooks and who
/// answers could be set up too.
///
/// The sandbox is one for a session that never starts, and is gone when this returns.
pub(crate) fn on_trial(
    manifest: &Manifest,
    lines: &[Line],
    sessions_dir: &Path,
    granted: &[String],
    credentials: &Credentials,
    when_asked: Option<WhoAnswers>,
    check: impl FnOnce(
        &Policy,
        Option<&SessionSandbox>,
        &mut Option<Reviewer<Adapter>>,
    ) -> Result<(), Outcome>,
) -> Result<(), Outcome> {
    let trial = Manifest {
        session_id: format!("{}-trial", manifest.session_id),
        ..manifest.clone()
    };
    let prepared = prepare(&trial, lines, sessions_dir, granted, credentials);
    let checked = prepared.and_then(|(policy, sandbox)| {
        let sandbox = sandbox.as_ref();
        hooks_for_a_session(&policy, sandbox)?;
        let (_, mut reviewer) = who_answers(
            when_asked,
            &policy,
            &ForSession::of(&trial.session_id, setting_of(sandbox)),
            &PersonAt::Terminal,
            SystemClock.now(),
        )?;
        check(&policy, sandbox, &mut reviewer)
    });
    remove_session_temp(sessions_dir, &trial.session_id);
    checked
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

/// Gives the closed session `stopped`, which calls `model`, what it gets for `additions`, so that its model is told of it
/// with the next prompt.
///
/// Fails with the reason when one of them can't be used, and then none is given.
pub(crate) fn given(
    additions: &BTreeSet<Addition>,
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    stopped: &mut StoppedSession,
    model: &Adapter,
    person: &PersonAt,
) -> Result<Added, Outcome> {
    let opened = OpenedAgain {
        manifest: stopped.manifest(),
        lines: stopped.lines(),
        model,
    };
    let added = added(additions, policy, sandbox, credentials, &opened, person)?;
    if !added.tools.is_empty() {
        stopped.offer(added.more.clone(), SystemClock.now())?;
    }
    Ok(added)
}

/// A session that is opened again.
struct OpenedAgain<'a> {
    /// What it is now, with the profile that it goes by.
    manifest: &'a Manifest,
    lines: &'a [Line],
    /// The model it calls.
    model: &'a Adapter,
}

/// What the session `opened` gets for `additions`, by the policy as it is now. An addition that the
/// model was told of already brings nothing here, since each session that is opened again gets it
/// back.
///
/// Fails with the reason when one of them can't be used, and then none is given.
fn added(
    additions: &BTreeSet<Addition>,
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    credentials: &Credentials,
    opened: &OpenedAgain<'_>,
    person: &PersonAt,
) -> Result<Added, Outcome> {
    let &OpenedAgain {
        manifest,
        lines,
        model,
    } = opened;
    let is_told_of = |tool: &AddedTool| {
        let mut told_of = manifest.tools.iter();
        told_of.any(|spec| spec.name == tool.spec.name)
    };
    let mut added = Added::default();
    for addition in additions {
        match addition {
            Addition::WebSearch => {
                let asking = AskingAboutSearch::NotPossible;
                let web = web_tools_for_a_new_session(policy, sandbox, credentials, asking)?;
                if web.tools.is_empty() {
                    return Err(Outcome::CannotRun(web.notices.join(" ")));
                }
                if !web.tools.iter().any(is_told_of) {
                    added.more.search = web.service;
                    added.tools.extend(web.tools);
                    added.notices.extend(web.notices);
                }
            }
            Addition::ProposedNotes if has_outside_text(lines) => {
                return Err(Outcome::CannotRun(
                    "it has read text from the web or an MCP server, so its model can propose no \
                     notes"
                        .to_owned(),
                ));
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
            Addition::Explorers => {
                let session = ForSession::of(&manifest.session_id, setting_of(sandbox));
                let profile = &manifest.profile;
                let tool = explorer(policy, profile, model, sandbox, &session, person)?;
                let off = || Outcome::CannotRun("explorers are off".to_owned());
                let tool = tool.ok_or_else(off)?;
                added
                    .tools
                    .extend(Some(tool).filter(|tool| !is_told_of(tool)));
            }
            // A session that has an advisor asks the one that the policy file names once it is open
            // again. Where that one can't be used, the session says why then and goes on without.
            Addition::Advisor if manifest.tools.iter().any(|spec| spec.name == ASK_ADVISOR) => {}
            Addition::Advisor => {
                let session = ForSession::of(&manifest.session_id, setting_of(sandbox));
                let now = SystemClock.now();
                let list_for = |provider| price_list::newest_in_home(provider, now);
                let tool = advisor(policy, person, &utc_day(now), &session, list_for);
                let tool = tool.map_err(Outcome::CannotRun)?;
                let off = || Outcome::CannotRun("the advisor is off".to_owned());
                added.tools.push(tool.ok_or_else(off)?);
            }
            Addition::Server(name) => {
                let servers =
                    servers_to_add(policy, sandbox, credentials, name, manifest, &added.tools);
                let servers = servers.map_err(Outcome::CannotRun)?;
                added.more.servers.extend(servers.offered);
                added.tools.extend(servers.tools);
                // The user's GitHub sign-in also pushes.
                // Only at the terminal is something added to a session, so a person is there.
                let yes = YesToOwnStep::CanCome;
                let push = push_for_a_new_session(policy, sandbox, credentials, yes);
                let push = push.filter(|push| pushes_by(push, name) && !is_told_of(push));
                added.tools.extend(push);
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
    use halter_core::event::Entry;
    use halter_core::session::Event;
    use serde_json::json;

    use super::*;
    use crate::held_prompts::HeldPrompts;
    use crate::ui::sample::{line, session_started};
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

    #[test]
    fn a_session_that_has_read_text_from_outside_is_given_no_proposed_notes() {
        let Event::Recorded(first) = session_started() else {
            panic!("it is a line of the record");
        };
        let Entry::SessionStarted(manifest) = &first.entry else {
            panic!("it is the first line");
        };
        let additions = [Addition::ProposedNotes].into();
        let policy = Policy::default();
        let model = Adapter::Missing(HeldPrompts::DoesNotRun {
            model: "made-up".to_owned(),
            why: "it is made up".to_owned(),
        });
        let why_not = |lines: &[Line]| {
            let added = added(
                &additions,
                &policy,
                None,
                &Credentials::default(),
                &OpenedAgain {
                    manifest,
                    lines,
                    model: &model,
                },
                &PersonAt::Terminal,
            );
            added.unwrap_err().status_and_last_line().1
        };
        let page = json!({
            "call_id": "c1", "status": "completed", "output": "A page.", "exit_code": null,
            "duration_ms": 5, "bytes_left_out": 0, "outside_text": true,
        });
        let Event::Recorded(read) = line(1, "00:00.000", "tool_call_finished", page) else {
            panic!("it is a line of the record");
        };

        assert!(why_not(&[read]).contains("text from the web or an MCP server"));
        assert!(why_not(&[]).contains("proposed notes are off"));
    }
}
