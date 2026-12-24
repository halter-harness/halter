//! Adds a model that is on this machine already, after the checks that a download gets.

use std::io;
use std::path::{Path, PathBuf};

use halter_core::clock::SystemClock;
use halter_core::model_list::{LocalFile, LocalModel, ModelList};
use halter_models::{ModelOnDisk, checksum, model_at, model_fit, template_in};

use super::get::{agreed, ending};
use crate::exit::Outcome;
use crate::hub_work::{Came, tested};
use crate::open_models::{DownloadsHere, file_places, free_name, model_folder};
use crate::page_command::{Ending, width};
use crate::page_lines::safe;
use crate::typed_answer::print;
use crate::ui::model_page::offer_page::PageText;

/// Adds the model whose file is at `path` to the list in `home` once the user agreed. Its files stay
/// where they are.
pub(super) async fn add(
    path: &Path,
    home: &Path,
    here: &DownloadsHere,
    yes: bool,
) -> Result<Ending, Outcome> {
    let cannot = |why: String| Outcome::CannotRun(safe(&format!("{}: {why}", path.display())));
    // A link keeps its name, which tells the model and its parts where the file it leads to doesn't.
    let path = std::path::absolute(path);
    let path = path.map_err(|error| cannot(error.to_string()))?;
    let as_it_is = |files: Vec<PathBuf>| {
        let files = files.into_iter();
        let files = files.map(|file| LocalFile::at(file, String::new()));
        files.collect::<Result<Vec<_>, _>>()
    };
    // Their dates come before all else, so that a change after the user looked is noticed.
    let ModelOnDisk { files, .. } = model_at(&path);
    let files = as_it_is(files).map_err(|error| cannot(error.to_string()))?;
    let ModelOnDisk { bytes, headers, .. } = model_at(&path);
    let headers = headers.map_err(|why| cannot(why.to_string()))?;
    let fit = model_fit(&headers, &here.machine);
    let (Some(first), Some(fit)) = (headers.first(), fit) else {
        return Err(cannot(
            "its context window is too small for Halter".to_owned(),
        ));
    };
    let template = template_in(first);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let page = PageText::of_file((&name, bytes), &fit, template, here, width());
    if !agreed(&page, "Use it?", false, yes).await? {
        return Ok((
            String::new(),
            Outcome::Shown("nothing was added".to_owned()),
        ));
    }
    print("Reading all of it for its SHA-256 checksum.\n")?;
    let begun = LocalModel {
        id: name_of(&name),
        files: Vec::new(),
        window_tokens: fit.window_tokens,
        template: template.map(str::to_owned),
        test: None,
    };
    let model = match noted(home, begun, files).await.map_err(cannot)? {
        Noted::New(model) => model,
        Noted::Known(id) => {
            let says = safe(&format!("Halter has this model already, as {id}"));
            return Ok((String::new(), Outcome::Shown(says)));
        }
    };
    let file_sha256 = model.file_sha256().unwrap_or_default();
    print("The file checks passed.\n")?;
    let test = tested(file_sha256).await;
    Ok(ending(&Came { id: model.id, test }))
}

/// What became of a model that the user agreed to.
#[derive(Debug, PartialEq)]
enum Noted {
    /// It is on the list like this.
    New(LocalModel),
    /// It was on the list with other files, under this name, and stays so.
    Known(String),
}

/// Reads `files` to their end and puts `model` with them on the list in `home`, under another name where
/// its own is taken. Fails when one of them is not as it was.
async fn noted(home: &Path, model: LocalModel, files: Vec<LocalFile>) -> Result<Noted, String> {
    let mut read = Vec::new();
    for file in files {
        let failed = |error: io::Error| error.to_string();
        let sha256 = checksum(&file.path).await.map_err(failed)?;
        let now = LocalFile::at(file.path.clone(), String::new()).map_err(failed)?;
        if now != file {
            return Err("it changed while Halter looked at it".to_owned());
        }
        read.push(LocalFile { sha256, ..file });
    }
    let list = ModelList::read(home).map_err(|why| why.to_string())?;
    let sums: Vec<_> = read.iter().map(|file| file.sha256.as_str()).collect();
    let first = sums.first().copied().unwrap_or_default();
    if let Some(known) = list.local_model(first).filter(|it| is_here(&it.files)) {
        return Ok(Noted::Known(known.id.clone()));
    }
    let model = LocalModel {
        id: free_name(&list, &sums, &[model.id]),
        files: read.clone(),
        ..model
    };
    let mut unfinished = list.unfinished.iter();
    if let Some(begun) = unfinished.find(|it| it.file_sha256() == Some(first)) {
        // The whole model is here, so what came of it is of no use, and the list forgets it below.
        // Unless it is that download, which was killed before it was noted.
        let its_own = file_places(home, begun);
        let resolved = |file: &PathBuf| file.canonicalize().ok();
        let added: Vec<_> = read
            .iter()
            .filter_map(|file| resolved(&file.path))
            .collect();
        let is_added = its_own
            .iter()
            .filter_map(resolved)
            .any(|file| added.contains(&file));
        if !is_added {
            let deleted = model_folder(home).delete(&its_own);
            deleted.map_err(|why| format!("its download can't be ended: {why}"))?;
        }
    }
    let added = ModelList::add_local_model(home, model.clone(), &SystemClock).await;
    added.map_err(|why| why.to_string())?;
    Ok(Noted::New(model))
}

