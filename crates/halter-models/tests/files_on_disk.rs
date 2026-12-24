//! Looks for model files in made-up folders of other tools.

#![expect(
    clippy::unwrap_used,
    reason = "a panic in a helper is a failed test, as in the tests themselves"
)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use halter_models::{
    FileProblem, ModelFileError, ModelOnDisk, folders_of_models, header_of, model_at,
    models_on_disk,
};

/// A folder that goes away with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("halter-files-on-disk-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Scratch(path)
    }

    fn keep(&self, path: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn found(&self) -> Vec<ModelOnDisk> {
        models_on_disk(std::slice::from_ref(&self.0))
    }

    fn paths(&self) -> Vec<Vec<PathBuf>> {
        self.found().into_iter().map(|model| model.files).collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A model file with the chat template `template` and one weight.
fn model_file(template: &str) -> Vec<u8> {
    part_of_model(template, 0, 1)
}

/// The same as the part `index` of `count`, counted from 0.
fn part_of_model(template: &str, index: u64, count: u64) -> Vec<u8> {
    let text = |text: &str| [&(text.len() as u64).to_le_bytes(), text.as_bytes()].concat();
    let file = [
        &b"GGUF"[..],
        &3_u32.to_le_bytes(),
        &1_u64.to_le_bytes(),
        &4_u64.to_le_bytes(),
        &text("split.no"),
        &10_u32.to_le_bytes(),
        &index.to_le_bytes(),
        &text("split.count"),
        &10_u32.to_le_bytes(),
        &count.to_le_bytes(),
        &text("general.architecture"),
        &8_u32.to_le_bytes(),
        &text("example"),
        &text("tokenizer.chat_template"),
        &8_u32.to_le_bytes(),
        &text(template),
        &text("only.weight"),
        &1_u32.to_le_bytes(),
        &1_u64.to_le_bytes(),
        &0_u32.to_le_bytes(),
        &0_u64.to_le_bytes(),
    ];
    let mut file = file.concat();
    file.resize(file.len().next_multiple_of(32) + 4, 0);
    file
}

#[test]
fn models_are_found_in_folders_with_what_their_headers_say() {
    let scratch = Scratch::new();
    let file = model_file("{{ messages }}");
    let good = scratch.keep("someone/example/a.gguf", &file);
    let bad = scratch.keep("someone/example/b.GGUF", b"no model");
    for other in ["a.safetensors", "a.gguf.part", "mmproj-a.gguf", "notes.txt"] {
        scratch.keep(&format!("someone/example/{other}"), &file);
    }
    let found = scratch.found();
    assert_eq!(scratch.paths(), [vec![good], vec![bad]]);
    assert_eq!(found[0].bytes, file.len() as u64);
    let header = &found[0].headers.as_ref().unwrap()[0];
    assert_eq!(header.chat_templates[0].text, "{{ messages }}");
    let problem = FileProblem::File(ModelFileError::OtherFormat);
    assert_eq!(found[1].headers, Err(problem));
}

#[test]
fn a_file_that_several_names_lead_to_counts_once() {
    let scratch = Scratch::new();
    let bytes = scratch.keep("models--example/blobs/0123", &model_file(""));
    let versions = scratch.0.join("models--example/snapshots");
    for version in ["one", "two"] {
        fs::create_dir_all(versions.join(version)).unwrap();
        symlink(&bytes, versions.join(version).join("a.gguf")).unwrap();
    }
    symlink("nowhere", versions.join("one/gone.gguf")).unwrap();
    // A loop, if links to folders were followed.
    symlink(&scratch.0, versions.join("one/again")).unwrap();
    let paths = scratch.paths();
    assert_eq!(paths.len(), 1);
    assert_eq!(
        fs::canonicalize(&paths[0][0]).unwrap(),
        fs::canonicalize(bytes).unwrap()
    );
}

#[test]
fn a_split_model_is_one_model_and_needs_all_its_parts() {
    let scratch = Scratch::new();
    let [one, two] = [0, 1].map(|index| part_of_model("", index, 2));
    let first = scratch.keep("whole/a-00001-of-00002.gguf", &one);
    let second = scratch.keep("whole/a-00002-of-00002.gguf", &two);
    scratch.keep("lacks/a-00001-of-00002.gguf", &one);
    // Its name doesn't say that it is a part, but its header does.
    let renamed = scratch.keep("renamed.gguf", &two);
    let found = scratch.found();
    assert_eq!(scratch.paths(), [vec![renamed], vec![first, second]]);
    assert_eq!(found[0].headers, Err(FileProblem::LacksParts));
    assert_eq!(found[1].bytes, (one.len() + two.len()) as u64);
    assert_eq!(found[1].headers.as_ref().map(Vec::len), Ok(2));
}

#[test]
fn a_header_is_read_however_long_it_is() {
    let scratch = Scratch::new();
    let long = "x".repeat(3_000_000);
    let path = scratch.keep("a.gguf", &model_file(&long));
    let header = header_of(&path).unwrap();
    assert_eq!(header.chat_templates[0].text.len(), long.len());
    let mut extra = model_file("");
    extra.resize(5_000, 0);
    let path = scratch.keep("b.gguf", &extra);
    let refused = header_of(&path);
    let more = |problem: &FileProblem| {
        matches!(
            problem,
            FileProblem::File(ModelFileError::MoreAfterTheEnd { .. })
        )
    };
    assert!(refused.as_ref().is_err_and(more), "{refused:?}");
    let cut = scratch.keep("c.gguf", &model_file("")[..40]);
    assert!(matches!(header_of(&cut), Err(FileProblem::File(_))));
    let gone = header_of(&scratch.0.join("gone.gguf"));
    assert!(matches!(gone, Err(FileProblem::Unreadable(_))));
}

#[test]
fn the_folders_of_the_tools_move_with_their_variables() {
    let home = Path::new("/home/example");
    let usual = folders_of_models(home, |_| None);
    for folder in [
        ".cache/huggingface/hub",
        ".lmstudio/models",
        ".cache/llama.cpp",
    ] {
        assert!(usual.contains(&home.join(folder)), "{folder}");
    }
    let one = |name: &'static str| {
        folders_of_models(home, move |asked| (asked == name).then(|| "/large".into()))
    };
    for (name, folder) in [
        ("HF_HOME", "/large/hub"),
        ("HF_HUB_CACHE", "/large"),
        ("HUGGINGFACE_HUB_CACHE", "/large"),
        ("XDG_CACHE_HOME", "/large/huggingface/hub"),
        ("XDG_CACHE_HOME", "/large/llama.cpp"),
        ("LLAMA_CACHE", "/large"),
    ] {
        assert!(one(name).contains(&PathBuf::from(folder)), "{name}");
    }
    assert_eq!(folders_of_models(home, |_| Some("here".into())), usual);
}

#[test]
fn a_whole_split_model_is_found_beside_an_older_version_that_lacks_a_part() {
    let scratch = Scratch::new();
    let parts = ["00001", "00002", "00003"].map(|part| {
        let blob = scratch.keep(&format!("blobs/{part}"), &model_file(part));
        (blob, format!("a-{part}-of-00003.gguf"))
    });
    for (version, count) in [("older", 2), ("whole", 3)] {
        let version = scratch.0.join("snapshots").join(version);
        fs::create_dir_all(&version).unwrap();
        for (blob, name) in &parts[..count] {
            symlink(blob, version.join(name)).unwrap();
        }
    }
    let whole = |(_, name): &(PathBuf, String)| scratch.0.join("snapshots/whole").join(name);
    assert_eq!(
        scratch.paths(),
        [parts.iter().map(whole).collect::<Vec<_>>()]
    );
}

#[test]
fn folders_that_hold_no_models_are_not_searched() {
    let scratch = Scratch::new();
    for folder in ["datasets--a", "spaces--a", "models--a/blobs", "1/2/3/4/5/6"] {
        scratch.keep(&format!("{folder}/a.gguf"), &model_file(""));
    }
    let deep = scratch.keep(
        "models--a/snapshots/one/folder/again/a.gguf",
        &model_file(""),
    );
    assert_eq!(scratch.paths(), [vec![deep]]);
}

#[test]
fn a_file_stands_for_all_parts_of_its_model() {
    let scratch = Scratch::new();
    let part = |index| part_of_model("{{ messages }}", index, 2);
    let first = scratch.keep("a-00001-of-00002.gguf", &part(0));
    let alone = scratch.keep("b.gguf", &model_file("{{ messages }}"));
    assert_eq!(
        model_at(&first).headers,
        Err(header_of(&scratch.0.join("a-00002-of-00002.gguf")).unwrap_err())
    );
    let second = scratch.keep("a-00002-of-00002.gguf", &part(1));
    let whole = model_at(&second);
    assert_eq!(whole.files, [first, second]);
    assert_eq!(whole.bytes, 2 * part(0).len() as u64);
    assert_eq!(whole.headers.unwrap().len(), 2);
    assert_eq!(model_at(&alone).files, [alone]);
}
