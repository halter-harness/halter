//! `halter models`: lists the models that are ready, and picks the one of new sessions, gets one and
//! deletes one without the terminal UI.

mod from_disk;
mod get;
mod remove;

use std::path::PathBuf;

use clap::Subcommand;
use halter_core::clock::{Clock, SystemClock};
use halter_core::model::Provider;
use halter_core::model_list::{LocalModel, ModelList};
use halter_core::policy::Policy;
use halter_core::sandbox_setting::SandboxSetting;
use tokio::runtime::Handle;

use crate::exit::Outcome;
use crate::halter_home::{ProfilePlace, halter_home};
use crate::local_models::Asks;
use crate::model_choices::{
    ModelChoice, ModelChoices, OfNewSessions, Picked, PickedFor, is_one_model,
};
use crate::models_here::models_here;
use crate::open_models::model_folder;
use crate::own_runtime::{aside, wait_here};
use crate::page_lines::{safe, size_words};
use crate::policy_file::check_policy;
use crate::sandbox_choice::sandbox_setting;
use crate::typed_answer::print;
use crate::ui::model_page::{ModelPage, Named};
use crate::ui::save_first_model;

/// What `halter models` does besides listing them.
#[derive(Debug, Subcommand)]
pub(crate) enum ModelsCommand {
    /// Download an open model from Hugging Face, or add one from a file on this machine. Shows what
    /// there is to know of it and asks first.
    Get {
        /// The model's name or page on Hugging Face, as in `owner/name`, or the path of a GGUF file.
        name: String,
        /// Don't ask when a maker or an uploader that Halter knows uploaded it.
        #[arg(long)]
        yes: bool,
    },
    /// Start new sessions with a model.
    Use {
        /// The model's name, or a part of it that no other model has.
        name: String,
    },
    /// Delete a model that Halter downloaded. A file that Halter didn't download is only taken off
    /// the list.
    Remove {
        /// The model's name, as `halter models` lists it.
        name: String,
    },
}

/// Lists the models that are ready, or does what `command` says.
pub(crate) fn models(command: Option<ModelsCommand>) -> Outcome {
    match command {
        None => Around::look().and_then(|around| around.list()),
        Some(ModelsCommand::Get { name, yes }) => Ok(get::get(&name, yes)),
        Some(ModelsCommand::Use { name }) => Around::look().and_then(|around| around.use_it(&name)),
        Some(ModelsCommand::Remove { name }) => remove::remove(&name),
    }
    .unwrap_or_else(|problem| problem)
}

/// What a command works with.
struct Around {
    place: ProfilePlace,
    choices: ModelChoices,
    /// The models on Halter's list that it can run itself.
    local: Vec<LocalModel>,
}

impl Around {
    /// Looks at what is ready on this machine, without asking any site.
    fn look() -> Result<Around, Outcome> {
        let (policy, setting) = rules_here()?;
        let place = ProfilePlace::without_flags().map_err(Outcome::CannotRun)?;
        let (at, only_local) = (place.clone(), policy.only_local);
        // It waits for the servers on this machine, which the runtime has to be free for.
        let looked = wait_here(async move {
            let runtime = Handle::current();
            let now = SystemClock.now();
            aside(move || models_here(&runtime, &[], setting, Some(&at), only_local, now)).await
        });
        let (mut choices, problem) = looked.flatten().map_err(Outcome::CannotRun)?;
        if let Some(problem) = problem {
            print(&format!("{}\n\n", safe(&problem)))?;
        }
        let home = halter_home().map_err(Outcome::CannotRun)?;
        let list = ModelList::read(&home).map_err(|why| Outcome::CannotRun(why.to_string()))?;
        choices.used.retain(|it| is_ready(it, &list.local));
        Ok(Around {
            place,
            choices,
            local: list.local,
        })
    }

    fn list(&self) -> Result<Outcome, Outcome> {
        print(&table(&self.choices, &self.local))?;
        Ok(Outcome::Shown(self.new_sessions_use()))
    }

    fn use_it(self, name: &str) -> Result<Outcome, Outcome> {
        let picked = match ModelPage::before_the_first_session(self.choices.clone()).named(name) {
            Named::One(picked) => picked,
            Named::Page(page) => return Err(Outcome::CannotRun(why_not_one(&page, name))),
        };
        let says = self.runs(&picked);
        self.save(*picked)?;
        Ok(Outcome::Shown(says))
    }

    /// Says that new sessions use the model of `picked`, and where it runs.
    fn runs(&self, picked: &Picked) -> String {
        let model = &picked.profile.model;
        let mut all = self.choices.all().into_iter();
        let runs_on = all.find(|it| is_one_model(&it.profile.model, model));
        let runs_on =
            runs_on.map_or_else(String::new, |it| format!(", which runs on {}", it.runs_on));
        safe(&format!("new sessions use {}{runs_on}", model.id))
    }

