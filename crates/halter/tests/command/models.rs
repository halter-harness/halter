//! `halter models` from a shell, with made-up files and no network.

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use halter_core::file_lock::FileLock;
use halter_core::model_list::{LocalFile, LocalModel, ModelList, UnfinishedFile, UnfinishedModel};
use halter_core::profile::Profile;
use halter_core::sha256::sha256_hex;

use crate::dialog::Dialog;
use crate::scratch::{Scratch, last_error_line, output};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// Whether llama.cpp has a program for this machine, so that a model from a file is ready.
const RUNS_MODELS: bool = cfg!(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64")
));

/// A home folder with one model that Halter downloaded, one in another tool's folder and one
/// whose download has not ended.
struct Known {
    scratch: Scratch,
    downloaded: PathBuf,
    of_another_tool: PathBuf,
}

impl Known {
    fn new() -> Known {
        let scratch = Scratch::on_disk("http://127.0.0.1:9/v1");
        let home = scratch.path().join("home/.halter");
        let of_repository = |name: &str| home.join("models/example-lab").join(name).join(COMMIT);
        let downloaded = of_repository("downloaded").join("downloaded.gguf");
        let of_another_tool = scratch.path().join("tool/other.gguf");
        let begun = of_repository("begun").join("begun.gguf.part");
        let mut list = ModelList::default();
        for (id, path) in [("downloaded", &downloaded), ("other", &of_another_tool)] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, id).unwrap();
            list.local.push(LocalModel {
                id: id.to_owned(),
                files: vec![LocalFile::at(path.clone(), sha256_hex(id.as_bytes())).unwrap()],
                window_tokens: 65_536,
                template: None,
                test: None,
            });
        }
        fs::create_dir_all(begun.parent().unwrap()).unwrap();
        fs::write(begun, "beg").unwrap();
        list.unfinished.push(UnfinishedModel {
            id: "begun".to_owned(),
            repository: "example-lab/begun".to_owned(),
            commit: COMMIT.to_owned(),
            files: vec![UnfinishedFile {
                path: "begun.gguf".to_owned(),
                bytes: 5,
                sha256: sha256_hex(b"begun"),
            }],
            window_tokens: 65_536,
            template: None,
        });
        fs::write(home.join("models.toml"), toml::to_string(&list).unwrap()).unwrap();
        Known {
            scratch,
            downloaded,
            of_another_tool,
        }
    }

    fn home(&self) -> PathBuf {
        self.scratch.path().join("home/.halter")
    }

    fn models(&self, args: &[&str]) -> Output {
        output(self.scratch.halter(&[&["models"], args].concat()))
    }

    /// Runs the command and gives its last line, which says that it went well.
    fn went_well(&self, args: &[&str]) -> String {
        let ended = self.models(args);
        let last = last_error_line(&ended);
        assert!(ended.status.success(), "{last}");
        last
    }

    fn refused(&self, args: &[&str]) -> String {
        let ended = self.models(args);
        assert_eq!(ended.status.code(), Some(2));
        last_error_line(&ended)
    }

    /// The model of new sessions.
    fn default(&self) -> String {
        let text = fs::read_to_string(self.home().join("profile.toml")).unwrap();
        Profile::from_toml(&text).unwrap().model.id
    }

    fn list(&self) -> ModelList {
        ModelList::read(&self.home()).unwrap()
    }
}

#[test]
fn the_list_says_where_each_model_runs_and_which_one_new_sessions_use() {
    let known = Known::new();
    let ended = known.models(&[]);
    if !RUNS_MODELS {
        let none = "No model was used yet. Start one with halter, or get one with halter models \
                    get.\n\n";
        assert_eq!(String::from_utf8(ended.stdout).unwrap(), none);
        return;
    }
    let machine = if cfg!(target_os = "macos") {
        "this Mac"
    } else {
        "this machine"
    };
    let tool = known.of_another_tool.parent().unwrap().display();
    let headings = format!(
        "Model        {:<1$}   Size on disk",
        "Runs on",
        machine.len()
    );
    let table = format!(
        "{headings}\ndownloaded   {machine}   10 bytes\nother        {machine}   5 bytes, in {tool}\n\n"
    );
    assert_eq!(String::from_utf8(ended.stdout.clone()).unwrap(), table);
    let last = last_error_line(&ended);
    assert_eq!(last, "halter: no model is chosen for new sessions yet");

    let says = known.went_well(&["use", "oth"]);
    assert_eq!(
        says,
        format!("halter: new sessions use other, which runs on {machine}")
    );
    assert_eq!(known.default(), "other");
    assert_eq!(known.went_well(&[]), "halter: new sessions use other");
}

#[test]
fn a_name_that_picks_no_model_changes_nothing() {
    let known = Known::new();
    if RUNS_MODELS {
        let both = known.refused(&["use", "o"]);
        assert_eq!(
            both,
            "halter: o is in the names of several models: downloaded, other"
        );
    }
    let none = known.refused(&["use", "missing"]);
    assert_eq!(
        none,
        "halter: no model that is ready has missing in its name; halter models lists them"
    );
    assert!(!known.home().join("profile.toml").exists());
    // Deleting takes the whole name.
    let missing = known.refused(&["remove", "oth"]);
    assert_eq!(
        missing,
        "halter: Halter has no model called oth on this machine; it has downloaded, other, begun"
    );
}

