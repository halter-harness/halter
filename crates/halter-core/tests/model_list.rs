//! The list of added servers and used models, read and changed through its file.

#![expect(
    clippy::unwrap_used,
    reason = "the helpers belong to the tests, where a panic is a failed test"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use halter_core::clock::ManualClock;
use halter_core::model::{Effort, Provider};
use halter_core::model_list::{
    AddedServer, LocalFile, LocalModel, ModelList, ModelListError, ModelSpeed, ModelTest,
    ToolCalls, UnfinishedFile, UnfinishedModel, UsedModel,
};
use halter_core::server_url::{ServerUrl, ServerUrlError};
use jiff::Timestamp;

/// A home folder of the test's own, removed when dropped.
struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-model-list-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        // Left over only if an earlier run was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Home(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        // What is left in the system's temporary folder does no harm.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clock() -> ManualClock {
    ManualClock::new(Timestamp::UNIX_EPOCH)
}

fn server(url: &str, name: &str) -> AddedServer {
    AddedServer {
        base_url: ServerUrl::parse(url).unwrap(),
        name: name.to_owned(),
        provider: Provider::OpenaiCompatible,
        api_key_env: None,
    }
}

fn model(id: &str, base_url: Option<&str>, second: i64) -> UsedModel {
    UsedModel {
        id: id.to_owned(),
        provider: Provider::OpenaiCompatible,
        base_url: base_url.map(str::to_owned),
        api_key_env: Some("EXAMPLE_API_KEY".to_owned()),
        file_sha256: None,
        effort: Some(Effort::High),
        last_used: Timestamp::from_second(second).unwrap(),
    }
}

async fn add(home: &Path, url: &str, name: &str) {
    ModelList::add_server(home, server(url, name), &clock())
        .await
        .unwrap();
}

async fn note(home: &Path, model: UsedModel) {
    ModelList::note_use(home, model, &clock()).await.unwrap();
}

#[tokio::test]
async fn servers_and_models_are_there_at_the_next_read() {
    let folder = Home::new();
    let home = folder.path().join("halter");
    assert_eq!(ModelList::read(&home).unwrap(), ModelList::default());

    add(&home, "http://localhost:11434/v1", "Ollama").await;
    note(&home, model("example-large", None, 60)).await;
    add(&home, "https://models.example.com/v1", "Our server").await;

    let list = ModelList::read(&home).unwrap();
    assert_eq!(
        list.servers,
        [
            server("http://localhost:11434/v1", "Ollama"),
            server("https://models.example.com/v1", "Our server"),
        ]
    );
    assert_eq!(list.used, [model("example-large", None, 60)]);
    let rights = fs::metadata(home.join("models.toml"))
        .unwrap()
        .permissions();
    assert_eq!(rights.mode() & 0o777, 0o600);
}

#[tokio::test]
async fn a_server_added_again_takes_the_place_of_the_old_one() {
    let home = Home::new();
    add(home.path(), "http://localhost:8000/v1", "First").await;
    add(home.path(), "http://localhost:8080/v1", "Other").await;
    add(home.path(), "http://LOCALHOST:8000/v1/", "Second").await;

    let list = ModelList::read(home.path()).unwrap();
    let names: Vec<&str> = list.servers.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Second", "Other"]);
}

#[tokio::test]
async fn the_last_used_model_comes_first_and_only_once() {
    let home = Home::new();
    let here = Some("http://localhost:8000/v1");
    note(home.path(), model("small", None, 1)).await;
    note(home.path(), model("small", here, 2)).await;
    let elsewhere = Some("http://localhost:9000/v1");
    note(home.path(), model("small", elsewhere, 2)).await;
    note(home.path(), model("large", None, 3)).await;
    note(home.path(), model("small", None, 4)).await;
    note(
        home.path(),
        model("small", Some("http://LOCALHOST:8000/v1/"), 5),
    )
    .await;
    let here = Some("http://LOCALHOST:8000/v1/");

    // The same id at another endpoint is another model.
    assert_eq!(
        ModelList::read(home.path()).unwrap().used,
        [
            model("small", here, 5),
            model("small", None, 4),
            model("large", None, 3),
            model("small", elsewhere, 2),
        ]
    );
}

