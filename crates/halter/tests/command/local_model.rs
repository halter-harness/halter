//! Sessions on the screen whose model is a file that Halter runs. Nothing here gets as far as running
//! one: the tests are about whether Halter would.

use std::fs;
use std::path::{Path, PathBuf};

use halter_core::model_list::{LocalFile, LocalModel, ModelList, UnfinishedFile, UnfinishedModel};
use halter_core::sha256::sha256_hex;
use nix::sys::signal::Signal;

use crate::model_change::start_without_a_profile;
use crate::scratch::Scratch;
use crate::screen::{Last, OnTerminal};

const DOWN: &str = "\u{1b}[B";

/// Whether llama.cpp has a program for this machine, so that Halter runs models here.
const RUNS_MODELS: bool = cfg!(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64")
));

/// Halter's home folder.
fn home(scratch: &Scratch) -> PathBuf {
    scratch.path().join("home/.halter")
}

/// Puts the models `ids` into the list of those on this machine, each with a file of its own.
fn know_of(scratch: &Scratch, ids: &[&str]) {
    let mut list = ModelList::default();
    for id in ids {
        let path = scratch.path().join(format!("{id}.gguf"));
        fs::write(&path, id).unwrap();
        list.local.push(LocalModel {
            id: (*id).to_owned(),
            files: vec![LocalFile::at(path, sha256_hex(id.as_bytes())).unwrap()],
            window_tokens: 65_536,
            template: None,
        });
    }
    fs::create_dir_all(home(scratch)).unwrap();
    let text = toml::to_string(&list).unwrap();
    fs::write(home(scratch).join("models.toml"), text).unwrap();
}

/// Writes a profile for the model `id` of [`know_of`] to `file`.
fn write_profile(file: &Path, id: &str) {
    let checksum = sha256_hex(id.as_bytes());
    let text = format!(
        "schema_version = 1\n[model]\nprovider = \"local\"\nid = \"{id}\"\n\
         file_sha256 = \"{checksum}\"\nwindow_tokens = 65536\n"
    );
    fs::write(file, text).unwrap();
}

/// Opens the settings page and goes `rows` down in it, to the row that says `about`.
fn open_the_settings(halter: &mut OnTerminal, rows: usize, about: &str) {
    halter.press("/settings\r");
    halter.written.wait_for_a_row("Approvals");
    halter.press(&DOWN.repeat(rows));
    halter.written.wait_for_a_row(about);
}