#[test]
fn a_removed_model_is_deleted_and_the_one_used_before_takes_its_place() {
    let known = Known::new();
    if !RUNS_MODELS {
        assert_eq!(
            known.went_well(&["remove", "downloaded"]),
            "halter: deleted 10 bytes"
        );
        return;
    }
    let used = "\n[[used]]\nid = \"other\"\nprovider = \"local\"\nfile_sha256 = \"CHECKSUM\"\n\
                last_used = \"2026-12-20T10:00:00Z\"\n";
    let file = known.home().join("models.toml");
    let text = fs::read_to_string(&file).unwrap();
    let used = used.replace("CHECKSUM", &sha256_hex(b"other"));
    fs::write(&file, text + &used).unwrap();
    known.went_well(&["use", "downloaded"]);

    let says = known.went_well(&["remove", "downloaded"]);
    assert_eq!(
        says,
        "halter: deleted 10 bytes; new sessions use other, the model used before it"
    );
    assert_eq!(known.default(), "other");
    let models = known.home().join("models/example-lab");
    assert!(!models.join("downloaded").exists());
    assert!(!known.downloaded.exists());

    // Another tool's file is not Halter's to delete, and nothing is left to take its place.
    let says = known.went_well(&["remove", "other"]);
    let tool = known.of_another_tool.parent().unwrap().display();
    assert_eq!(
        says,
        format!(
            "halter: took it off the list; its files stay in {tool}, since Halter didn't download \
             them; Halter asks for a model when you open the next session"
        )
    );
    assert!(known.of_another_tool.exists());
    let gone = "halter: new sessions have no model, since other is no longer here";
    assert_eq!(known.went_well(&[]), gone);
    known.refused(&["use", "other"]);

    let says = known.went_well(&["remove", "begun"]);
    assert_eq!(says, "halter: deleted 3 bytes");
    assert!(!models.exists());
    let list = known.list();
    assert!(list.local.is_empty() && list.unfinished.is_empty() && list.used.is_empty());
}

#[test]
fn another_model_does_not_stand_in_for_the_one_that_is_gone() {
    let known = Known::new();
    if !RUNS_MODELS {
        return;
    }
    known.went_well(&["use", "other"]);
    known.went_well(&["remove", "other"]);
    let gone = "halter: new sessions have no model, since other is no longer here";
    assert_eq!(known.went_well(&[]), gone);
}

#[test]
fn no_model_is_removed_while_a_session_runs_one() {
    let known = Known::new();
    let programs = known.home().join("llama.cpp");
    fs::create_dir_all(&programs).unwrap();
    fs::write(programs.join("run.session"), "made-up-session").unwrap();
    let lock = FileLock::try_take(&programs.join("run.lock")).unwrap();
    let why = known.refused(&["remove", "downloaded"]);
    assert_eq!(
        why,
        "halter: downloaded was not removed: session made-up-session runs a model, so close that \
         first"
    );
    assert!(known.downloaded.exists());
    assert_eq!(known.list().local.len(), 2);
    drop(lock);
}

#[test]
fn a_model_is_got_only_after_a_yes_from_someone_who_saw_it() {
    let known = Known::new();
    let file = known.of_another_tool.display().to_string();
    let why = ["example", &file].map(|name| known.refused(&["get", name]));
    if !RUNS_MODELS {
        let none = "halter: Halter runs no models here: llama.cpp has no program for this machine";
        assert_eq!(why, [none, none]);
        return;
    }
    assert_eq!(
        why[0],
        "halter: example is neither a file nor the name of a model on Hugging Face, such as \
         owner/name"
    );
    assert!(why[1].starts_with(&format!("halter: {file}: ")), "{why:?}");
}

/// A model file with one weight, which says that it takes conversations of 64K tokens.
fn model_file() -> Vec<u8> {
    let text = |text: &str| [&(text.len() as u64).to_le_bytes(), text.as_bytes()].concat();
    let file = [
        &b"GGUF"[..],
        &3_u32.to_le_bytes(),
        &1_u64.to_le_bytes(),
        &2_u64.to_le_bytes(),
        &text("general.architecture"),
        &8_u32.to_le_bytes(),
        &text("example"),
        &text("example.context_length"),
        &4_u32.to_le_bytes(),
        &65_536_u32.to_le_bytes(),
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
fn a_file_of_the_disk_is_shown_and_waits_for_someone_at_a_terminal() {
    if !RUNS_MODELS {
        return;
    }
    let known = Known::new();
    let file = known.scratch.path().join("found.gguf");
    fs::write(&file, model_file()).unwrap();
    let file = file.to_str().unwrap();
    let ended = known.models(&["get", file]);
    let shown = String::from_utf8_lossy(&ended.stdout);
    let page = "Use found.gguf?\n\nMade by          the file alone can't tell\nSize  ";
    assert!(shown.starts_with(page), "{shown}");
    let nobody = "halter: nobody is at a terminal to say yes; --yes says it for a model from a \
                  maker or an uploader that Halter knows";
    assert_eq!(last_error_line(&ended), nobody);
    let said_ahead = "halter: --yes counts only for a model from a maker or an uploader that \
                      Halter knows, and anybody else's needs a yes at a terminal";
    assert_eq!(known.refused(&["get", file, "--yes"]), said_ahead);

    let mut asked = Dialog::start(known.scratch.halter(&["models", "get", file]));
    asked.page_up_to("Use it? [y/N] ");
    let (status, end) = asked.end_with("n");
    assert_eq!(status, 0);
    assert!(end.ends_with("halter: nothing was added\n"), "{end}");
    assert_eq!(known.list().local.len(), 2);
}
