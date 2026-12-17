//! `halter review-verdicts`, a hidden command for measuring a reviewer: reads one command per
//! line as a JSON string, puts each to the reviewer a profile names, and prints its answer and
//! its tokens as one JSON object per line.

use std::io::{self, BufRead, Write};
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::reviewer::{REVIEW_TIME, review_alone};
use serde_json::json;

use crate::adapter::Adapter;
use crate::exit::Outcome;
use crate::price_list;
use crate::run::{profile, utc_day};

/// Puts each command read from standard input to the reviewer `profile_path` names, one at a
/// time, and prints a line for each as soon as it is answered. A reply later than the review
/// time counts as no answer, as in a session.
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
        let Ok(command) = serde_json::from_str::<String>(&line) else {
            return Outcome::CannotRun(format!("line {} is not a JSON string", index + 1));
        };
        let answered = runtime.block_on(async {
            tokio::time::timeout(REVIEW_TIME, review_alone(&model, &reviewer, &command)).await
        });
        let printed = match answered {
            Ok((answer, usage, cost)) => json!({
                "review": answer,
                "usage": usage,
                "cost_usd": cost,
            }),
            Err(_) => json!({
                "review": {"answer": "none", "reason": "timed_out"},
                "usage": null,
                "cost_usd": null,
            }),
        };
        if let Err(error) = writeln!(out, "{printed}").and_then(|()| out.flush()) {
            return Outcome::CannotRun(format!("cannot write a verdict: {error}"));
        }
        count += 1;
    }
    Outcome::Shown(format!("{count} commands reviewed"))
}
