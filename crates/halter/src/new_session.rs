//! Gets a new session ready to start, for the commands that keep one open: the terminal UI and
//! `halter acp`.

use std::path::{Path, PathBuf};

use halter_core::added_tool::AddedTool;
use halter_core::clock::{Clock, SystemClock};
use halter_core::credential_files::{MOST_ENTRIES_SEARCHED, find as find_credential_files};
use halter_core::extensions::{Extensions, OfferedServer, SearchService};
use halter_core::hook::Hook;
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::reviewer::Reviewer;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session::SessionSetup;
use halter_core::when_asked::WhenAsked;
use uuid::Uuid;

use crate::adapter::{Adapter, ForSession};
use crate::advisor_setup::advisor;
use crate::brew_setup::brew_for_a_new_session;
use crate::checkpoint_setup::checkpoint_setup;
use crate::copy_setup::copy_for_a_new_session;
use crate::credential_warning::credential_warning;
use crate::credentials::Credentials;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::explorer_setup::explorer;
use crate::extensions_setup::extensions_setup;
use crate::gate_environment::gate_environment;
use crate::grant_warning::grant_warning;
use crate::halter_home::{profile_path, sessions_dir};
use crate::mcp_servers::{servers_for_a_new_session, with_servers};
use crate::model_catalog::Wanted;
use crate::note_proposals::note_proposals;
use crate::only_local::check_unless_at_the_terminal;
use crate::os_sandbox::{
    SandboxPlaces, checked_sandbox, clear_left_stand_ins, remove_session_temp, workspace_access,
};
use crate::outside_setup::outside_commands;
use crate::policy_file::check_policy;
use crate::price_list;
use crate::push_setup::push_for_a_new_session;
use crate::resume::who_answers;
use crate::reviewer_choice::{hidden_keys, or_one_to_switch_to, reviewer_warnings};
use crate::run::{profile, utc_day};
use crate::sandbox_choice::{sandbox_setting, unapplied_settings_warning};
use crate::session_hooks::{hooks_for_a_session, with_hooks};
use crate::show_setup::{Pages, show_for_a_new_session};
use crate::skills_setup::{FoundAndApproved, sandbox_with, skills_in};
use crate::stored_keys::readable_keys_warning;
use crate::view_setup::view_for_a_new_session;
use crate::web_search_setup::{AskingAboutSearch, web_tools_for_a_new_session, with_search};
use crate::when_asked_choice::{WhoAnswers, about_who_answers, refuses_unreadable};
use crate::yes_to_own_step::YesToOwnStep;
use crate::{NewSessionArgs, build_info};

/// A new session with everything it needs to start.
pub(crate) struct ReadyToStart {
    pub(crate) setup: SessionSetup<SystemClock>,
    pub(crate) model: Adapter,
    /// The reviewer, which answers under the setting `review` or once the user switches to it, or
    /// why there is none, as the end of a sentence.
    pub(crate) reviewer: Result<Reviewer<Adapter>, String>,
    /// What the user should know before the first prompt, a sentence or two each.
    pub(crate) notices: Vec<String>,
    /// The file the profile came from.
    pub(crate) profile_file: PathBuf,
    /// The credentials that its servers and its search get.
    pub(crate) credentials: Credentials,
    /// What the screen does with its pages, when it can show some.
    pub(crate) pages: Option<Pages>,
}

/// Gets a new session in `workspace` ready, or says why it can't start.
///
/// `when_asked` is the `--when-asked` flag, and `person` where a person can answer. This
/// reads files, starts programs to check the sandbox and may download a price list, so it can
/// take seconds, and it can't be called inside an async runtime's own thread. A session that can't
/// start leaves no folder behind.
pub(crate) fn ready_to_start(
    args: &NewSessionArgs,
    workspace: &Path,
    when_asked: Option<WhoAnswers>,
    person: PersonAt,
) -> Result<ReadyToStart, Outcome> {
    // A version 7 id starts with the time, so session folders list in the order they began.
    let session_id = Uuid::now_v7().to_string();
    let sessions_dir = sessions_dir(args.session_dir.clone()).map_err(Outcome::CannotRun)?;
    let ready = ready_as(
        &session_id,
        sessions_dir.clone(),
        args,
        workspace,
        when_asked,
        person,
    );
    if ready.is_err() {
        remove_session_temp(&sessions_dir, &session_id);
    }
    ready
}

