//! Sets up a model of this machine that Halter runs itself, from the list of those it knows.

use halter_core::clock::SystemClock;
use halter_core::model_list::ModelList;
use halter_core::profile::{ModelSettings, Prices, Profile};
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{LlamaModel, LlamaSetup, ProgramArchive, ProgramSource};

use crate::adapter::ForSession;
use crate::halter_home::halter_home;
use crate::os_sandbox::sandbox_program;

/// Fills what a profile for a model that Halter runs leaves out: it costs nothing, and it reads no
/// pictures, since the part of a model that does is a file of its own, which Halter never loads.
pub(crate) fn fill_local(profile: &mut Profile) {
    profile.price_usd_per_million_tokens.get_or_insert(Prices {
        input: 0.0,
        output: 0.0,
        cache_read: 0.0,
        cache_write: 0.0,
    });
    profile.model.reads_pictures.get_or_insert(false);
}

/// Sets up the model whose file `model` names, for `session`. Nothing is started before the first
/// call. Fails when Halter doesn't know the file, when it is gone, or when no model can run in a
/// sandbox here. The text says why, as the end of a sentence.
pub(crate) fn local_model(
    model: &ModelSettings,
    session: &ForSession<'_>,
) -> Result<LlamaModel<SystemClock>, String> {
    match session.setting {
        SandboxSetting::Os => {}
        SandboxSetting::Outside => {
            return Err("Halter runs no model where a container is the boundary".to_owned());
        }
    }
    let home = halter_home()?;
    let list = ModelList::read(&home).map_err(|error| error.to_string())?;
    let known = model
        .file_sha256
        .as_deref()
        .and_then(|file| list.local_model(file))
        .filter(|known| known.id == model.id);
    let (Some(known), Some(window_tokens)) = (known, model.window_tokens) else {
        return Err(format!(
            "{} has no model {} with the file that the profile names",
            ModelList::file_in(&home).display(),
            model.id
        ));
    };
    if let Some(gone) = known.files.iter().find(|file| !file.path.is_file()) {
        return Err(format!("its file {} is gone", gone.path.display()));
    }
    let archive = ProgramArchive::for_this_machine()
        .ok_or("Halter has no build of llama.cpp for this machine")?;
    Ok(LlamaModel::new(
        LlamaSetup {
            model: known.clone(),
            program: ProgramSource::new(archive).map_err(|error| error.to_string())?,
            window_tokens,
            template: None,
            home,
            sandbox: sandbox_program()?,
            session: session.id.to_owned(),
        },
        SystemClock,
    ))
}
