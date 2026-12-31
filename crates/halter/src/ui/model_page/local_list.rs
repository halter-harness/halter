//! The list of a server on this machine: which of its models Halter can work with, and why not the
//! others.

use halter_models::{CannotUse, SMALLEST_WINDOW};

use crate::local_models::{OnThisMachine, WhyNot};
use crate::model_choices::ModelChoice;
use crate::page_lines::size_words;
use crate::ui::columns::{Column, Value};
use crate::ui::item_lines::plain;
use crate::ui::model_page::{MODEL, column, window_words};
use crate::ui::theme::Theme;

pub(super) const COLUMNS: [Column; 4] = [
    MODEL,
    column("Size", 2),
    column("Context", 3),
    // What stands under the list says it too, for the row the user is on.
    column("Can Halter use it?", 1),
];

/// The values of a model: its name, its size, its context window and whether it can be used.
pub(super) fn row(choice: &ModelChoice, here: &OnThisMachine, theme: &Theme) -> Vec<Value> {
    let size = match (here.size_bytes, here.leaves) {
        (_, Some(true)) => "cloud".to_owned(),
        (Some(bytes), _) => size_words(bytes),
        (None, _) => String::new(),
    };
    let program = program(here);
    let (can, colour) = match here.cannot {
        None if here.leaves == Some(true) => (
            format!("yes, but it runs on {program}'s servers"),
            theme.amber,
        ),
        None => ("yes".to_owned(), theme.green),
        Some(WhyNot::Lacks(CannotUse::NoToolCalling)) => {
            ("no, it has no tool calling".to_owned(), theme.quiet)
        }
        Some(WhyNot::Lacks(CannotUse::SmallWindow { .. })) => (
            "no, its context window is too small".to_owned(),
            theme.quiet,
        ),
        Some(WhyNot::NotLoaded) => (format!("no, load it in {program} first"), theme.quiet),
        Some(WhyNot::OnlyLocal) => (format!("no, it runs on {program}'s servers"), theme.quiet),
        Some(WhyNot::AskedEachTime) => ("no, not to start with".to_owned(), theme.quiet),
        Some(WhyNot::NoAdvisor) => ("no, not as the advisor".to_owned(), theme.quiet),
    };
    let window = choice.window_tokens.map_or_else(String::new, window_words);
    vec![
        (plain(&choice.profile.model.id), theme.text),
        (size, theme.text),
        (window, theme.text),
        (can, colour),
    ]
}

/// What stands under the list while the user is on `choice`.
pub(super) fn says(choice: &ModelChoice, here: &OnThisMachine) -> Vec<String> {
    let id = plain(&choice.profile.model.id);
    let program = program(here);
    let smallest = window_words(SMALLEST_WINDOW);
    let mut says = Vec::new();
    match here.cannot {
        None if here.leaves == Some(true) => says.push(format!(
            "{id} runs on {program}'s servers, so the conversation leaves this machine."
        )),
        None => {}
        Some(WhyNot::Lacks(CannotUse::NoToolCalling)) => {
            says.push("Halter needs a model with tool calling.".to_owned());
        }
        Some(WhyNot::Lacks(CannotUse::SmallWindow { tokens })) => says.push(format!(
            "Halter needs a context window of at least {smallest}. {id} is set to {}, and you may \
             be able to raise it in {program}. Halter never changes {program}'s settings.",
            window_words(tokens)
        )),
        Some(WhyNot::NotLoaded) => says.push(format!(
            "{program} says how large the context window of {id} is only once the model is loaded. \
             Halter needs at least {smallest}, so load it in {program}. Then go back and press r \
             to look again."
        )),
        Some(WhyNot::OnlyLocal) => says.push(format!(
            "{id} runs on {program}'s servers, and only local models are allowed."
        )),
        Some(WhyNot::AskedEachTime) => says.push(format!(
            "Halter asks each time before a conversation goes to {id}, so new sessions can't start \
             with it. Start with another model, and /model changes to this one."
        )),
        Some(WhyNot::NoAdvisor) => says.push(format!(
            "Halter asks each time before anything goes to {id}, so it can't be the advisor."
        )),
    }
    if here.leaves != Some(true) {
        says.push(format!(
            "Halter can't verify the files of models that {program} runs."
        ));
    }
    says
}

/// What a sentence calls the program that serves the model.
pub(super) fn program(here: &OnThisMachine) -> &'static str {
    here.program.unwrap_or("this server")
}
