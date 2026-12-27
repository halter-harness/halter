//! The inspector: a helper that tries finished work against the user's words and reports the faults
//! it can show.

use std::collections::BTreeSet;

use crate::active_path::active_path;
use crate::attached_files::tag_not_closed_in;
use crate::context::last_words;
use crate::cut_text::both_ends;
use crate::event::{Entry, Line};
use crate::helper::{Helper, SharedModel};
use crate::helper_run::HelperRole;
use crate::profile::Profile;
use crate::project_instructions::ProjectInstructions;

mod faults;
mod points;
mod recorded_work;
mod what_ran;

pub(crate) use faults::{answer_to_a_report, faults_in, report_tool};
pub(crate) use points::points_in;
pub(crate) use recorded_work::work_up_to;
pub use recorded_work::{RecordedWork, recorded_work};
pub(crate) use what_ran::what_ran;

/// What an inspector is told before anything else, when nobody chose other words.
pub const INSTRUCTIONS: &str = include_str!("prompt/inspector.md");

/// What it is asked below the user's words, before it has seen the work.
const ASK_FOR_POINTS: &str = include_str!("prompt/inspector_points.md");

/// What it is asked below the work.
const ASK_TO_TRY: &str = include_str!("prompt/inspector_work.md");

/// What stands below a message that files came with. The inspector's commands can't read the copies
/// that Halter keeps of them.
const FILES_NOT_SHOWN: &str = "\n\n(You can't open the files that came with this message, and you see \
    none of its pictures. Leave out what only they say.)";

/// The most model calls of one inspection when the profile names no `max_turns`, which end an
/// inspector that goes round in circles. How many it takes to try every point grows with the work,
/// so no smaller number fits them all.
const MAX_TURNS: u32 = 400;

/// An inspector on the model of `profile`, which `model` reaches, with Halter's own instructions.
#[must_use]
pub fn inspector(profile: Profile, model: SharedModel) -> Helper {
    Helper {
        role: HelperRole::Inspector,
        max_turns: profile.model.max_turns.unwrap_or(MAX_TURNS),
        profile,
        model,
        instructions: INSTRUCTIONS.to_owned(),
    }
}

/// The most characters of the changes that an inspector is shown, about 40,000 tokens.
const MOST_CHANGED: usize = 160_000;

/// What an inspection is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToInspect {
    /// What the user wrote, oldest first, each message word for word, with the text of the files that
    /// came with it.
    pub messages: Vec<String>,
    /// The project's own instructions, or none when it has none.
    pub project_instructions: Option<ProjectInstructions>,
    /// The calls the other agent made, as `what_ran` lists them.
    pub ran: String,
    /// What the other agent changed, as a diff or a list of files.
    pub changed: String,
    /// The last the other agent said.
    pub claim: String,
    /// The files that the project had before the work, as paths from its folder. A failing test in
    /// one of them is a fault without any words of the user's.
    pub files_before: BTreeSet<String>,
}

impl ToInspect {
    /// The work of the session of `lines`, which left `changed` where `files_before` were. The middle
    /// of a very long change is left out.
    #[must_use]
    pub fn of_session(lines: &[Line], changed: &str, files_before: BTreeSet<String>) -> Self {
        let path = active_path(lines);
        let instructions = path.first().and_then(|line| match &line.entry {
            Entry::SessionStarted(manifest) => manifest.project_instructions.clone(),
            _ => None,
        });
        ToInspect {
            messages: user_messages(&path, FILES_NOT_SHOWN),
            project_instructions: instructions,
            ran: what_ran::what_ran(&path),
            changed: both_ends(changed, MOST_CHANGED, ". The project's folder holds it all"),
            claim: last_words(&path),
            files_before,
        }
    }

    /// The first message to the inspector: the user's words, and nothing of the work.
    pub(crate) fn first_message(&self) -> String {
        let instructions = self.project_instructions.as_ref();
        let mut text = instructions
            .and_then(ProjectInstructions::block)
            .unwrap_or_default();
        text.push_str("Everything the user wrote to the other agent, oldest first:\n\n");
        for message in &self.messages {
            text.push_str(&block("user_message", message));
        }
        text + ASK_FOR_POINTS
    }

    /// The second message to it: the work.
    pub(crate) fn second_message(&self) -> String {
        [
            "Here is the work.\n\n",
            &block("what_the_other_agent_ran", &self.ran),
            &block("what_changed", &self.changed),
            &block("what_the_other_agent_claims", &self.claim),
            ASK_TO_TRY,
        ]
        .concat()
    }
}

/// What the user wrote on `path`, oldest first, each message word for word, with `files_not_shown`
/// below one that files came with.
pub(crate) fn user_messages(path: &[&Line], files_not_shown: &str) -> Vec<String> {
    let messages = path.iter().filter_map(|line| match &line.entry {
        Entry::PromptStarted { text, attached, .. } | Entry::UserMessage { text, attached, .. } => {
            let not_shown = if attached.is_empty() {
                ""
            } else {
                files_not_shown
            };
            Some(format!("{text}{not_shown}"))
        }
        _ => None,
    });
    messages.collect()
}

/// `text` between tags that say what it is. It can't hold the closing one, so nothing in it passes for
/// words of Halter's.
pub(crate) fn block(name: &str, text: &str) -> String {
    let name = tag_not_closed_in(name, text);
    format!("<{name}>\n{}\n</{name}>\n\n", text.trim_end())
}
