//! `halter resume`: carries on a stopped session, or gives it its next prompt.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use halter_core::added_tool::AddedTool;
use halter_core::approval::Decision;
use halter_core::changed_profile::{key_variables, profile_now};
use halter_core::clock::SystemClock;
use halter_core::event::{Entry, Line};
use halter_core::extensions::{OfferedServer, OfferedSkill};
use halter_core::manifest::Manifest;
use halter_core::page_store::PAGES_VARIABLE;
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::resume::{ResumeDecision, ResumeSetup, StoppedSession, resume as resume_session};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::session_list::cut_off;
use halter_core::skills::SKILLS_VARIABLE;
use halter_core::when_asked::WhenAsked;
use jiff::Timestamp;

use halter_core::more_tools::MoreTools;
use halter_core::reviewer::Reviewer;
use halter_core::run_outside::RUN_OUTSIDE;

use crate::adapter::{Adapter, ForSession};
use crate::additions::{Addition, given};
use crate::advisor_setup::advisor_for_a_resume;
use crate::brew_setup::brew_for_a_resume;
use crate::checkpoint_setup::{checkpoint_setup, warn_of_no_checkpoints};
use crate::copy_setup::copy_for_a_resume;
use crate::credentials::Credentials;
use crate::drive::run_session;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::explorer_setup::explorer_for_a_resume;
use crate::gate_environment::gate_environment;
use crate::grant_warning::{grant_warning, unhidden_warning, warn_of_grants, warn_of_unhidden};
use crate::granted_keys::GrantedKeys;
use crate::halter_home::{profile_path, sessions_dir};
use crate::mcp_servers::servers_for_a_resume;
use crate::note_proposals::note_proposals_for_a_resume;
use crate::only_local::check_unless_at_the_terminal;
use crate::os_sandbox::{
    SandboxPlaces, checked_sandbox, clear_left_stand_ins, hiding_the_grants_of, make_session_temp,
    remove_session_temp, workspace_access,
};
use crate::outside_setup::outside_commands;
use crate::policy_file::check_policy;
use crate::price_list;
use crate::prompt_text::read_prompt;
use crate::push_setup::push_for_a_resume;
use crate::resumed_skills::{ResumedSkills, skills_for_a_resume};
use crate::reviewer_choice::{
    fallback, hidden_keys, or_one_to_switch_to, reviewer, reviewer_warnings, warn_about_reviewer,
    words_count,
};
use crate::run::utc_day;
use crate::sandbox_choice::{setting_of, unapplied_settings_warning, warn_of_unapplied_settings};
use crate::session_hooks::hooks_for_a_session;
use crate::show_setup::{Pages, show_for_a_resume};
use crate::skill_commands::offered_skills;
use crate::start_warnings::warn_before_the_start;
use crate::stored_keys::readable_keys_warning;
use crate::ui::page_browser::PageBrowser;
use crate::view_setup::view_for_a_resume;
use crate::web_search_setup::{AskingAboutSearch, web_tools_for_a_resume};
use crate::when_asked_choice::{
    WhoAnswers, about_who_answers, refuses_unreadable, warn_of_unasked, when_asked_setting,
};
use crate::yes_to_own_step::YesToOwnStep;
use crate::{CapArgs, ResumeArgs, build_info};
use halter_core::clock::Clock;

