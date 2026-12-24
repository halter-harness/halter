//! `halter recall-answers`, a hidden command for measuring what a compaction keeps: reads one
//! question about a recorded session per line, puts each to the model a profile names, and prints
//! its reply, tokens and cost as one JSON object per line.

use std::io::{self, BufRead, Write};
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::profile::Profile;
use halter_core::recall::{Asked, RecalledSession, RecalledView};
use halter_core::record::read_lines;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool::output_file::{OutputFolder, OutputLimits};
use serde::Deserialize;

use crate::adapter::{Adapter, ForSession};
use crate::exit::Outcome;
use crate::model_catalog::Wanted;
use crate::price_list;
use crate::run::{profile, utc_day};

/// One line of input.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Question {
    /// The id of the recorded session.
    session: String,
    view: RecalledView,
    asked: Asked,
}

/// Puts each question read from standard input to the model `profile_path` names, one at a time and
/// each on its own, and prints a line for each as soon as it is answered. The sessions are in
/// `sessions`, one folder each. A call that fails is a line that says so.
pub(crate) fn recall_answers(profile_path: &Path, sessions: &Path) -> Outcome {
    let now = SystemClock.now();
    let (profile, _) = match profile(
        profile_path,
        None,
        None,
        &utc_day(now),
        Wanted::PricesAndWindow,
        |provider| price_list::newest_in_home(provider, now),
    ) {
        Ok(read) => read,
        Err(outcome) => return outcome,
    };
    let no_session = ForSession {
        id: "of recall-answers",
        setting: SandboxSetting::Os,
        stored: None,
    };
    let model = match Adapter::new(&profile.model, &no_session) {
        Ok(model) => model,
        Err(problem) => return Outcome::CannotRun(problem),
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return Outcome::CannotRun(format!("cannot start the runtime: {error}")),
    };
    let mut out = io::stdout().lock();
    let mut open: Option<(String, RecalledSession)> = None;
    let mut count = 0_usize;
    for (index, line) in io::stdin().lock().lines().enumerate() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                return Outcome::CannotRun(format!("cannot read standard input: {error}"));
            }
        };
        let question: Question = match serde_json::from_str(&line) {
            Ok(question) => question,
            Err(error) => {
                return Outcome::CannotRun(format!("line {} is no question: {error}", index + 1));
            }
        };
        // The questions on one session come one after the other, so one is held at a time.
        let session = match open.take() {
            Some((id, session)) if id == question.session => session,
            Some(_) | None => match opened(sessions, &question.session, &profile) {
                Ok(session) => session,
                Err(problem) => return Outcome::CannotRun(problem),
            },
        };
        let asking = session.ask(
            &model,
            &SystemClock,
            &profile,
            &question.view,
            &question.asked,
        );
        let recalled = match runtime.block_on(asking) {
            Ok(recalled) => recalled,
            Err(error) => {
                return Outcome::CannotRun(format!("session {}: {error}", question.session));
            }
        };
        open = Some((question.session, session));
        let printed = match serde_json::to_string(&recalled) {
            Ok(printed) => printed,
            Err(error) => return Outcome::Bug(format!("an answer did not print: {error}")),
        };
        if let Err(error) = writeln!(out, "{printed}").and_then(|()| out.flush()) {
            return Outcome::CannotRun(format!("cannot write an answer: {error}"));
        }
        count += 1;
    }
    Outcome::Shown(format!("{count} questions asked"))
}

fn opened(sessions: &Path, id: &str, profile: &Profile) -> Result<RecalledSession, String> {
    let lines = read_lines(sessions, id).map_err(|error| format!("session {id}: {error}"))?;
    let outputs = OutputFolder::new(&sessions.join(id), OutputLimits::DEFAULT);
    RecalledSession::open(lines, profile, &outputs)
        .map_err(|error| format!("session {id}: {error}"))
}