#[tokio::test]
async fn a_used_model_with_another_file_is_another_model() {
    let home = Home::new();
    let of_file = |digit: &str, second| UsedModel {
        provider: Provider::Local,
        api_key_env: None,
        file_sha256: Some(digit.repeat(64)),
        ..model("example-8b", None, second)
    };
    note(home.path(), of_file("a", 1)).await;
    note(home.path(), of_file("b", 2)).await;
    note(home.path(), of_file("a", 3)).await;
    let list = ModelList::read(home.path()).unwrap();
    assert_eq!(list.used, [of_file("a", 3), of_file("b", 2)]);
}

/// A model with a file of its own in `home` for each of `digits`, which its checksum repeats.
fn local(home: &Home, id: &str, digits: &[&str]) -> LocalModel {
    let file = |digit: &&str| {
        let path = home.path().join(format!("{id}-{digit}.gguf"));
        fs::write(&path, digit).unwrap();
        LocalFile::at(path, digit.repeat(64)).unwrap()
    };
    LocalModel {
        id: id.to_owned(),
        files: digits.iter().map(file).collect(),
        window_tokens: 65_536,
        template: None,
        test: None,
    }
}

#[tokio::test]
async fn a_local_model_is_found_by_its_first_file_and_added_once() {
    let home = Home::new();
    let models = [
        local(&home, "first", &["a", "b"]),
        local(&home, "second", &["b"]),
        local(&home, "again", &["a", "b"]),
    ];
    for model in models.clone() {
        ModelList::add_local_model(home.path(), model, &clock())
            .await
            .unwrap();
    }
    let list = ModelList::read(home.path()).unwrap();
    assert_eq!(list.local, [models[2].clone(), models[1].clone()]);
    assert_eq!(list.local_model(&"b".repeat(64)), Some(&models[1]));
    assert_eq!(list.local_model(&"c".repeat(64)), None);
}

/// A download of `id` whose only file has a checksum that repeats `digit`.
fn unfinished(id: &str, digit: &str) -> UnfinishedModel {
    UnfinishedModel {
        id: id.to_owned(),
        repository: format!("example-lab/{id}-GGUF"),
        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        files: vec![UnfinishedFile {
            path: format!("q4/{id}.gguf"),
            bytes: 7,
            sha256: digit.repeat(64),
        }],
        window_tokens: 65_536,
        template: None,
    }
}

#[tokio::test]
async fn a_download_is_on_the_list_until_its_model_is() {
    let home = Home::new();
    let mut again = unfinished("first", "a");
    again.window_tokens = 32_768;
    let begun = [
        unfinished("first", "a"),
        unfinished("second", "b"),
        unfinished("third", "c"),
        again.clone(),
    ];
    for model in begun.clone() {
        ModelList::add_unfinished(home.path(), model, &clock())
            .await
            .unwrap();
    }
    let read = || ModelList::read(home.path()).unwrap();
    assert_eq!(
        read().unfinished,
        [again, begun[1].clone(), begun[2].clone()]
    );
    ModelList::add_local_model(home.path(), local(&home, "first", &["a"]), &clock())
        .await
        .unwrap();
    assert_eq!(read().unfinished, [begun[1].clone(), begun[2].clone()]);
    assert_eq!(read().local.len(), 1);
}

#[tokio::test]
async fn a_download_that_leads_out_of_its_folder_or_can_not_be_checked_is_not_added() {
    let home = Home::new();
    let changed = |change: fn(&mut UnfinishedModel)| {
        let mut model = unfinished("example", "a");
        change(&mut model);
        model
    };
    for bad in [
        changed(|model| model.files.clear()),
        changed(|model| model.files[0].path = "../../profile.toml".to_owned()),
        changed(|model| model.files[0].path = "/etc/passwd".to_owned()),
        changed(|model| model.files[0].path = "./example.gguf".to_owned()),
        changed(|model| model.files[0].sha256 = "a".to_owned()),
        changed(|model| model.repository = "../example".to_owned()),
        changed(|model| model.repository = "example".to_owned()),
        changed(|model| model.repository = "example-lab/example/more".to_owned()),
        changed(|model| model.commit = "main".to_owned()),
        changed(|model| model.commit = "x".repeat(40)),
    ] {
        let added = ModelList::add_unfinished(home.path(), bad.clone(), &clock()).await;
        assert!(
            matches!(&added, Err(ModelListError::BadUnfinishedModel(id)) if id == "example"),
            "{added:?} for {bad:?}"
        );
    }
    let empty = changed(|model| model.template = Some("\n".to_owned()));
    let added = ModelList::add_unfinished(home.path(), empty, &clock()).await;
    assert!(matches!(added, Err(ModelListError::EmptyTemplate(id)) if id == "example"));
    assert_eq!(ModelList::read(home.path()).unwrap(), ModelList::default());
}