/// Gets the new session `session_id` ready, whose folder will be in `sessions_dir`.
fn ready_as(
    session_id: &str,
    sessions_dir: PathBuf,
    args: &NewSessionArgs,
    workspace: &Path,
    when_asked: Option<WhoAnswers>,
    person: PersonAt,
) -> Result<ReadyToStart, Outcome> {
    let profile_file = profile_path(args.profile.clone()).map_err(Outcome::CannotRun)?;
    let workspace = absolute_workspace(workspace);
    clear_left_stand_ins(&workspace);
    let policy = check_policy(&workspace)?;
    let sandbox = sandbox_setting(args.sandbox, &policy)?;
    let now = SystemClock.now();
    let (profile, profile_defaults) = profile(
        &profile_file,
        args.model.clone(),
        args.base_url.clone(),
        &utc_day(now),
        Wanted::in_a_session(sandbox),
        |provider| price_list::newest_in_home(provider, now),
    )?;
    check_unless_at_the_terminal(policy.only_local, &profile.model, &person)?;
    let session = ForSession::of(session_id, sandbox);
    let model =
        Adapter::for_a_person(&profile.model, &session, &person).map_err(Outcome::CannotRun)?;
    let (who_answers, mut reviewer) = who_answers(when_asked, &policy, &session, &person, now)?;
    model.share_with(&mut reviewer)?;
    let skills = FoundAndApproved::in_workspace(&workspace, &policy);
    let credentials = Credentials::of_this_user();
    let places = SandboxPlaces {
        workspace: &workspace,
        sessions_dir: &sessions_dir,
        session_id,
        profile: &profile_file,
        workspace_access: workspace_access(args.read_only),
        may_have_skills: skills.any_approved(),
        may_have_pages: person == PersonAt::Terminal,
        credentials: &credentials,
    };
    let hidden_env = hidden_keys(profile.model.api_key_env.iter().cloned().collect(), &policy);
    let os_sandbox = checked_sandbox(sandbox, &places, &policy, &hidden_env, &args.granted)?;
    let fallback = reviewer.as_ref().map(|reviewer| reviewer.fallback);
    let in_sandbox = os_sandbox.as_ref();
    let mut added = added_tools(
        &policy,
        &places,
        in_sandbox,
        AskingAboutSearch::in_a_session(&person, who_answers, fallback),
        (&person, who_answers),
        &hidden_env,
    )?;
    let tools = explorer(&policy, &profile, &model, in_sandbox, &session, &person)?;
    added.tools.extend(tools);
    let list_for = |provider| price_list::newest_in_home(provider, now);
    added.take(advisor(&policy, &person, &utc_day(now), &session, list_for));
    let credential_files = find_credential_files(&workspace, MOST_ENTRIES_SEARCHED);
    let about_the_answers = about_who_answers(when_asked, &policy, &person);
    let mut notices = credential_warning(&credential_files, &workspace, &policy, sandbox);
    notices.extend(about_the_answers);
    notices.extend(unapplied_settings_warning(sandbox, &policy));
    notices.extend(readable_keys_warning(sandbox));
    notices.extend(reviewer_warnings(reviewer.as_ref(), &profile.model.id));
    let reviewer = or_one_to_switch_to(reviewer, &policy, &model, &session, &person, now);
    notices.extend(in_sandbox.map_or_else(Vec::new, |sandbox| grant_warning(sandbox.grants())));
    let (checkpoints, no_checkpoints) =
        checkpoint_setup(args.no_checkpoints, &policy, &workspace, in_sandbox);
    let (extensions, about_extensions) =
        extensions_setup(&workspace, &skills, in_sandbox, &sessions_dir, session_id);
    notices.extend(no_checkpoints.into_iter().chain(about_extensions));
    notices.extend(added.notices.iter().cloned());
    let setup = SessionSetup {
        refuses_unreadable: refuses_unreadable(when_asked),
        limits: args.caps.limits(&profile.model, &policy, &person),
        profile,
        workspace,
        sessions_dir,
        halter: build_info(),
        session_id: session_id.to_owned(),
        clock: SystemClock,
        profile_defaults,
        sandbox,
        when_asked: who_answers,
        policy,
        environment_names: environment_names(),
        gate_environment: gate_environment(),
        os_sandbox: sandbox_with(skills_in(extensions.as_ref()), os_sandbox),
        credential_files,
        checkpoints,
        extensions: added.listed_in(extensions),
        added_tools: added.tools,
        hooks: added.hooks,
        person,
        job_tool: true,
        check: None,
    };
    Ok(ReadyToStart {
        setup,
        model,
        reviewer,
        notices,
        profile_file,
        credentials,
        pages: added.pages,
    })
}

