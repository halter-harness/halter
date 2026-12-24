//! `halter models remove`: deletes a model that Halter downloaded.

use std::io;
use std::path::{Path, PathBuf};

use halter_core::clock::SystemClock;
use halter_core::model_list::ModelList;
use halter_core::profile::Profile;
use halter_models::{ModelFolder, while_no_model_runs};

use super::Around;
use crate::exit::Outcome;
use crate::halter_home::{ProfilePlace, halter_home};
use crate::open_models::{file_places, model_folder};
use crate::own_runtime::wait_here;
use crate::page_lines::{safe, size_words};

/// A model on the list, ready or not.
struct Known {
    file_sha256: String,
    files: Vec<PathBuf>,
}

/// Deletes the model called `name`, or takes it off the list when its files are not Halter's. Where new
/// sessions start with it, the model used before takes its place.
pub(super) fn remove(name: &str) -> Result<Outcome, Outcome> {
    let home = halter_home().map_err(Outcome::CannotRun)?;
    let known = known(&home, name)?;
    // What comes next is looked for first, since nothing may fail unseen once the files are gone.
    let next = if is_of_new_sessions(&known.file_sha256) {
        let around = Around::look()?;
        let before = around.used_before(&known.file_sha256);
        Some((around, before))
    } else {
        None
    };
    // A session that runs a model would go on with a file that is gone.
    let deleted = while_no_model_runs(&home, || take_away(&home, &known));
    let deleted = deleted.map_err(|error| cannot(name, &error.to_string()))?;
    let deleted = deleted.map_err(|session| {
        let why = format!("session {session} runs a model, so close that first");
        cannot(name, &why)
    })?;
    let says = deleted.map_err(|why| cannot(name, &why))?;
    Ok(match next {
        None => Outcome::Shown(says),
        Some((_, None)) => Outcome::Shown(format!(
            "{says}; Halter asks for a model when you open the next session"
        )),
        Some((around, Some(before))) => {
            let id = safe(&before.profile.model.id);
            match around.save(before) {
                Ok(()) => Outcome::Shown(format!(
                    "{says}; new sessions use {id}, the model used before it"
                )),
                Err(why) => {
                    let (_, why) = why.status_and_last_line();
                    Outcome::CannotRun(format!("{says}, but new sessions have no model: {why}"))
                }
            }
        }
    })
}

fn cannot(name: &str, why: &str) -> Outcome {
    Outcome::CannotRun(safe(&format!("{name} was not removed: {why}")))
}

/// The model called `name` on the list of the Halter whose home folder is `home`.
fn known(home: &Path, name: &str) -> Result<Known, Outcome> {
    let list = ModelList::read(home).map_err(|why| Outcome::CannotRun(why.to_string()))?;
    let local = list.local.iter().find(|it| it.id == name).map(|it| Known {
        file_sha256: it.file_sha256().unwrap_or_default().to_owned(),
        files: it.files.iter().map(|file| file.path.clone()).collect(),
    });
    let unfinished = || {
        let mut unfinished = list.unfinished.iter();
        unfinished.find(|it| it.id == name).map(|it| Known {
            file_sha256: it.file_sha256().unwrap_or_default().to_owned(),
            files: file_places(home, it),
        })
    };
    local.or_else(unfinished).ok_or_else(|| {
        let local = list.local.iter().map(|it| it.id.as_str());
        let names: Vec<_> = local
            .chain(list.unfinished.iter().map(|it| it.id.as_str()))
            .collect();
        let has = match names.as_slice() {
            [] => "it has none".to_owned(),
            names => format!("it has {}", names.join(", ")),
        };
        Outcome::CannotRun(safe(&format!(
            "Halter has no model called {name} on this machine; {has}"
        )))
    })
}

/// Deletes the files of `model` where they are Halter's, takes it off the list, and says so. The list
/// comes last, so that after a kill another try deletes the rest.
fn take_away(home: &Path, model: &Known) -> Result<String, String> {
    let folder: ModelFolder = model_folder(home);
    let says = if folder.holds(&model.files) {
        let bytes = folder.delete(&model.files).map_err(|why| why.to_string())?;
        format!("deleted {}", size_words(bytes))
    } else {
        let place = model.files.first().and_then(|file| file.parent());
        let place = place.unwrap_or(Path::new("")).display();
        safe(&format!(
            "took it off the list; its files stay in {place}, since Halter didn't download them"
        ))
    };
    let forgotten = wait_here(ModelList::forget_model(
        home,
        &model.file_sha256,
        &SystemClock,
    ))?;
    forgotten.map_err(|why| why.to_string())?;
    Ok(says)
}

/// Whether new sessions start with the model whose first file is `file_sha256`.
fn is_of_new_sessions(file_sha256: &str) -> bool {
    let read = |place: ProfilePlace| std::fs::read_to_string(place.path());
    let place = ProfilePlace::without_flags().map_err(io::Error::other);
    // One that can't be read names no model, and the next session says what is wrong with it.
    let profile = place
        .and_then(read)
        .ok()
        .and_then(|text| Profile::from_toml(&text).ok());
    profile.is_some_and(|it| it.model.file_sha256.as_deref() == Some(file_sha256))
}