#[tokio::test]
async fn a_local_model_that_no_file_can_be_told_by_is_not_added() {
    let home = Home::new();
    let good = local(&home, "example", &["a", "b"]);
    let mut no_checksum = good.clone();
    no_checksum.files[1].sha256 = "b".to_owned();
    let mut no_whole_path = good.clone();
    no_whole_path.files[1].path = "b.gguf".into();
    let no_file = LocalModel {
        files: Vec::new(),
        ..good
    };
    for bad in [no_checksum, no_whole_path, no_file] {
        let added = ModelList::add_local_model(home.path(), bad, &clock()).await;
        assert!(matches!(added, Err(ModelListError::BadLocalModel(id)) if id == "example"));
    }
    assert_eq!(ModelList::read(home.path()).unwrap(), ModelList::default());
}

#[tokio::test]
async fn a_local_model_keeps_its_template_and_never_an_empty_one() {
    let home = Home::new();
    let mut model = local(&home, "example", &["a"]);
    model.template = Some("{% for message in messages %}\n\"\"\"{{ message }}\n".to_owned());
    ModelList::add_local_model(home.path(), model.clone(), &clock())
        .await
        .unwrap();
    model.template = Some(" \n".to_owned());
    let added = ModelList::add_local_model(home.path(), model.clone(), &clock()).await;
    assert!(matches!(added, Err(ModelListError::EmptyTemplate(id)) if id == "example"));
    let kept = ModelList::read(home.path()).unwrap().local[0]
        .template
        .clone();
    assert!(kept.unwrap().contains("\"\"\"{{ message }}\n"));
}

#[tokio::test]
async fn new_dates_change_nothing_else_in_the_list() {
    let home = Home::new();
    let mut model = local(&home, "example", &["a", "b"]);
    let other = local(&home, "other", &["b"]);
    let mut dated = model.files.clone();
    dated[1].changed = Timestamp::from_second(1_700_000_000).unwrap();
    // Another session gave it a template since the files were read.
    model.template = Some("{{ messages }}".to_owned());
    for model in [model.clone(), other.clone()] {
        ModelList::add_local_model(home.path(), model, &clock())
            .await
            .unwrap();
    }
    ModelList::note_dates(home.path(), &dated, &clock())
        .await
        .unwrap();
    model.files.clone_from(&dated);
    let expected = [model, other];
    assert_eq!(ModelList::read(home.path()).unwrap().local, expected);

    dated[0].path = home.path().join("elsewhere.gguf");
    dated[1].changed = Timestamp::from_second(1_800_000_000).unwrap();
    ModelList::note_dates(home.path(), &dated, &clock())
        .await
        .unwrap();
    assert_eq!(ModelList::read(home.path()).unwrap().local, expected);
}

#[test]
fn a_local_file_has_the_size_and_the_date_it_has_on_the_disk() {
    let home = Home::new();
    let path = home.path().join("example.gguf");
    fs::write(&path, "weights").unwrap();
    let written = Timestamp::from_millisecond(1_700_000_000_123).unwrap();
    let since_1970 = Duration::from_millis(1_700_000_000_123) + Duration::from_micros(456);
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + since_1970)
        .unwrap();
    let file = LocalFile::at(path.clone(), "a".repeat(64)).unwrap();
    assert_eq!((file.bytes, file.changed), (7, written));
    assert!(LocalFile::at(home.path().to_owned(), "a".repeat(64)).is_err());
    assert!(LocalFile::at(home.path().join("none"), "a".repeat(64)).is_err());
}