/// What a new session has beyond the shell and the edit tool, its skills and its notes.
pub(crate) struct Added {
    /// The MCP servers, for line 0.
    servers: Vec<OfferedServer>,
    /// The service behind the web tools, for line 0.
    search: Option<SearchService>,
    /// Every tool, for the session to call.
    pub(crate) tools: Vec<AddedTool>,
    /// The user's hooks, in the order they run.
    pub(crate) hooks: Vec<Hook>,
    /// What the user should know of them, a sentence or two each.
    pub(crate) notices: Vec<String>,
    /// What the screen does with the pages that the session shows, when it can show some.
    pages: Option<Pages>,
}

impl Added {
    /// Adds `tool` where there is one, or the sentence for the user about why it can't be used.
    fn take(&mut self, tool: Result<Option<AddedTool>, String>) {
        match tool {
            Ok(tool) => self.tools.extend(tool),
            Err(why) => self.notices.push(why),
        }
    }

    /// What line 0 lists, when `extensions` holds the skills and the notes.
    pub(crate) fn listed_in(&self, extensions: Option<Extensions>) -> Option<Extensions> {
        let extensions = with_servers(extensions, self.servers.clone());
        with_hooks(with_search(extensions, self.search), &self.hooks)
    }
}

/// The hooks and the tools for showing and copying files, of the MCP servers, of the web search and for
/// proposing notes that the session in these `places` gets, or why it can't start. A command outside the
/// sandbox never gets the variables named in `hidden_env`.
pub(crate) fn added_tools(
    policy: &Policy,
    places: &SandboxPlaces<'_>,
    sandbox: Option<&SessionSandbox>,
    asking: AskingAboutSearch,
    (person, when_asked): (&PersonAt, WhenAsked),
    hidden_env: &[String],
) -> Result<Added, Outcome> {
    let SandboxPlaces {
        workspace,
        sessions_dir,
        session_id,
        credentials,
        ..
    } = *places;
    let session_folder = sessions_dir.join(session_id);
    let hooks = hooks_for_a_session(policy, sandbox)?;
    let servers = servers_for_a_new_session(policy, sandbox, credentials)?;
    let web = web_tools_for_a_new_session(policy, sandbox, credentials, asking)?;
    let proposals = note_proposals(policy, workspace, sandbox, session_id, person);
    let yes = YesToOwnStep::in_a_session(person, when_asked);
    let copy = copy_for_a_new_session(sandbox, workspace, &session_folder, yes);
    let brew = brew_for_a_new_session(sandbox, sessions_dir, yes);
    let push = push_for_a_new_session(policy, &servers.offered, sandbox, credentials, yes);
    let places = (workspace, sessions_dir);
    let outside = outside_commands(policy, sandbox, when_asked, places, hidden_env);
    let view = view_for_a_new_session(policy, sandbox, workspace, &session_folder)?.into_iter();
    let (show, pages) = show_for_a_new_session(sandbox, workspace, &session_folder).unzip();
    let tools = view
        .chain(show)
        .chain(copy)
        .chain(push)
        .chain(outside.tool)
        .chain(servers.tools)
        .chain(web.tools)
        .chain(proposals);
    let mut added = Added {
        servers: servers.offered,
        search: web.service,
        tools: tools.collect(),
        hooks,
        notices: [servers.notices, web.notices, Vec::from_iter(outside.notice)].concat(),
        pages,
    };
    added.take(brew);
    Ok(added)
}

/// The workspace with its links followed, as a session's first line has it. One that can't be
/// followed stays as given, and starting the session then says what is wrong with it.
pub(crate) fn absolute_workspace(workspace: &Path) -> PathBuf {
    workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf())
}
