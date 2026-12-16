//! `halter run`: starts a new session on a prompt and drives it until the prompt ends.

use std::path::Path;

use halter_core::clock::SystemClock;
use halter_core::profile::Profile;
use halter_core::session::{SessionSetup, start};
use uuid::Uuid;

use crate::adapter::Adapter;
use crate::drive::run_session;
use crate::exit::Outcome;
use crate::halter_home::sessions_dir;
use crate::prompt_text::read_prompt;
use crate::{RunArgs, build_info};

/// Runs a new session's first prompt, and says how it ended.
pub(crate) fn run(args: RunArgs) -> Outcome {
    match try_run(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_run(args: RunArgs) -> Result<Outcome, Outcome> {
    let prompt = read_prompt(&args.prompt)?;
    let profile = profile(&args.profile, args.model, args.base_url)?;
    let model = Adapter::new(&profile.model).map_err(Outcome::CannotRun)?;
    let setup = SessionSetup {
        profile,
        workspace: args.workspace,
        limits: args.common.caps.limits(),
        sessions_dir: sessions_dir(args.common.session_dir).map_err(Outcome::CannotRun)?,
        halter: build_info(),
        // A version 7 id starts with the time, so session folders list in the order they began.
        session_id: Uuid::now_v7().to_string(),
        clock: SystemClock,
    };
    Ok(run_session(
        || start(setup, prompt, model),
        args.common.output,
        Vec::new(),
    ))
}

/// Reads the profile and applies the flags that replace its values. The session checks the
/// result again before it starts.
pub(crate) fn profile(
    path: &Path,
    model: Option<String>,
    base_url: Option<String>,
) -> Result<Profile, Outcome> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        Outcome::CannotRun(format!(
            "cannot read the profile {}: {error}",
            path.display()
        ))
    })?;
    let mut profile = Profile::from_toml(&text)
        .map_err(|error| Outcome::CannotRun(format!("{}: {error}", path.display())))?;
    if let Some(model) = model {
        profile.model.id = model;
    }
    if let Some(base_url) = base_url {
        profile.model.base_url = Some(base_url);
    }
    profile
        .check()
        .map_err(|error| Outcome::CannotRun(error.to_string()))?;
    Ok(profile)
}
