//! `halter review-verdicts`, a hidden command for measuring a reviewer: reads one command per
//! line, puts each to the reviewer a profile names, and prints its answer and its tokens as one
//! JSON object per line.

use std::io::{self, BufRead, Write};
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::reviewer::review_alone;
use serde::Deserialize;
use serde_json::json;

use crate::adapter::Adapter;
use crate::exit::Outcome;
use crate::price_list;
use crate::run::{profile, utc_day};

/// One line of input: a command as a JSON string, or an object with the command and the user's
/// request it is put beside.
#[derive(Deserialize)]
#[serde(untagged)]
enum Question {
    Command(String),
    Asked {
        command: String,
        request: Option<String>,
    },
}

/// Puts each command read from standard input to the reviewer `profile_path` names, one at a
/// time, and prints a line for each as soon as it is answered. A reply later than the review
/// time counts as no answer, with the tokens it had reported, as in a session.
pub(crate) fn review_verdicts(profile_path: &Path) -> Outcome {
    let now = SystemClock.now();
    let (reviewer, _) = match profile(profile_path, None, None, &utc_day(now), |provider| {
        price_list::newest_in_home(provider, now)
    }) {
        Ok(read) => read,
        Err(outcome) => return outcome,
    };
    let model = match Adapter::new(&reviewer.model) {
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
    let mut count = 0_usize;
    for (index, line) in io::stdin().lock().lines().enumerate() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                return Outcome::CannotRun(format!("cannot read standard input: {error}"));
            }
        };
        let Ok(question) = serde_json::from_str::<Question>(&line) else {
            return Outcome::CannotRun(format!(
                "line {} is not a JSON string or a command with its request",
                index + 1
            ));
        };
        let (command, request) = match question {
            Question::Command(command) => (command, None),
            Question::Asked { command, request } => (command, request),
        };
        let (answer, usage, cost) = runtime.block_on(review_alone(
            &model,
            &SystemClock,
            &reviewer,
            &command,
            request.as_deref(),
        ));
        let printed = json!({
            "review": answer,
            "usage": usage,
            "cost_usd": cost,
        });
        if let Err(error) = writeln!(out, "{printed}").and_then(|()| out.flush()) {
            return Outcome::CannotRun(format!("cannot write a verdict: {error}"));
        }
        count += 1;
    }
    Outcome::Shown(format!("{count} commands reviewed"))
}