/// Whether all of `files` are as they were.
fn is_here(files: &[LocalFile]) -> bool {
    let as_now = |file: &LocalFile| LocalFile::at(file.path.clone(), file.sha256.clone());
    files
        .iter()
        .all(|file| as_now(file).is_ok_and(|now| now == *file))
}

/// What a model is called after its file `name`: without the ending, and without the number of its part.
fn name_of(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let is_number = |text: &str| text.len() == 5 && text.bytes().all(|it| it.is_ascii_digit());
    let whole = stem.rsplit_once("-of-").and_then(|(start, count)| {
        let (whole, part) = start.rsplit_once('-')?;
        (is_number(count) && is_number(part)).then_some(whole)
    });
    whole.unwrap_or(stem).to_owned()
}

#[cfg(test)]
mod tests {
    use halter_core::model_list::{UnfinishedFile, UnfinishedModel};
    use halter_core::sha256::sha256_hex;

    use super::*;

    #[tokio::test]
    async fn a_model_from_the_disk_is_noted_with_its_checksums_and_a_name_of_its_own() {
        let folder = std::env::temp_dir().join(format!("halter-from-disk-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let keep = |name: &str| {
            let file = folder.join(name);
            std::fs::write(&file, name).unwrap();
            file
        };
        let (one, other) = (keep("one"), keep("other"));
        let begun = LocalModel {
            id: "example".to_owned(),
            files: Vec::new(),
            window_tokens: 65_536,
            template: Some("a template".to_owned()),
            test: None,
        };
        let home = folder.join("home");
        let at = |file: &PathBuf| LocalFile::at(file.clone(), String::new()).unwrap();
        let first = noted(&home, begun.clone(), vec![at(&one)]).await.unwrap();
        let Noted::New(first) = first else {
            panic!("{first:?}");
        };
        assert_eq!(first.id, "example");
        assert_eq!(first.file_sha256(), Some(sha256_hex(b"one").as_str()));
        assert_eq!(first.template, begun.template);
        // The same model from elsewhere changes nothing while its first files are here.
        let copy = keep("copy");
        std::fs::write(&copy, "one").unwrap();
        let known = noted(&home, begun.clone(), vec![at(&copy)]).await.unwrap();
        assert_eq!(known, Noted::Known("example".to_owned()));
        let second = noted(&home, begun.clone(), vec![at(&other)]).await.unwrap();
        let Noted::New(second) = second else {
            panic!("{second:?}");
        };
        let start = &sha256_hex(b"other")[..8];
        assert_eq!(second.id, format!("example-{start}"));
        let local = || ModelList::read(&home).unwrap().local;
        assert_eq!(local(), [first, second]);
        std::fs::remove_file(&one).unwrap();
        let moved = noted(&home, begun.clone(), vec![at(&copy)]).await.unwrap();
        let Noted::New(moved) = moved else {
            panic!("{moved:?}");
        };
        assert_eq!(
            (moved.id.as_str(), &moved.files[0].path),
            ("example", &copy)
        );

        // The files of a download that was killed right at its end, and then those of one part way.
        let begun_at = |name: &str| UnfinishedModel {
            id: name.to_owned(),
            repository: format!("example-lab/{name}"),
            commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            files: vec![UnfinishedFile {
                path: format!("{name}.gguf"),
                bytes: 5,
                sha256: sha256_hex(name.as_bytes()),
            }],
            window_tokens: 65_536,
            template: None,
        };
        for name in ["whole", "partly"] {
            let download = begun_at(name);
            let place = file_places(&home, &download).remove(0);
            std::fs::create_dir_all(place.parent().unwrap()).unwrap();
            ModelList::add_unfinished(&home, download, &SystemClock)
                .await
                .unwrap();
            let (added, kept) = if name == "whole" {
                std::fs::write(&place, name).unwrap();
                (place.clone(), place)
            } else {
                let part = place.with_added_extension("part");
                std::fs::write(&part, "par").unwrap();
                (keep(name), part)
            };
            let model = noted(&home, begun.clone(), vec![at(&added)]).await;
            assert!(matches!(model, Ok(Noted::New(_))), "{model:?}");
            assert_eq!(kept.exists(), name == "whole");
        }
        assert_eq!(ModelList::read(&home).unwrap().unfinished, []);

        let looked_at = at(&other);
        std::fs::write(&other, "something else").unwrap();
        let changed = noted(&home, begun, vec![looked_at]).await;
        assert_eq!(changed.unwrap_err(), "it changed while Halter looked at it");
        assert_eq!(local().len(), 4);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_model_is_named_after_its_file_without_the_number_of_the_part() {
        for (file, name) in [
            ("example-Q4_K_M.gguf", "example-Q4_K_M"),
            ("example-1.5.gguf", "example-1.5"),
            ("example-00001-of-00003.gguf", "example"),
            ("one-of-many.gguf", "one-of-many"),
            ("example-1-of-3.gguf", "example-1-of-3"),
            ("example-00001-of-3.gguf", "example-00001-of-3"),
        ] {
            assert_eq!(name_of(file), name);
        }
    }
}