/// Resumes a session with the model its record names, and says how the prompt ended.
pub(crate) fn resume(args: ResumeArgs) -> Outcome {
    match try_resume(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_resume(args: ResumeArgs) -> Result<Outcome, Outcome> {
    let prompt = args.prompt.as_deref().map(read_prompt).transpose()?;
    let sessions_dir = sessions_dir(args.common.session_dir).map_err(Outcome::CannotRun)?;
    let ReadyToResume {
        stopped,
        mut setup,
        model,
        reviewer,
        no_checkpoints,
        flag,
        extension_notices,
        credentials: _,
        pages: _,
    } = get_ready(
        &sessions_dir,
        AskedOfAResume {
            session_id: &args.session_id,
            granted: &args.granted,
            additions: &BTreeSet::new(),
            when_asked: args.who_answers.given(),
            person: PersonAt::Nowhere,
            decision: resume_decision(args.allow, args.refuse),
            no_checkpoints: args.no_checkpoints,
            caps: &args.common.caps,
            page_browser: None,
        },
    )?;
    setup.check = args.common.check;
    let sandbox = recorded_sandbox(stopped.manifest());
    warn_of_unasked(setup.when_asked, sandbox);
    let about_the_answers = about_who_answers(flag, &setup.policy, &setup.person);
    warn_before_the_start(about_the_answers.as_slice());
    warn_of_unapplied_settings(sandbox, &setup.policy);
    warn_before_the_start(readable_keys_warning(sandbox).as_slice());
    if let Some(sandbox) = &setup.os_sandbox {
        warn_of_grants(sandbox.grants());
        warn_of_unhidden(stopped.manifest(), sandbox.grants());
    }
    warn_of_no_checkpoints(no_checkpoints);
    warn_before_the_start(&extension_notices);
    warn_about_reviewer(reviewer.as_ref().ok(), &stopped.manifest().profile.model.id);
    let earlier = stopped.lines().to_vec();
    let session_id = args.session_id;
    let outcome = run_session(
        || resume_session(stopped, setup, prompt, model, reviewer.ok()),
        args.common.output,
        earlier,
    );
    remove_session_temp(&sessions_dir, &session_id);
    Ok(outcome)
}

/// A stopped session with everything a process needs to take it over.
pub(crate) struct ReadyToResume {
    /// The session, its record open and locked.
    pub(crate) stopped: StoppedSession,
    /// The setup it carries on with.
    pub(crate) setup: ResumeSetup<SystemClock>,
    /// The model its record names.
    pub(crate) model: Adapter,
    /// The reviewer, which answers under the setting `review` or once the user switches to it, or
    /// why there is none, as the end of a sentence.
    pub(crate) reviewer: Result<Reviewer<Adapter>, String>,
    /// The warning for the user when no checkpoints are taken and that is not their choice.
    pub(crate) no_checkpoints: Option<String>,
    /// What the command's flags say about who answers.
    pub(crate) flag: Option<WhoAnswers>,
    /// A sentence for the user about each extension of the session that is off now.
    pub(crate) extension_notices: Vec<String>,
    /// The credentials that its servers and its search get.
    pub(crate) credentials: Credentials,
    /// What the screen does with its pages, when it can show some.
    pub(crate) pages: Option<Pages>,
}

impl ReadyToResume {
    fn about_who_answers(&self) -> Option<String> {
        about_who_answers(self.flag, &self.setup.policy, &self.setup.person)
    }

    /// What the user should know before the session carries on, a sentence or two each.
    pub(crate) fn start_notices(&self) -> Vec<String> {
        let manifest = self.stopped.manifest();
        let unapplied = unapplied_settings_warning(recorded_sandbox(manifest), &self.setup.policy);
        let mut notices = Vec::from_iter(self.about_who_answers());
        notices.extend(unapplied);
        notices.extend(readable_keys_warning(recorded_sandbox(manifest)));
        let answers = self.setup.when_asked == WhenAsked::Review;
        let reviewer = self.reviewer.as_ref().ok().filter(|_| answers);
        notices.extend(reviewer_warnings(reviewer, &manifest.profile.model.id));
        if let Some(sandbox) = &self.setup.os_sandbox {
            notices.extend(grant_warning(sandbox.grants()));
            notices.extend(unhidden_warning(manifest, sandbox.grants()));
        }
        notices.extend(self.no_checkpoints.clone());
        notices.extend_from_slice(&self.extension_notices);
        notices
    }

    /// The skills its commands can still read.
    pub(crate) fn offered_skills(&self) -> Vec<OfferedSkill> {
        let usable = self.setup.skills.clone();
        usable.unwrap_or_else(|| offered_skills(self.stopped.manifest().extensions.as_ref()))
    }
}

/// What the user asks of the process that takes a session over.
pub(crate) struct AskedOfAResume<'a> {
    /// The session.
    pub(crate) session_id: &'a str,
    /// The names of the credentials its commands may use, each of which it began with.
    pub(crate) granted: &'a GrantedKeys,
    /// What the user has turned on for it since, and it goes without so far.
    pub(crate) additions: &'a BTreeSet<Addition>,
    /// The flag `--when-asked`.
    pub(crate) when_asked: Option<WhoAnswers>,
    /// Where somebody answers questions while it runs, if anywhere.
    pub(crate) person: PersonAt,
    /// The answer to the question the session waits on, if one was given.
    pub(crate) decision: Option<ResumeDecision>,
    /// The flag `--no-checkpoints`.
    pub(crate) no_checkpoints: bool,
    /// The flags that set its caps.
    pub(crate) caps: &'a CapArgs,
    /// What opens its pages already, when this Halter opens it again.
    pub(crate) page_browser: Option<Arc<PageBrowser>>,
}

/// Opens the session and checks all it needs to carry on from here: the policy read again, the
/// sandbox its first line names, credentials it started with and who answers.
///
/// Everything that can be refused is refused before the record is opened when it can be, since
/// opening cuts a torn last line and a resume refused after that leaves no line that says so.
/// A refused resume leaves no temporary folder behind either, unless a prompt that was cut off
/// may need it.
pub(crate) fn get_ready(
    sessions_dir: &Path,
    asked: AskedOfAResume,
) -> Result<ReadyToResume, Outcome> {
    let session_id = asked.session_id;
    let ready = open_and_check(sessions_dir, asked);
    // A session that is not in this folder can be one of another folder, which may run right now.
    if ready.is_err() && read_lines(sessions_dir, session_id).is_ok_and(|lines| !cut_off(&lines)) {
        remove_session_temp(sessions_dir, session_id);
    }
    ready
}

/// Opens the session and checks all it needs, as [`get_ready`] says.
fn open_and_check(sessions_dir: &Path, asked: AskedOfAResume) -> Result<ReadyToResume, Outcome> {
    let (session_id, granted) = (asked.session_id, asked.granted);
    let person = asked.person.clone();
    let credentials = Credentials::of_this_user();
    let prepare_to_run = prepare_where(person.clone(), &credentials);
    let prepared = prepare_before_opening(sessions_dir, session_id, granted, &prepare_to_run)?;
    let who_answers = |policy: &Policy, sandbox: Option<&SessionSandbox>| {
        let session = ForSession::of(session_id, setting_of(sandbox));
        who_answers(
            asked.when_asked,
            policy,
            &session,
            &person,
            SystemClock.now(),
        )
    };
    let (who, hooks) = match &prepared {
        Some((policy, sandbox)) => (
            Some(who_answers(policy, sandbox.as_ref())?),
            Some(hooks_for_a_session(policy, sandbox.as_ref())?),
        ),
        None => (None, None),
    };
    let (mut stopped, policy, skills, os_sandbox) =
        open_with(prepared, sessions_dir, session_id, |stopped| {
            prepare_to_run(stopped.manifest(), stopped.lines(), sessions_dir, granted)
        })?;
    drop(prepare_to_run);
    let sandbox = os_sandbox.as_ref();
    let (when_asked, reviewer) = who.map_or_else(|| who_answers(&policy, sandbox), Ok)?;
    let hooks = hooks.map_or_else(|| hooks_for_a_session(&policy, sandbox), Ok)?;
    let (model, reviewer) = both_models(stopped.manifest(), &policy, sandbox, &person, reviewer)?;
    let workspace = Path::new(&stopped.manifest().workspace);
    let (checkpoints, no_checkpoints) =
        checkpoint_setup(asked.no_checkpoints, &policy, workspace, sandbox);
    let servers = servers_for_a_resume(&policy, sandbox, &credentials, stopped.manifest());
    let fallback = reviewer.as_ref().ok().map(|reviewer| reviewer.fallback);
    let web = web_tools_for_a_resume(
        &policy,
        sandbox,
        &credentials,
        &stopped,
        AskingAboutSearch::in_a_session(&person, when_asked, fallback),
        asked.decision.as_ref(),
    );
    let own = own_tools(
        (&policy, &credentials, &servers.offered),
        sandbox,
        &stopped,
        &model,
        sessions_dir,
        (&asked, when_asked),
    )?;
    let mut added = given(
        asked.additions,
        &policy,
        sandbox,
        &credentials,
        &mut stopped,
        &model,
        &person,
    )?;
    let mut setup = ResumeSetup {
        refuses_unreadable: refuses_unreadable(asked.when_asked),
        limits: asked
            .caps
            .limits(&stopped.manifest().profile.model, &policy, &person),
        halter: build_info(),
        clock: SystemClock,
        when_asked,
        policy,
        environment_names: environment_names(),
        gate_environment: gate_environment(),
        os_sandbox,
        // As the session itself takes it, so that a screen says the same.
        checkpoints: checkpoints.for_a_record_of(stopped.manifest().schema_version),
        person,
        decision: asked.decision,
        check: None,
        skills: skills.usable,
        added_tools: [servers.tools, web.tools, own.tools, added.tools].concat(),
        hooks,
    };
    (added.notices).extend(take_outside(&mut setup, &mut stopped, sessions_dir)?);
    let notices = [
        skills.notices,
        servers.notices,
        web.notices,
        own.notices,
        added.notices,
    ];
    Ok(ReadyToResume {
        stopped,
        setup,
        model,
        reviewer,
        no_checkpoints,
        flag: asked.when_asked,
        extension_notices: notices.concat(),
        credentials,
        pages: own.pages,
    })
}

/// Gives the session `stopped` the tool that runs a failed command again outside the sandbox when it goes
/// on with `setup` in the mode bypass, and returns what to tell the user of it. A session that began in
/// another mode has it offered to its model here.
fn take_outside(
    setup: &mut ResumeSetup<SystemClock>,
    stopped: &mut StoppedSession,
    sessions_dir: &Path,
) -> Result<Option<String>, Outcome> {
    let (policy, sandbox) = (&setup.policy, setup.os_sandbox.as_ref());
    let hidden = hidden_keys(key_variables(stopped.lines()), policy);
    let places = (Path::new(&stopped.manifest().workspace), sessions_dir);
    let outside = outside_commands(policy, sandbox, setup.when_asked, places, &hidden);
    if let Some(tool) = outside.tool {
        let mut offered = stopped.manifest().tools.iter();
        if offered.all(|spec| spec.name != RUN_OUTSIDE) {
            let more = MoreTools {
                specs: vec![tool.spec.clone()],
                ..MoreTools::default()
            };
            stopped.offer(more, SystemClock.now())?;
        }
        setup.added_tools.push(tool);
    }
    Ok(outside.notice)
}

/// Opens the session with what was `prepared` for it, or else with what `prepare` makes once it is
/// open. Returns it with its policy, its skills and its sandbox.
fn open_with(
    prepared: Option<Prepared>,
    sessions_dir: &Path,
    session_id: &str,
    prepare: impl FnOnce(&StoppedSession) -> Result<Prepared, Outcome>,
) -> Result<
    (
        StoppedSession,
        Policy,
        ResumedSkills,
        Option<SessionSandbox>,
    ),
    Outcome,
> {
    let stopped = StoppedSession::open(sessions_dir, session_id).map_err(Outcome::from)?;
    let (policy, os_sandbox) = match prepared {
        Some(prepared) => prepared,
        None => prepare(&stopped)?,
    };
    let (skills, os_sandbox) = skills_for_a_resume(&stopped, &policy, sessions_dir, os_sandbox)
        .map_err(Outcome::CannotRun)?;
    // A Halter that was closing the session can have removed the folder after the sandbox was
    // checked and before the record was locked.
    if os_sandbox.is_some() {
        make_session_temp(session_id)?;
    }
    Ok((stopped, policy, skills, os_sandbox))
}

/// What does as [`prepare`] does for a session that goes on. It fails when the policy allows only
/// models that run on this machine, the session is on another and `person` can't pick one.
fn prepare_where(
    person: PersonAt,
    credentials: &Credentials,
) -> impl Fn(&Manifest, &[Line], &Path, &GrantedKeys) -> Result<Prepared, Outcome> {
    move |manifest, lines, sessions_dir, granted| {
        let prepared = prepare(manifest, lines, sessions_dir, granted, credentials)?;
        if let Some(profile) = profile_now(lines) {
            check_unless_at_the_terminal(prepared.0.only_local, &profile.model, &person)?;
        }
        Ok(prepared)
    }
}

/// The model that line 0 names, at the endpoint it names, so the session carries on as it began,
/// with what [`or_one_to_switch_to`] gives for `reviewer`. The two share one model when both go by
/// one file.
fn both_models(
    manifest: &Manifest,
    policy: &Policy,
    sandbox: Option<&SessionSandbox>,
    person: &PersonAt,
    mut reviewer: Option<Reviewer<Adapter>>,
) -> Result<(Adapter, Result<Reviewer<Adapter>, String>), Outcome> {
    let session = ForSession::of(&manifest.session_id, setting_of(sandbox));
    let model = Adapter::for_a_person(&manifest.profile.model, &session, person)
        .map_err(Outcome::CannotRun)?;
    model.share_with(&mut reviewer)?;
    let now = SystemClock.now();
    let reviewer = or_one_to_switch_to(reviewer, policy, &model, &session, person, now);
    Ok((model, reviewer))
}

/// Halter's own tools, but for those of the web.
struct OwnTools {
    /// The ones that the session can still use.
    tools: Vec<AddedTool>,
    /// Why it goes on without one that the user may miss.
    notices: Vec<String>,
    /// What the screen does with the pages that the session shows, when it can show some.
    pages: Option<Pages>,
}

/// Halter's own tools for the session `stopped`, by the policy as it is now, the servers that are
/// `offered` to it and what was `asked`.
fn own_tools(
    (policy, credentials, offered): (&Policy, &Credentials, &[OfferedServer]),
    sandbox: Option<&SessionSandbox>,
    stopped: &StoppedSession,
    model: &Adapter,
    sessions_dir: &Path,
    (asked, when_asked): (&AskedOfAResume, WhenAsked),
) -> Result<OwnTools, Outcome> {
    let (manifest, person) = (stopped.manifest(), &asked.person);
    let session_id = &manifest.session_id;
    let folder = sessions_dir.join(session_id);
    let view = view_for_a_resume(policy, sandbox, manifest, &folder)?;
    let proposals = note_proposals_for_a_resume(policy, sandbox, manifest, session_id, person);
    let explorer = explorer_for_a_resume(policy, manifest, model, sandbox, person)?;
    let session = ForSession::of(session_id, setting_of(sandbox));
    let now = SystemClock.now();
    let advisor = advisor_for_a_resume(policy, manifest, &session, person, now);
    let (advisor, no_advisor) = match advisor {
        Ok(advisor) => (advisor, None),
        Err(why) => (None, Some(why)),
    };
    let show = show_for_a_resume(
        sandbox,
        manifest,
        &folder,
        person,
        asked.page_browser.clone(),
    );
    let (show, pages) = show.unzip();
    let decision = asked.decision.as_ref();
    let yes = YesToOwnStep::in_a_session(person, when_asked);
    let copy = copy_for_a_resume(sandbox, stopped, &folder, yes, decision);
    let brew = brew_for_a_resume(sandbox, stopped, sessions_dir, yes, decision);
    let (brew, no_brew) = match brew {
        Ok(brew) => (brew, None),
        Err(why) => (None, Some(why)),
    };
    let push = push_for_a_resume(
        (policy, offered),
        sandbox,
        credentials,
        stopped,
        yes,
        decision,
    );
    let tools = view
        .into_iter()
        .chain(show)
        .chain(copy)
        .chain(brew)
        .chain(push)
        .chain(proposals)
        .chain(explorer);
    Ok(OwnTools {
        tools: tools.chain(advisor).collect(),
        notices: no_advisor.into_iter().chain(no_brew).collect(),
        pages,
    })
}

/// Who answers the calls that need a decision: the setting that `when_asked` or else `policy` gives
/// where `person` is, and the reviewer model when it is one.
pub(crate) fn who_answers(
    when_asked: Option<WhoAnswers>,
    policy: &Policy,
    session: &ForSession<'_>,
    person: &PersonAt,
    now: Timestamp,
) -> Result<(WhenAsked, Option<Reviewer<Adapter>>), Outcome> {
    let setting = when_asked_setting(when_asked, policy, person)?;
    let reviewer = reviewer(
        setting,
        policy,
        fallback(when_asked, person),
        &utc_day(now),
        session,
        |provider| price_list::newest_in_home(provider, now),
    )?;
    let words_count = words_count(when_asked);
    let reviewer = reviewer.map(|reviewer| Reviewer {
        words_count,
        ..reviewer
    });
    Ok((setting, reviewer))
}

/// The decision `--allow` or `--refuse` gives, which clap lets only one of them give.
fn resume_decision(allow: Option<String>, refuse: Option<String>) -> Option<ResumeDecision> {
    let decide = |call_id, decision| ResumeDecision { call_id, decision };
    allow
        .map(|call_id| decide(call_id, Decision::Allowed))
        .or_else(|| refuse.map(|call_id| decide(call_id, Decision::Refused)))
}

/// The sandbox setting that the session's first line names. One written before the setting
/// existed ran with none.
pub(crate) fn recorded_sandbox(manifest: &Manifest) -> SandboxSetting {
    manifest
        .boundary
        .as_ref()
        .map_or(SandboxSetting::Outside, |boundary| boundary.sandbox)
}

/// The policy that a session goes by, and its sandbox when it has one.
pub(crate) type Prepared = (Policy, Option<SessionSandbox>);

/// The policy for the session's workspace, and the checked sandbox with the credentials named
/// in `granted` when line 0 records the `os` setting. The setting is line 0's, whatever the policy
/// now says, so a session never leaves its sandbox part way. `lines` are the session's record, and
/// no command sees a key variable of any model in it.
pub(crate) fn prepare(
    manifest: &Manifest,
    lines: &[Line],
    sessions_dir: &Path,
    granted: &GrantedKeys,
    credentials: &Credentials,
) -> Result<Prepared, Outcome> {
    check_granted_at_start(manifest, granted)?;
    let workspace = Path::new(&manifest.workspace);
    clear_left_stand_ins(workspace);
    let policy = check_policy(workspace)?;
    let setting = recorded_sandbox(manifest);
    // The profile was read when the session began. Its usual place is kept out of the writable
    // folders all the same, since the next session reads it.
    let profile = profile_path(None).map_err(Outcome::CannotRun)?;
    // As the session began, when its model can have been told of a folder and been given none.
    let was_given = |variable: &str| {
        manifest.boundary.as_ref().is_some_and(|boundary| {
            let mut passed = boundary.environment.passed.iter();
            passed.any(|name| name == variable)
        })
    };
    let places = SandboxPlaces {
        workspace: Path::new(&manifest.workspace),
        sessions_dir,
        session_id: &manifest.session_id,
        profile: &profile,
        workspace_access: workspace_access(
            manifest
                .boundary
                .as_ref()
                .is_some_and(|boundary| boundary.read_only),
        ),
        may_have_skills: was_given(SKILLS_VARIABLE),
        may_have_pages: was_given(PAGES_VARIABLE),
        credentials,
    };
    if setting == SandboxSetting::Os {
        check_workspace_is_in_its_place(places.workspace)?;
    }
    let hidden_env = hidden_keys(key_variables(lines), &policy);
    let sandbox = checked_sandbox(setting, &places, &policy, &hidden_env, granted)?;
    let sandbox =
        sandbox.map(|sandbox| hiding_the_grants_of(manifest, sandbox, &policy, credentials));
    Ok((policy, sandbox))
}

/// Refuses a workspace that now leads to another folder. Line 0 names it with no link in its
/// path, so a command of a session in a folder above can have put one there, and this session's
/// commands could then write whatever it points at.
pub(crate) fn check_workspace_is_in_its_place(workspace: &Path) -> Result<(), Outcome> {
    let problem = match workspace.canonicalize() {
        Ok(real) if real == workspace => return Ok(()),
        // A missing workspace is reported when the session is opened.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(real) => format!(
            "now leads to {}: put the folder back to carry on",
            real.display()
        ),
        Err(error) => format!("cannot be looked at: {error}"),
    };
    Err(Outcome::CannotRun(format!(
        "the session's workspace {} {problem}",
        workspace.display()
    )))
}

