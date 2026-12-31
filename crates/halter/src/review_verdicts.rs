//! `halter review-verdicts`, a hidden command for measuring a reviewer: reads one question per
//! line, puts each to the reviewer a profile names, and prints its reply, how it reads and its
//! tokens as one JSON object per line.

use halter_core::sandbox_setting::SandboxSetting;
use std::io::{self, BufRead, Write};
use std::path::Path;

use clap::ValueEnum;
use halter_core::approval::Finding;
use halter_core::clock::{Clock, SystemClock};
use halter_core::reviewer::{
    REVIEWER_INSTRUCTIONS, RequestForm, ReviewQuestion, TWO_ANSWERS_INSTRUCTIONS, measure_review,
};
use serde::Deserialize;

use crate::adapter::{Adapter, ForSession};
use crate::exit::Outcome;
use crate::model_catalog::Wanted;
use crate::price_list;
use crate::run::{profile, utc_day};

/// How the request says why Halter stopped the command, as the flag names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum RequestFormChoice {
    /// One quoted line with every finding, and an answer of one word.
    Reason,
    /// A line naming the step each finding stopped, and an answer in the instructions' forms.
    StepNamed,
    /// The same lines, and two answers that Halter's table turns into a ruling.
    TwoAnswers,
}

impl From<RequestFormChoice> for RequestForm {
    fn from(choice: RequestFormChoice) -> Self {
        match choice {
            RequestFormChoice::Reason => RequestForm::Reason,
            RequestFormChoice::StepNamed => RequestForm::StepNamed,
            RequestFormChoice::TwoAnswers => RequestForm::TwoAnswers,
        }
    }
}

/// One line of input: a whole question, a command as a JSON string, or an object with the
/// command and the user's request it is put beside.
#[derive(Deserialize)]
#[serde(untagged)]
enum Line {
    Question(ReviewQuestion),
    Command(String),
    Asked(Asked),
}

/// A command and the user's request it is put beside, or none.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    command: String,
    request: Option<String>,
}

impl Line {
    /// The question this line asks. A bare command is asked the same way every time: in the
    /// project folder, with no sandbox, no earlier denials and an ask rule on its first word as
    /// Halter's reason.
    fn question(self) -> ReviewQuestion {
        let (command, request) = match self {
            Line::Question(question) => return question,
            Line::Command(command) => (command, None),
            Line::Asked(Asked { command, request }) => (command, request),
        };
        let first_word = command.split_whitespace().next().unwrap_or_default();
        ReviewQuestion {
            messages: request.into_iter().collect(),
            findings: vec![Finding::AskRule {
                words: vec![first_word.to_owned()],
                from: "the measurement".to_owned(),
            }],
            command,
            own_step: None,
            folder: ".".to_owned(),
            allowed_hosts: None,
            denied: Vec::new(),
        }
    }
}

/// Puts each question read from standard input to the reviewer `profile_path` names, one at a
/// time, under the instructions in `instructions_path` or Halter's own for that form, with the request in
/// `form`, and prints a line for each as soon as it is answered. A reply later than the review
/// time counts as no answer, with the tokens it had reported, as in a session.
pub(crate) fn review_verdicts(
    profile_path: &Path,
    instructions_path: Option<&Path>,
    form: RequestForm,
) -> Outcome {
    let now = SystemClock.now();
    let (reviewer, _) = match profile(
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
    let instructions = match instructions_path {
        None if form == RequestForm::TwoAnswers => TWO_ANSWERS_INSTRUCTIONS.to_owned(),
        None => REVIEWER_INSTRUCTIONS.to_owned(),
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                return Outcome::CannotRun(format!(
                    "cannot read the instructions {}: {error}",
                    path.display()
                ));
            }
        },
    };
    let no_session = ForSession {
        id: "of review-verdicts",
        setting: SandboxSetting::Os,
        stored: None,
    };
    let model = match Adapter::new(&reviewer.model, &no_session) {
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
        let Ok(line) = serde_json::from_str::<Line>(&line) else {
            return Outcome::CannotRun(format!(
                "line {} is not a question, a JSON string or a command with its request",
                index + 1
            ));
        };
        let measured = runtime.block_on(measure_review(
            &model,
            &SystemClock,
            &reviewer,
            &instructions,
            form,
            &line.question(),
        ));
        let printed = match serde_json::to_string(&measured) {
            Ok(printed) => printed,
            Err(error) => return Outcome::Bug(format!("a review did not print: {error}")),
        };
        if let Err(error) = writeln!(out, "{printed}").and_then(|()| out.flush()) {
            return Outcome::CannotRun(format!("cannot write a verdict: {error}"));
        }
        count += 1;
    }
    Outcome::Shown(format!("{count} commands reviewed"))
}
