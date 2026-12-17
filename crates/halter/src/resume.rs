//! `halter resume`: carries on a stopped session, or gives it its next prompt.

use std::path::Path;

use halter_core::clock::SystemClock;
use halter_core::event::Entry;
<<<<<<< HEAD
use halter_core::manifest::Manifest;
=======
>>>>>>> origin/main
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::resume::{ResumeSetup, StoppedSession, resume as resume_session};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox_setting::SandboxSetting;

use crate::adapter::Adapter;
use crate::drive::run_session;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::halter_home::{profile_path, sessions_dir};
use crate::os_sandbox::{SandboxPlaces, checked_sandbox, remove_session_temp};
use crate::policy_file::check_policy;
use crate::prompt_text::read_prompt;
use crate::{ResumeArgs, build_info};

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
<<<<<<< HEAD
    let prepared = prepare_before_opening(&sessions_dir, &args.session_id)?;
    let stopped = StoppedSession::open(&sessions_dir, &args.session_id).map_err(Outcome::from)?;
    let (policy, os_sandbox) = match prepared {
        Some(prepared) => prepared,
        None => prepare(stopped.manifest(), &sessions_dir)?,
=======
    let policy = policy_before_opening(&sessions_dir, &args.session_id)?;
    let stopped = StoppedSession::open(&sessions_dir, &args.session_id).map_err(Outcome::from)?;
    let policy = match policy {
        Some(policy) => policy,
        None => check_policy(Path::new(&stopped.manifest().workspace))?,
>>>>>>> origin/main
    };
    // The model and its endpoint come from the record, so the session carries on as it began.
    let model = Adapter::new(&stopped.manifest().profile.model).map_err(Outcome::CannotRun)?;
    let setup = ResumeSetup {
        limits,
        halter: build_info(),
        clock: SystemClock,
        policy,
        environment_names: environment_names(),
<<<<<<< HEAD
        os_sandbox,
=======
>>>>>>> origin/main
    };
    let earlier = stopped.lines().to_vec();
    let session_id = args.session_id;
    let outcome = run_session(
        || resume_session(stopped, setup, prompt, model),
        args.common.output,
        earlier,
    );
    remove_session_temp(&session_id);
    Ok(outcome)
}

<<<<<<< HEAD
/// The policy for the session's workspace, and the checked sandbox when line 0 records the
/// `os` setting. The setting is line 0's, whatever the policy now says, so a session never
/// leaves its sandbox part way.
fn prepare(
    manifest: &Manifest,
    sessions_dir: &Path,
) -> Result<(Policy, Option<SessionSandbox>), Outcome> {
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
    };
    let hidden_env: Vec<String> = manifest.profile.model.api_key_env.iter().cloned().collect();
    let sandbox = checked_sandbox(setting, &places, &policy, &hidden_env)?;
    Ok((policy, sandbox))
}

/// Reads the policy for the session's workspace and checks its sandbox before the record is
/// opened, since opening it cuts a torn last line, and a resume refused after that would leave
/// no line that says so. None when the record cannot be read yet.
fn prepare_before_opening(
    sessions_dir: &Path,
    session_id: &str,
) -> Result<Option<(Policy, Option<SessionSandbox>)>, Outcome> {
=======
/// Reads the policy for the session's workspace before the record is opened, since opening it
/// cuts a torn last line, and a resume refused after that would leave no line that says so.
/// None when the record cannot be read yet.
fn policy_before_opening(sessions_dir: &Path, session_id: &str) -> Result<Option<Policy>, Outcome> {
>>>>>>> origin/main
    // Reading takes no lock and changes nothing. A record that cannot be read here cannot be
    // opened either, and the open that follows reports why.
    let Ok(lines) = read_lines(sessions_dir, session_id) else {
        return Ok(None);
    };
    if let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) {
<<<<<<< HEAD
        return prepare(manifest, sessions_dir).map(Some);
=======
        return check_policy(Path::new(&manifest.workspace)).map(Some);
>>>>>>> origin/main
    }
    Ok(None)
}