#[test]
fn a_machine_without_a_build_of_llama_cpp_says_so_before_the_first_prompt() {
    if RUNS_MODELS {
        return;
    }
    let scratch = Scratch::on_disk("http://127.0.0.1:9/v1");
    know_of(&scratch, &["example-8b"]);
    write_profile(&home(&scratch).join("profile.toml"), "example-8b");
    let mut halter = OnTerminal::start_with_env(&scratch, &[], &[]);
    halter
        .written
        .wait_for_a_row("example-8b can't run, since Halter has no build of llama.cpp for");
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_session_whose_model_file_is_gone_goes_on_once_it_is_back() {
    if !RUNS_MODELS {
        return;
    }
    let scratch = Scratch::on_disk("http://127.0.0.1:9/v1");
    know_of(&scratch, &["example-8b"]);
    write_profile(&home(&scratch).join("profile.toml"), "example-8b");
    let file = scratch.path().join("example-8b.gguf");
    let elsewhere = scratch.path().join("elsewhere.gguf");
    fs::rename(&file, &elsewhere).unwrap();

    let mut halter = OnTerminal::start_with_env(&scratch, &[], &[]);
    halter
        .written
        .wait_for_a_row("Nothing can be sent yet: example-8b can't run");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    halter.press("fix the dates\r");
    halter
        .written
        .wait_for_a_row("example-8b can't run. /model says why.");
    fs::rename(&elsewhere, &file).unwrap();
    halter.press("\r");
    halter.written.wait_for_a_row("This session can go on now.");
    let (ended, written) = halter.end_with(Last::Keys("\u{3}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_reviewer_that_is_another_local_model_stops_neither_new_sessions_nor_the_open_one() {
    if !RUNS_MODELS {
        return;
    }
    let scratch = Scratch::on_disk("http://127.0.0.1:9/v1");
    know_of(&scratch, &["example-8b", "example-reviewer"]);
    write_profile(&home(&scratch).join("profile.toml"), "example-8b");
    let reviewer = scratch.path().join("reviewer.toml");
    write_profile(&reviewer, "example-reviewer");
    let policy = home(&scratch).join("policy.toml");
    let text = format!(
        "[search]\nenabled = false\n[notes]\npropose = false\n[review]\nprofile = \"{}\"\n",
        reviewer.display()
    );
    fs::write(&policy, &text).unwrap();
    let mut halter = OnTerminal::start_with_env(&scratch, &[], &[]);
    halter.written.wait_for_a_row("Type what you want done");

    let why = "Halter runs one model at a time";
    open_the_settings(&mut halter, 7, "choose who answers");
    halter.press("\r");
    halter.written.wait_for_a_row("Ask the reviewer model");
    halter.press(&format!("{DOWN}{DOWN}\r"));
    halter
        .written
        .wait_for_a_row("Let the reviewer model answer?");
    halter.press_until_a_row("y", why);
    assert_eq!(fs::read_to_string(&policy).unwrap(), text);

    // Written by hand it is there, and the open session is still not closed for what it can't get.
    fs::write(&policy, format!("when_asked = \"review\"\n{text}")).unwrap();
    halter.press("\u{1b}\u{1b}\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    open_the_settings(&mut halter, 5, "gets it from the next prompt on");
    halter.press("\r");
    halter.written.wait_for_a_row("On from the next prompt");
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("This session goes on without what you turned on");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_model_that_halter_can_run_is_picked_without_a_key_or_a_server() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9/v1");
    know_of(&scratch, &["example-8b"]);
    let profile = home(&scratch).join("profile.toml");

    let mut halter = start_without_a_profile(&scratch, &[]);
    halter.written.wait_for_a_row("example-8b");
    halter.press("\r");
    halter.written.wait_for_a_row("Type what you want done");
    let saved = fs::read_to_string(&profile).unwrap();
    assert!(saved.contains("provider = \"local\""), "{saved}");
    assert!(saved.contains(&sha256_hex(b"example-8b")), "{saved}");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

/// Whether Halter runs models on this machine, so that it offers to download one.
const RUNS_MODELS: bool = cfg!(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64")
));

/// Every server but those of this machine is behind a proxy that nobody runs, so a test never
/// reaches Hugging Face.
const NOTHING_REACHED: (&str, &str) = ("HTTPS_PROXY", "http://127.0.0.1:9");

/// Puts a model of which 3 of 5 MB are here into the list of those on this machine. Returns the
/// file that holds them.
fn begin_a_download(scratch: &Scratch) -> fs::File {
    let (repository, commit) = ("example-lab/begun-8b", "0123456789".repeat(4));
    let folder = home(scratch).join("models").join(repository).join(&commit);
    fs::create_dir_all(&folder).unwrap();
    let part = fs::File::create(folder.join("begun-8b.gguf.part")).unwrap();
    part.set_len(3_000_000).unwrap();
    let mut list = ModelList::default();
    list.unfinished.push(UnfinishedModel {
        id: "begun-8b".to_owned(),
        repository: repository.to_owned(),
        commit,
        files: vec![UnfinishedFile {
            path: "begun-8b.gguf".to_owned(),
            bytes: 5_000_000,
            sha256: "a".repeat(64),
        }],
        window_tokens: 65_536,
        template: None,
    });
    let text = toml::to_string(&list).unwrap();
    fs::write(home(scratch).join("models.toml"), text).unwrap();
    part
}

/// Opens the page of downloads with `keys` and goes on with the one whose file is `part`.
fn go_on(halter: &mut OnTerminal, keys: &str, part: &fs::File) {
    halter
        .written
        .wait_for_a_row("Download an open model   begun-8b is not finished.");
    halter.press(keys);
    halter.written.wait_for_a_row("go on with the download");
    assert!(halter.written.has_a_row("begun-8b       3.0 / 5.0 MB"));
    // As if another Halter had gone on with it: the page looks again once this one has ended.
    part.set_len(4_000_000).unwrap();
    halter.press("\r");
}

/// Stops the download on its page and searches for another model. Nothing comes, as no server is
/// reached.
fn stop_and_search(halter: &mut OnTerminal) {
    // It ends by itself where too little of the disk is free.
    let begun = ["stop the download", "4.0 / 5.0 MB"];
    halter.written.wait_for_a_row_with_any(&begun);
    halter.press("x");
    halter.written.wait_for_a_row("go on with the download");
    halter.written.wait_for_a_row("4.0 / 5.0 MB");
    halter.press("/coder\r");
    halter.written.wait_for_a_row("could not be reached");
}

#[test]
fn a_download_goes_on_and_stops_before_the_first_session() {
    if !RUNS_MODELS {
        return;
    }
    let scratch = Scratch::on_disk("http://127.0.0.1:9/v1");
    let part = begin_a_download(&scratch);
    let mut halter = start_without_a_profile(&scratch, &[NOTHING_REACHED]);
    go_on(&mut halter, "\r", &part);
    stop_and_search(&mut halter);
    halter.end_with(Last::Keys("\u{4}"));
}

#[test]
fn a_download_goes_on_and_stops_in_a_session() {
    if !RUNS_MODELS {
        return;
    }
    let scratch = Scratch::on_disk("http://127.0.0.1:9/v1");
    let part = begin_a_download(&scratch);
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[NOTHING_REACHED]);
    halter.written.wait_for_a_row("Type what you want done");
    halter.press("/model\r");
    let open_downloads = format!("{DOWN}\r");
    go_on(&mut halter, &open_downloads, &part);
    // The session goes on beside it.
    halter.written.wait_for_a_row("Type what you want done");
    halter.press("/model\r");
    halter.written.wait_for_a_row("Download an open model");
    halter.press(&open_downloads);
    stop_and_search(&mut halter);
    halter.end_with(Last::Signal(Signal::SIGTERM));
}
