//! `halter resume`: carries on a stopped session, or gives it its next prompt.

use std::path::Path;

use halter_core::approval::Decision;
use halter_core::clock::SystemClock;
use halter_core::event::Entry;
use halter_core::manifest::Manifest;
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::resume::{ResumeDecision, ResumeSetup, StoppedSession, resume as resume_session};
use halter_core::sandbox::file_rules::WorkspaceAccess;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox_setting::SandboxSetting;

use crate::adapter::Adapter;
use crate::drive::run_session;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::gate_environment::gate_environment;
use crate::grant_warning::warn_of_grants;
use crate::halter_home::{profile_path, sessions_dir};
use crate::os_sandbox::{SandboxPlaces, checked_sandbox, remove_session_temp};
use crate::policy_file::check_policy;
use crate::price_list;
use crate::prompt_text::read_prompt;
use crate::reviewer_choice::{fallback, hidden_keys, reviewer, warn_of_same_model};
use crate::run::utc_day;
use crate::when_asked_choice::{Answering, warn_of_allow, when_asked_setting};
use crate::{ResumeArgs, build_info};
use halter_core::clock::Clock;

/// Resumes a session with the model its record names, and says how the prompt ended.
pub(crate) fn resume(args: ResumeArgs) -> Outcome {
    match try_resume(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_resume(args: ResumeArgs) -> Result<Outcome, Outcome> {
    let prompt = args.prompt.as_deref().map(read_prompt).transpose()?;
    let limits = args.common.caps.limits();
    let sessions_dir = sessions_dir(args.common.session_dir).map_err(Outcome::CannotRun)?;
    let prepared = prepare_before_opening(&sessions_dir, &args.session_id, &args.grant)?;
    let now = SystemClock.now();
    let who_answers = |policy: &Policy| {
        let when_asked = when_asked_setting(args.when_asked, policy, Answering::Later)?;
        let reviewer = reviewer(
            when_asked,
            policy,
            fallback(args.when_asked, Answering::Later),
            &utc_day(now),
            |provider| price_list::newest_in_home(provider, now),
        )?;
        Ok::<_, Outcome>((when_asked, reviewer))
    };
    // Settled before the record is opened when it can be, since opening cuts a torn last line
    // and a resume refused after that leaves no line that says so.
    let answering = match &prepared {
        Some((policy, _)) => Some(who_answers(policy)?),
        None => None,
    };
    let stopped = StoppedSession::open(&sessions_dir, &args.session_id).map_err(Outcome::from)?;
    let (policy, os_sandbox) = match prepared {
        Some(prepared) => prepared,
        None => prepare(stopped.manifest(), &sessions_dir, &args.grant)?,
    };
    let (when_asked, reviewer) = match answering {
        Some(answering) => answering,
        None => who_answers(&policy)?,
    };
    let sandbox = stopped
        .manifest()
        .boundary
        .as_ref()
        .map_or(SandboxSetting::Outside, |boundary| boundary.sandbox);
    warn_of_allow(when_asked, sandbox);
    if let Some(sandbox) = &os_sandbox {
        warn_of_grants(sandbox.grants());
    }
    // The model and its endpoint come from the record, so the session carries on as it began.
    let model = Adapter::new(&stopped.manifest().profile.model).map_err(Outcome::CannotRun)?;
    warn_of_same_model(reviewer.as_ref(), &stopped.manifest().profile.model.id);
    let setup = ResumeSetup {
        limits,
        halter: build_info(),
        clock: SystemClock,
        when_asked,
        policy,
        environment_names: environment_names(),
        gate_environment: gate_environment(),
        os_sandbox,
        decision: resume_decision(args.allow, args.refuse),
    };
    let earlier = stopped.lines().to_vec();
    let session_id = args.session_id;
    let outcome = run_session(
        || resume_session(stopped, setup, prompt, model, reviewer),
        args.common.output,
        earlier,
    );
    remove_session_temp(&session_id);
    Ok(outcome)
}

/// The decision `--allow` or `--refuse` gives, which clap lets only one of them give.
fn resume_decision(allow: Option<String>, refuse: Option<String>) -> Option<ResumeDecision> {
    let decide = |call_id, decision| ResumeDecision { call_id, decision };
    allow
        .map(|call_id| decide(call_id, Decision::Allowed))
        .or_else(|| refuse.map(|call_id| decide(call_id, Decision::Refused)))
}

/// The policy for the session's workspace, and the checked sandbox with the credentials named
/// in `granted` when line 0 records the `os` setting. The setting is line 0's, whatever the policy now says, so a session never
/// leaves its sandbox part way.
fn prepare(
    manifest: &Manifest,
    sessions_dir: &Path,
    granted: &[String],
) -> Result<(Policy, Option<SessionSandbox>), Outcome> {
    check_granted_at_start(manifest, granted)?;
    let policy = check_policy(Path::new(&manifest.workspace))?;
    let setting = manifest
        .boundary
        .as_ref()
        .map_or(SandboxSetting::Outside, |boundary| boundary.sandbox);
    // The profile was read when the session began. Its usual place is kept out of the writable
    // folders all the same, since the next session reads it.
    let profile = profile_path(None).map_err(Outcome::CannotRun)?;
    let places = SandboxPlaces {
        workspace: Path::new(&manifest.workspace),
        sessions_dir,
        session_id: &manifest.session_id,
        profile: &profile,
        workspace_access: if manifest
            .boundary
            .as_ref()
            .is_some_and(|boundary| boundary.read_only)
        {
            WorkspaceAccess::ReadOnly
        } else {
            WorkspaceAccess::Writable
        },
    };
    let hidden_env = hidden_keys(manifest.profile.model.api_key_env.as_ref(), &policy);
    let sandbox = checked_sandbox(setting, &places, &policy, &hidden_env, granted)?;
    Ok((policy, sandbox))
}

/// Refuses a `--grant` name the session did not start with. The system prompt in line 0 names
/// the credentials the model may ask for, and the record must show every credential a session
/// held, so a resume may keep some of them but add none.
fn check_granted_at_start(manifest: &Manifest, granted: &[String]) -> Result<(), Outcome> {
    let at_start = manifest
        .boundary
        .as_ref()
        .map_or(&[][..], |boundary| boundary.environment.granted.as_slice());
    match granted.iter().find(|name| !at_start.contains(name)) {
        Some(name) => Err(Outcome::CannotRun(format!(
            "--grant {name}: the session did not start with this credential, and a resume can \
             only keep credentials granted at the start"
        ))),
        None => Ok(()),
    }
}

/// Reads the policy for the session's workspace and checks its sandbox before the record is
/// opened, since opening it cuts a torn last line, and a resume refused after that would leave
/// no line that says so. None when the record cannot be read yet.
fn prepare_before_opening(
    sessions_dir: &Path,
    session_id: &str,
    granted: &[String],
) -> Result<Option<(Policy, Option<SessionSandbox>)>, Outcome> {
    // Reading takes no lock and changes nothing. A record that cannot be read here cannot be
    // opened either, and the open that follows reports why.
    let Ok(lines) = read_lines(sessions_dir, session_id) else {
        return Ok(None);
    };
    if let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) {
        return prepare(manifest, sessions_dir, granted).map(Some);
    }
    Ok(None)
}
