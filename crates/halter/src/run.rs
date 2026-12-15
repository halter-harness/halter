//! `halter run`: starts a new session on a prompt and drives it until the prompt ends.

use std::io::Read;
use std::path::Path;

use halter_core::clock::SystemClock;
use halter_core::limits::Limits;
use halter_core::manifest::BuildInfo;
use halter_core::profile::Profile;
use halter_core::session::{SessionSetup, start};
use uuid::Uuid;

use crate::adapter::Adapter;
use crate::drive::drive;
use crate::exit::Outcome;
use crate::sessions_dir::sessions_dir;
use crate::signals::Signals;
use crate::{COMMIT, CommonArgs, DIRTY, RunArgs, runtime};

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
        limits: limits(&args.common),
        sessions_dir: sessions_dir(args.common.session_dir).map_err(Outcome::CannotRun)?,
        halter: build_info(),
        // A version 7 id starts with the time, so session folders list in the order they began.
        session_id: Uuid::now_v7().to_string(),
        clock: SystemClock,
    };
    let output = args.common.output;
    let runtime = runtime()?;
    let outcome = runtime.block_on(async move {
        let signals = match Signals::listen() {
            Ok(signals) => signals,
            Err(problem) => return Outcome::CannotRun(problem),
        };
        match start(setup, prompt, model) {
            Ok(handle) => drive(handle, signals, output).await,
            Err(error) => error.into(),
        }
    });
    // A write to standard output that nobody reads never returns, and a normal shutdown would
    // wait for it. The prompt has ended, so nothing is left to wait for.
    runtime.shutdown_background();
    Ok(outcome)
}

/// The prompt as given, or standard input when it is "-". An empty prompt is refused before it
/// costs a model call.
fn read_prompt(given: &str) -> Result<String, Outcome> {
    let mut prompt = given.to_owned();
    if given == "-" {
        prompt.clear();
        std::io::stdin()
            .read_to_string(&mut prompt)
            .map_err(|error| Outcome::CannotRun(format!("cannot read the prompt: {error}")))?;
    }
    if prompt.trim().is_empty() {
        return Err(Outcome::CannotRun("the prompt is empty".to_owned()));
    }
    Ok(prompt)
}

/// Reads the profile and applies the flags that replace its values. The session checks the
/// result again before it starts.
fn profile(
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

fn limits(common: &CommonArgs) -> Limits {
    Limits {
        max_turns: common.max_turns,
        max_seconds: common.max_seconds,
        max_cost_usd: common.max_cost_usd,
    }
}

fn build_info() -> BuildInfo {
    BuildInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: COMMIT.to_owned(),
        dirty: DIRTY,
    }
}
