//! Adds a model that is on this machine already, after the checks that a download gets.

use std::path::{Path, PathBuf};

use halter_core::clock::SystemClock;
use halter_core::model_list::{LocalFile, LocalModel, ModelList};
use halter_models::{ModelOnDisk, checksum, model_at, model_fit, template_in};

use super::get::{agreed, ending};
use crate::exit::Outcome;
use crate::hub_work::{Came, tested};
use crate::open_models::{DownloadsHere, free_name};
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
    let path = path.canonicalize();
    let path = path.map_err(|error| cannot(error.to_string()))?;
    let ModelOnDisk {
        files,
        bytes,
        headers,
    } = model_at(&path);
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
    let model = noted(home, begun, files).await.map_err(cannot)?;
    let file_sha256 = model.file_sha256().unwrap_or_default();
    print("The file checks passed.\n")?;
    let test = tested(file_sha256).await;
    Ok(ending(&Came { id: model.id, test }))
}

/// Reads `files` to their end and puts `model` with them on the list in `home`, under another name where
/// its own is taken. Gives the model as it is there.
async fn noted(home: &Path, model: LocalModel, files: Vec<PathBuf>) -> Result<LocalModel, String> {
    let mut read = Vec::new();
    for file in files {
        // Its size and date come first, so that a change during the reading shows at the next start.
        let before = LocalFile::at(file, String::new()).map_err(|error| error.to_string())?;
        let sha256 = checksum(&before.path).await;
        let sha256 = sha256.map_err(|error| error.to_string())?;
        read.push(LocalFile { sha256, ..before });
    }
    let list = ModelList::read(home).map_err(|why| why.to_string())?;
    let sums: Vec<_> = read.iter().map(|file| file.sha256.as_str()).collect();
    let model = LocalModel {
        id: free_name(&list, &sums, &[model.id]),
        files: read,
        ..model
    };
    let added = ModelList::add_local_model(home, model.clone(), &SystemClock).await;
    added.map_err(|why| why.to_string())?;
    Ok(model)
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
        let first = noted(&home, begun.clone(), vec![one.clone()])
            .await
            .unwrap();
        assert_eq!(first.id, "example");
        assert_eq!(first.file_sha256(), Some(sha256_hex(b"one").as_str()));
        assert_eq!(first.template, begun.template);
        // The same file keeps its name, and another one gets a name that is free.
        let again = noted(&home, begun.clone(), vec![one]).await.unwrap();
        let second = noted(&home, begun, vec![other]).await.unwrap();
        let start = &sha256_hex(b"other")[..8];
        assert_eq!(second.id, format!("example-{start}"));
        assert_eq!(ModelList::read(&home).unwrap().local, [again, second]);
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
        ] {
            assert_eq!(name_of(file), name);
        }
    }
}