    fn new_sessions_use(&self) -> String {
        let OfNewSessions::Saved(Some(model)) = &self.choices.of_new_sessions else {
            return "no model is chosen for new sessions yet".to_owned();
        };
        let file = model.file_sha256.as_deref();
        let is_here = |file| self.local.iter().any(|it| it.file_sha256() == Some(file));
        if model.provider == Provider::Local && !file.is_some_and(is_here) {
            return safe(&format!(
                "new sessions have no model, since {} is no longer here",
                model.id
            ));
        }
        safe(&format!("new sessions use {}", model.id))
    }

    /// The last model used before the one whose first file is `file_sha256`, when it can be the one of
    /// new sessions now.
    fn used_before(&self, file_sha256: &str) -> Option<Picked> {
        let mut used = self.choices.used.iter();
        let before = used.find(|it| {
            let asks = it.on_this_machine.as_ref().map(|here| &here.asks);
            it.last_used.is_some()
                && it.profile.model.file_sha256.as_deref() != Some(file_sha256)
                && matches!(asks, None | Some(Asks::No))
        });
        before.map(|it| it.picked(PickedFor::NewSessionsToo))
    }

    /// Makes the model of `picked` the one of new sessions.
    fn save(&self, picked: Picked) -> Result<(), Outcome> {
        let saved = wait_here(save_first_model(picked, self.place.path()));
        saved.map_err(Outcome::CannotRun).flatten()
    }
}

/// The rules of the project in this folder, and its sandbox.
fn rules_here() -> Result<(Policy, SandboxSetting), Outcome> {
    let here = std::path::absolute(".").map_err(|error| Outcome::CannotRun(error.to_string()))?;
    let policy = check_policy(&here)?;
    let setting = sandbox_setting(None, &policy)?;
    Ok((policy, setting))
}

/// A row for each model that is ready.
fn table(choices: &ModelChoices, local: &[LocalModel]) -> String {
    let ready = choices.used.iter();
    let rows: Vec<_> = ready
        .map(|it| {
            [
                safe(&it.profile.model.id),
                safe(&it.runs_on),
                size(it, local),
            ]
        })
        .collect();
    if rows.is_empty() {
        return "No model was used yet. Start one with halter, or get one with halter models get.\n\n"
            .to_owned();
    }
    let headings = ["Model", "Runs on", "Size on disk"].map(str::to_owned);
    let widths = [0, 1].map(|column| {
        let cells = rows.iter().chain([&headings]);
        let widths = cells.map(|row| row[column].chars().count());
        widths.max().unwrap_or_default()
    });
    let mut table = String::new();
    for [model, runs_on, size] in [&headings].into_iter().chain(&rows) {
        let row = format!("{model:<0$}   {runs_on:<1$}   {size}", widths[0], widths[1]);
        table.push_str(row.trim_end());
        table.push('\n');
    }
    table.push('\n');
    table
}

/// Whether a session can start with `choice`, as far as this machine knows. The model of new sessions is
/// among the choices also when its file is gone.
fn is_ready(choice: &ModelChoice, local: &[LocalModel]) -> bool {
    let is_local = choice.profile.model.provider == Provider::Local;
    choice.cannot().is_none() && (!is_local || its_files(choice, local).is_some())
}

/// The one of the `local` models that `choice` is.
fn its_files<'a>(choice: &ModelChoice, local: &'a [LocalModel]) -> Option<&'a LocalModel> {
    let file = choice.profile.model.file_sha256.as_deref()?;
    local.iter().find(|it| it.file_sha256() == Some(file))
}

/// How much of the disk `choice` takes, and where, when it is one of the `local` models.
fn size(choice: &ModelChoice, local: &[LocalModel]) -> String {
    let Some(model) = its_files(choice, local) else {
        return String::new();
    };
    let bytes = size_words(model.files.iter().map(|file| file.bytes).sum());
    let paths: Vec<_> = model.files.iter().map(|file| file.path.clone()).collect();
    match paths.first().and_then(|file| file.parent()) {
        Some(folder) if !are_downloaded(&paths) => {
            safe(&format!("{bytes}, in {}", folder.display()))
        }
        _ => bytes,
    }
}

/// Whether Halter downloaded `files`.
fn are_downloaded(files: &[PathBuf]) -> bool {
    halter_home().is_ok_and(|home| model_folder(&home).holds(files))
}

/// Why `name` picks no model, where `page` is what the terminal UI would show.
fn why_not_one(page: &ModelPage, name: &str) -> String {
    let name = safe(name);
    if page.asks_first() {
        return format!("{name} has a question first; pick it with /model in a session");
    }
    match page.found().as_slice() {
        [] => format!("no model that is ready has {name} in its name; halter models lists them"),
        several => format!(
            "{name} is in the names of several models: {}",
            safe(&several.join(", "))
        ),
    }
}