#[tokio::test]
async fn a_file_this_build_cannot_read_is_never_written_over() {
    let home = Home::new();
    let path = home.path().join("models.toml");
    for text in [
        "version = 2\n",
        "version = 1\nadded_later = true\n",
        "version = 1\n[[servers]]\nbase_url = \"http://models.example.com\"\nname = \"Plain\"\nprovider = \"openai-compatible\"\n",
        "not a list",
    ] {
        fs::write(&path, text).unwrap();
        let read = ModelList::read(home.path());
        assert!(
            matches!(read, Err(ModelListError::NotValid { .. })),
            "{text}"
        );
        let added = ModelList::add_server(
            home.path(),
            server("http://localhost:8000/v1", "Example"),
            &clock(),
        )
        .await;
        assert!(
            matches!(added, Err(ModelListError::NotValid { .. })),
            "{text}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
}

#[tokio::test]
async fn a_key_in_the_place_of_its_variable_is_neither_written_nor_read() {
    let home = Home::new();
    let pasted = "sk-made-Up-key";
    let as_server = AddedServer {
        api_key_env: Some(pasted.to_owned()),
        ..server("http://localhost:8000/v1", "Example")
    };
    let as_model = UsedModel {
        api_key_env: Some(pasted.to_owned()),
        ..model("small", None, 1)
    };
    for refused in [
        ModelList::add_server(home.path(), as_server, &clock()).await,
        ModelList::note_use(home.path(), as_model, &clock()).await,
    ] {
        let error = refused.unwrap_err();
        assert!(matches!(error, ModelListError::BadKeyVariable));
        assert!(!error.to_string().contains(pasted));
    }
    let path = home.path().join("models.toml");
    assert!(!path.exists());

    let text = format!(
        "version = 1\n[[servers]]\nbase_url = \"http://localhost:8000\"\nname = \"Example\"\nprovider = \"openai-compatible\"\napi_key_env = \"{pasted}\"\n"
    );
    fs::write(&path, text).unwrap();
    let read = ModelList::read(home.path());
    assert!(matches!(read, Err(ModelListError::BadKeyVariable)));
}

#[tokio::test]
async fn a_file_that_cannot_be_read_is_not_an_empty_list() {
    let home = Home::new();
    fs::create_dir(home.path().join("models.toml")).unwrap();
    let read = ModelList::read(home.path());
    assert!(matches!(read, Err(ModelListError::Unreadable { .. })));
}

/// The pause between two tries for the lock.
const BETWEEN_TRIES: Duration = Duration::from_millis(20);

/// The list's lock, held as another Halter would hold it.
fn held_lock(home: &Path) -> fs::File {
    let lock = fs::File::create(home.join("models.lock")).unwrap();
    lock.lock().unwrap();
    lock
}

#[tokio::test]
async fn a_change_waits_for_the_change_of_another_halter() {
    let home = Home::new();
    let lock = held_lock(home.path());
    let clock = clock();
    let let_go = async {
        clock.advance_through_sleep(BETWEEN_TRIES).await;
        lock.unlock().unwrap();
    };
    let (noted, ()) = tokio::join!(
        ModelList::note_use(home.path(), model("small", None, 1), &clock),
        let_go
    );
    noted.unwrap();
    assert_eq!(ModelList::read(home.path()).unwrap().used.len(), 1);
}

#[tokio::test]
async fn a_change_gives_up_on_a_halter_that_never_ends_its_own() {
    let home = Home::new();
    let _lock = held_lock(home.path());
    let clock = clock();
    let passing_time = async {
        loop {
            clock.advance_through_sleep(BETWEEN_TRIES).await;
        }
    };
    let noted = tokio::select! {
        noted = ModelList::note_use(home.path(), model("small", None, 1), &clock) => noted,
        () = passing_time => unreachable!("the loop has no end"),
    };
    assert!(matches!(noted, Err(ModelListError::InUse(_))));
    assert_eq!(ModelList::read(home.path()).unwrap(), ModelList::default());
}

#[test]
fn an_added_server_uses_https_unless_it_runs_on_this_machine() {
    for good in [
        "https://models.example.com/v1",
        "http://localhost:11434/v1",
        "http://127.0.0.1:8000",
        "http://[::1]:8000/v1",
    ] {
        assert_eq!(ServerUrl::parse(good).unwrap().as_str(), good);
    }
    for (bad, why) in [
        ("http://models.example.com/v1", ServerUrlError::NotEncrypted),
        ("http://192.168.1.20:8000/v1", ServerUrlError::NotEncrypted),
        ("http://localhost.example.com", ServerUrlError::NotEncrypted),
        ("ftp://localhost/v1", ServerUrlError::NotAnAddress),
        ("localhost:8000", ServerUrlError::NotAnAddress),
        ("", ServerUrlError::NotAnAddress),
        ("https://name@models.example.com", ServerUrlError::HoldsMore),
        (
            "https://:word@models.example.com",
            ServerUrlError::HoldsMore,
        ),
        (
            "https://models.example.com/v1?key=a",
            ServerUrlError::HoldsMore,
        ),
        ("https://models.example.com/v1#a", ServerUrlError::HoldsMore),
    ] {
        assert_eq!(ServerUrl::parse(bad), Err(why), "{bad}");
    }
}

#[tokio::test]
async fn a_model_that_shares_only_its_first_file_with_another_is_not_added() {
    let home = Home::new();
    let read = || ModelList::read(home.path()).unwrap();
    let whole = local(&home, "whole", &["a", "b"]);
    ModelList::add_local_model(home.path(), whole.clone(), &clock())
        .await
        .unwrap();
    let begun = |id, digits: &[&str]| {
        let mut model = unfinished(id, digits[0]);
        let others = digits[1..].iter();
        let files = others.map(|digit| unfinished(&format!("{id}-{digit}"), digit).files.remove(0));
        model.files.extend(files);
        model
    };
    let refused = |added: Result<(), ModelListError>, of: &str| {
        assert!(matches!(added, Err(ModelListError::OtherParts(id)) if id == of));
    };
    let other = local(&home, "other", &["a", "c"]);
    refused(
        ModelList::add_local_model(home.path(), other, &clock()).await,
        "whole",
    );
    refused(
        ModelList::add_unfinished(home.path(), begun("other", &["a"]), &clock()).await,
        "whole",
    );
    assert_eq!(read().local, [whole]);
    assert_eq!(read().unfinished, []);

    let first = begun("first", &["d", "e"]);
    for model in [first.clone(), begun("same", &["a", "b"])] {
        ModelList::add_unfinished(home.path(), model, &clock())
            .await
            .unwrap();
    }
    refused(
        ModelList::add_unfinished(home.path(), begun("other", &["d", "f"]), &clock()).await,
        "first",
    );
    refused(
        ModelList::add_local_model(home.path(), local(&home, "x", &["d"]), &clock()).await,
        "first",
    );
    assert_eq!(read().unfinished[0], first);
}

#[tokio::test]
async fn what_a_test_told_is_noted_at_its_model_alone() {
    let home = Home::new();
    let models = [
        local(&home, "first", &["a"]),
        local(&home, "second", &["b"]),
    ];
    for model in models.clone() {
        ModelList::add_local_model(home.path(), model, &clock())
            .await
            .unwrap();
    }
    let test = ModelTest {
        tool_calls: ToolCalls::Work,
        speed: Some(ModelSpeed {
            prompt_processing: 290,
            generation: 38,
        }),
    };
    for digit in ["b", "c"] {
        ModelList::note_test(home.path(), &digit.repeat(64), test, &clock())
            .await
            .unwrap();
    }
    let tested = LocalModel {
        test: Some(test),
        ..models[1].clone()
    };
    let list = ModelList::read(home.path()).unwrap();
    assert_eq!(list.local, [models[0].clone(), tested]);
}

#[tokio::test]
async fn a_model_that_is_forgotten_takes_its_uses_and_its_download_along() {
    let home = Home::new();
    let models = [
        local(&home, "first", &["a"]),
        local(&home, "second", &["b"]),
    ];
    for model in models.clone() {
        ModelList::add_local_model(home.path(), model, &clock())
            .await
            .unwrap();
    }
    ModelList::add_unfinished(home.path(), unfinished("begun", "c"), &clock())
        .await
        .unwrap();
    for digit in ["a", "b"] {
        let used = UsedModel {
            provider: Provider::Local,
            file_sha256: Some(digit.repeat(64)),
            ..model("example-8b", None, 1)
        };
        note(home.path(), used).await;
    }
    for (digit, downloads_left) in [("a", 1), ("c", 0), ("d", 0)] {
        ModelList::forget_model(home.path(), &digit.repeat(64), &clock())
            .await
            .unwrap();
        let list = ModelList::read(home.path()).unwrap();
        assert_eq!(list.unfinished.len(), downloads_left);
    }
    let list = ModelList::read(home.path()).unwrap();
    assert_eq!(list.local, [models[1].clone()]);
    assert_eq!(list.unfinished, []);
    let used: Vec<_> = list.used.iter().map(|it| it.file_sha256.clone()).collect();
    assert_eq!(used, [Some("b".repeat(64))]);
}
