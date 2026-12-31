//! Sets up a model of this machine that Halter runs itself, from the list of those it knows.

use std::path::PathBuf;

use halter_core::clock::SystemClock;
use halter_core::model_list::{LocalModel, ModelList, ToolCalls};
use halter_core::profile::{ModelSettings, Prices, Profile};
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{LlamaModel, LlamaSetup, NO_TOOL_CALLS, ProgramArchive, ProgramSource};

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
        long_prompts: Vec::new(),
        peak_hours: Vec::new(),
    });
    profile.model.reads_pictures.get_or_insert(false);
}

/// Whether Halter runs models on this machine for a session with the sandbox `setting`.
pub(crate) fn runs_models(setting: SandboxSetting) -> bool {
    match setting {
        SandboxSetting::Os => ProgramArchive::for_this_machine().is_some(),
        SandboxSetting::Outside => false,
    }
}

/// The models of `list` that a session with the sandbox `setting` could run now, as far as that
/// shows without reading their files.
pub(crate) fn ready_here(list: &ModelList, setting: SandboxSetting) -> Vec<LocalModel> {
    if !runs_models(setting) {
        return Vec::new();
    }
    let is_there = |model: &&LocalModel| model.files.iter().all(|file| file.path.is_file());
    list.local.iter().filter(is_there).cloned().collect()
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
    if can_call_no_tools(known) {
        return Err(NO_TOOL_CALLS.to_owned());
    }
    set_up(known.clone(), window_tokens, home, session.id)
}

/// Sets up the model on this machine whose first file is `file_sha256`, with the window it gets here,
/// outside any session, for its test. It fails as `local_model` does.
pub(crate) fn model_to_test(file_sha256: &str) -> Result<LlamaModel<SystemClock>, String> {
    let home = halter_home()?;
    let list = ModelList::read(&home).map_err(|error| error.to_string())?;
    let known = list.local_model(file_sha256);
    let known = known.ok_or("Halter no longer has it in its list")?.clone();
    let window_tokens = known.window_tokens;
    set_up(known, window_tokens, home, LlamaSetup::TESTER)
}

/// Whether the test of `model` told that it can't call tools.
pub(crate) fn can_call_no_tools(model: &LocalModel) -> bool {
    model
        .test
        .is_some_and(|test| test.tool_calls == ToolCalls::Fail)
}

fn set_up(
    model: LocalModel,
    window_tokens: u64,
    home: PathBuf,
    session: &str,
) -> Result<LlamaModel<SystemClock>, String> {
    let archive = ProgramArchive::for_this_machine()
        .ok_or("Halter has no build of llama.cpp for this machine")?;
    Ok(LlamaModel::new(
        LlamaSetup {
            model,
            program: ProgramSource::new(archive).map_err(|error| error.to_string())?,
            window_tokens,
            home,
            sandbox: sandbox_program()?,
            session: session.to_owned(),
        },
        SystemClock,
    ))
}

#[cfg(test)]
mod tests {
    use halter_core::model_list::LocalFile;

    use super::*;

    #[test]
    fn a_model_is_ready_where_a_sandbox_is_and_all_its_files_are() {
        let folder = std::env::temp_dir().join(format!("halter-ready-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (here, other) = (folder.join("here.gguf"), folder.join("other.gguf"));
        std::fs::write(&here, "made up").unwrap();
        std::fs::write(&other, "made up").unwrap();
        let files = |paths: &[&std::path::Path]| {
            let files = paths.iter();
            files
                .map(|path| LocalFile::at(path.to_path_buf(), "a".repeat(64)).unwrap())
                .collect()
        };
        let model = |id: &str, files| LocalModel {
            id: id.to_owned(),
            files,
            window_tokens: 65_536,
            template: None,
            test: None,
        };
        let mut list = ModelList::default();
        list.local.push(model("whole", files(&[&here])));
        list.local
            .push(model("lacks-a-part", files(&[&here, &other])));
        std::fs::remove_file(&other).unwrap();
        let ready = ready_here(&list, SandboxSetting::Os);
        let ids: Vec<_> = ready.iter().map(|model| model.id.as_str()).collect();
        let wanted: &[&str] = if ProgramArchive::for_this_machine().is_some() {
            &["whole"]
        } else {
            &[]
        };
        assert_eq!(ids, wanted);
        assert_eq!(ready_here(&list, SandboxSetting::Outside), []);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
