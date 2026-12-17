//! `halter resume`: carries on a stopped session, or gives it its next prompt.

use std::path::Path;

use halter_core::clock::SystemClock;
use halter_core::event::Entry;
use halter_core::policy::Policy;
use halter_core::record::read_lines;
use halter_core::resume::{ResumeSetup, StoppedSession, resume as resume_session};
use halter_core::when_asked::WhenAsked;

use crate::adapter::Adapter;
use crate::drive::run_session;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::halter_home::sessions_dir;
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
    let policy = policy_before_opening(&sessions_dir, &args.session_id)?;
    let stopped = StoppedSession::open(&sessions_dir, &args.session_id).map_err(Outcome::from)?;
    let policy = match policy {
        Some(policy) => policy,
        None => check_policy(Path::new(&stopped.manifest().workspace))?,
    };
    // The model and its endpoint come from the record, so the session carries on as it began.
    let model = Adapter::new(&stopped.manifest().profile.model).map_err(Outcome::CannotRun)?;
    let setup = ResumeSetup {
        limits,
        halter: build_info(),
        clock: SystemClock,
        // A resume runs with nobody at a terminal, as a run does.
        when_asked: policy.when_asked.unwrap_or(WhenAsked::Wait),
        policy,
        environment_names: environment_names(),
    };
    let earlier = stopped.lines().to_vec();
    Ok(run_session(
        || resume_session(stopped, setup, prompt, model),
        args.common.output,
        earlier,
    ))
}

/// Reads the policy for the session's workspace before the record is opened, since opening it
/// cuts a torn last line, and a resume refused after that would leave no line that says so.
/// None when the record cannot be read yet.
fn policy_before_opening(sessions_dir: &Path, session_id: &str) -> Result<Option<Policy>, Outcome> {
    // Reading takes no lock and changes nothing. A record that cannot be read here cannot be
    // opened either, and the open that follows reports why.
    let Ok(lines) = read_lines(sessions_dir, session_id) else {
        return Ok(None);
    };
    if let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) {
        return check_policy(Path::new(&manifest.workspace)).map(Some);
    }
    Ok(None)
}