/// Refuses a `--grant` or `--hand-over` name the session did not start with, or started with the
/// other way. The system prompt in line 0 names the credentials the model may ask for and says which
/// of them have a stand-in, and the record must show every credential a session held, so a resume may
/// keep some of them but add none.
fn check_granted_at_start(manifest: &Manifest, granted: &GrantedKeys) -> Result<(), Outcome> {
    let at_start = GrantedKeys::at_start(manifest);
    let ways = [
        ("--grant", &granted.grant, &at_start.grant),
        ("--hand-over", &granted.hand_over, &at_start.hand_over),
    ];
    for (flag, named, same_way) in ways {
        let Some(name) = named.iter().find(|name| !same_way.contains(name)) else {
            continue;
        };
        let problem = if at_start.names().contains(name) {
            let other = if flag == "--grant" {
                "--hand-over"
            } else {
                "--grant"
            };
            format!(
                "the session started with {other} {name}, and a resume can't change whether \
                 commands get a stand-in or the key itself; use {other} {name}, or start a new session"
            )
        } else {
            "the session did not start with this credential, and a resume can only keep credentials \
             granted at the start"
                .to_owned()
        };
        return Err(Outcome::CannotRun(format!("{flag} {name}: {problem}")));
    }
    Ok(())
}

/// Reads the policy for the session's workspace and checks its sandbox with `prepare` before the
/// record is opened, since opening it cuts a torn last line, and a resume refused after that would leave
/// no line that says so. None when the record cannot be read yet.
pub(crate) fn prepare_before_opening(
    sessions_dir: &Path,
    session_id: &str,
    granted: &GrantedKeys,
    prepare: impl FnOnce(&Manifest, &[Line], &Path, &GrantedKeys) -> Result<Prepared, Outcome>,
) -> Result<Option<Prepared>, Outcome> {
    // Reading takes no lock and changes nothing. A record that cannot be read here cannot be
    // opened either, and the open that follows reports why.
    let Ok(lines) = read_lines(sessions_dir, session_id) else {
        return Ok(None);
    };
    if let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) {
        return prepare(manifest, &lines, sessions_dir, granted).map(Some);
    }
    Ok(None)
}
