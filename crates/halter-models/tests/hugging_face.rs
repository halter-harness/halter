//! Searches a made-up server that answers as Hugging Face does.

#![expect(
    clippy::unwrap_used,
    reason = "the made-up server belongs to the tests, where a panic is a failed test"
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::server_url::ServerUrl;
use halter_models::{HubError, HuggingFace, ModelLink, ModelPage, RepositoryFile, SearchText};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const WAIT: Duration = Duration::from_secs(10);
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const SEARCH: &str =
    "/api/models?search=example+8b&filter=gguf&sort=downloads&direction=-1&limit=50&full=true";

/// A server that answers each path with a stored status and text, and any other with 401, as the
/// site does. The text of a redirect is where it leads.
struct MadeUpSite {
    port: u16,
    site: HuggingFace,
    asked: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl MadeUpSite {
    async fn start(answers: Vec<(String, u16, String)>) -> MadeUpSite {
        let answers = answers
            .into_iter()
            .map(|(path, status, text)| (path, (status, text)));
        let answers: Arc<HashMap<_, _>> = Arc::new(answers.collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let address = ServerUrl::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&asked);
        let task = tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                tokio::spawn(answer(connection, Arc::clone(&answers), Arc::clone(&noted)));
            }
        });
        MadeUpSite {
            port,
            site: HuggingFace::at(&address).unwrap(),
            asked,
            task,
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Drop for MadeUpSite {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn answer(
    mut connection: TcpStream,
    answers: Arc<HashMap<String, (u16, String)>>,
    noted: Arc<Mutex<Vec<String>>>,
) {
    let mut request = String::new();
    let mut buffer = [0; 4096];
    while !request.contains("\r\n\r\n") {
        let read = connection.read(&mut buffer).await.unwrap();
        if read == 0 {
            return;
        }
        request.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }
    let path = request.split(' ').nth(1).unwrap().to_owned();
    let missing = (401, "{}".to_owned());
    let (status, text) = answers.get(&path).unwrap_or(&missing);
    noted.lock().unwrap().push(path);
    let location = if (300..400).contains(status) {
        format!("location: {text}\r\n")
    } else {
        String::new()
    };
    let reply = format!(
        "HTTP/1.1 {status} Made Up\r\n{location}content-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
    connection.write_all(reply.as_bytes()).await.unwrap();
}

/// A file of a repository, with a checksum made of `digit`.
fn listed(path: &str, bytes: u64, digit: char) -> Value {
    let sha256 = digit.to_string().repeat(64);
    json!({
        "rfilename": path,
        "blobId": COMMIT,
        "size": bytes,
        "lfs": {"sha256": sha256, "size": bytes, "pointerSize": 135},
    })
}

fn file(path: &str, bytes: u64, digit: char) -> RepositoryFile {
    RepositoryFile {
        path: path.to_owned(),
        bytes,
        sha256: digit.to_string().repeat(64),
    }
}

/// What the site answers about the model `id` with these files.
fn page_answer(id: &str, files: &[Value]) -> Value {
    json!({
        "_id": "0123456789abcdef01234567",
        "id": id,
        "sha": COMMIT,
        "gated": false,
        "pipeline_tag": "text-generation",
        "downloads": 1200,
        "cardData": {"license": "apache-2.0", "base_model": ["example-lab/example-8b"]},
        "siblings": files,
    })
}

fn path_of(id: &str) -> String {
    format!("/api/models/{id}?blobs=true")
}

/// The page read from `answer`.
async fn read(answer: Value) -> Result<ModelPage, HubError> {
    let id = "example-lab/example-8b-GGUF";
    let site = MadeUpSite::start(vec![(path_of(id), 200, answer.to_string())]).await;
    site.site.page(&ModelLink::named(id).unwrap(), WAIT).await
}

fn link(typed: &str) -> ModelLink {
    match SearchText::of(typed) {
        SearchText::Link(link) => link,
        other @ (SearchText::Words(_) | SearchText::OtherVersion | SearchText::OtherLink) => {
            panic!("{typed} is {other:?}")
        }
    }
}

#[tokio::test]
async fn a_search_shows_the_models_that_can_chat_with_their_files() {
    let first = "example-lab/example-8b-GGUF";
    let second = "someone/example-8b-tuned";
    let list = json!([
        {"id": first, "pipeline_tag": "text-generation"},
        {"id": "example-lab/example-8b-speech", "pipeline_tag": "automatic-speech-recognition"},
        {"id": "example-lab/example-8b-embeds", "pipeline_tag": "feature-extraction"},
        {"id": second},
        {"id": "someone/only-a-picture-part", "pipeline_tag": "image-text-to-text"},
        {"id": "someone/gone"},
        {"id": "../../elsewhere"},
    ]);
    let one_file = |path: &str| [listed(path, 5_000, 'a')];
    let answers = vec![
        (SEARCH.to_owned(), 200, list.to_string()),
        (
            path_of(first),
            200,
            page_answer(first, &one_file("example-8b-Q4_K_M.gguf")).to_string(),
        ),
        (
            path_of(second),
            200,
            page_answer(second, &one_file("tuned.gguf")).to_string(),
        ),
        (
            path_of("someone/only-a-picture-part"),
            200,
            page_answer("someone/only-a-picture-part", &one_file("mmproj-F16.gguf")).to_string(),
        ),
    ];
    let site = MadeUpSite::start(answers).await;

    let found = site.site.search("example 8b", WAIT).await.unwrap();

    let ids: Vec<_> = found.models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, [first, second]);
    assert_eq!((found.other_tasks, found.unread), (2, 1));
    let asked = site.asked();
    assert_eq!(asked.len(), 5, "{asked:?}");
    assert_eq!(asked[0], SEARCH);
}

#[tokio::test]
async fn a_page_tells_who_made_the_model_and_every_size_of_it() {
    let answer = page_answer(
        "example-lab/example-8b-GGUF",
        &[
            json!({"rfilename": "README.md", "size": 400}),
            listed("example-8b-UD-Q4_K_M.gguf", 5_000, 'a'),
            listed("F16/example-8b-F16-00002-of-00002.gguf", 7_000, 'c'),
            listed("F16/example-8b-F16-00001-of-00002.gguf", 9_000, 'b'),
            listed("mmproj-example-8b-BF16.gguf", 900, 'd'),
            listed("example-8b-imatrix.gguf", 800, 'd'),
            listed("eagle3-example-8b-Q8_0.gguf", 700, 'd'),
            listed("mmproj/example-8b-F16.gguf", 600, 'd'),
            listed("Example-8B-ud-q4_k_m.gguf", 5_000, 'e'),
            listed("example-8b-imatrix_IQ2_M.gguf", 4_000, 'f'),
            listed("example-Q4 checked.GGUF", 6_000, 'e'),
            // A name of its own, since a part's number has five digits.
            listed("example-8b-Q3-2-of-3.gguf", 3_000, 'f'),
        ],
    );
    let page = read(answer).await.unwrap();

    assert_eq!(page.id, "example-lab/example-8b-GGUF");
    assert_eq!(page.commit, COMMIT);
    assert_eq!(page.made_from, ["example-lab/example-8b"]);
    assert_eq!(page.license.as_deref(), Some("apache-2.0"));
    assert_eq!(page.downloads, Some(1200));
    assert!(!page.asks_for_terms);
    let versions: Vec<_> = page
        .versions
        .iter()
        .map(|version| (version.quantization.as_deref(), version.bytes()))
        .collect();
    let expected = [
        (Some("F16"), 16_000),
        (None, 6_000),
        (Some("Q4_K_M"), 5_000),
        (Some("IQ2_M"), 4_000),
        (Some("Q3"), 3_000),
    ];
    assert_eq!(versions, expected);
    let parts = [
        file("F16/example-8b-F16-00001-of-00002.gguf", 9_000, 'b'),
        file("F16/example-8b-F16-00002-of-00002.gguf", 7_000, 'c'),
    ];
    assert_eq!(page.versions[0].files, parts);
}

#[tokio::test]
async fn a_file_that_could_not_be_checked_or_kept_in_its_folder_is_left_out() {
    let mut without_checksum = listed("no-checksum-Q4_0.gguf", 1, 'a');
    without_checksum["lfs"] = Value::Null;
    let mut short = listed("short-checksum-Q4_0.gguf", 1, 'a');
    short["lfs"]["sha256"] = json!("abc");
    let mut without_size = listed("no-size-Q4_0.gguf", 1, 'a');
    without_size["size"] = Value::Null;
    let files = [
        without_checksum,
        short,
        without_size,
        listed("odd-checksum-Q4_0.gguf", 1, 'g'),
        listed("../outside-Q4_0.gguf", 1, 'a'),
        listed("/etc/outside-Q4_0.gguf", 1, 'a'),
        listed("a//b-Q4_0.gguf", 1, 'a'),
        listed("back\\slash-Q4_0.gguf", 1, 'a'),
        listed("un\u{202e}seen-Q4_0.gguf", 1, 'a'),
        // The second of these parts is missing.
        listed("split-Q8_0-00001-of-00003.gguf", 1, 'a'),
        listed("split-Q8_0-00003-of-00003.gguf", 1, 'a'),
        listed("good-Q4_0.gguf", 1, 'a'),
    ];
    let page = read(page_answer("example-lab/example-8b-GGUF", &files))
        .await
        .unwrap();
    let paths: Vec<_> = page.versions.iter().map(|version| &version.files).collect();
    assert_eq!(paths, [&vec![file("good-Q4_0.gguf", 1, 'a')]]);
}

#[tokio::test]
async fn a_page_says_which_terms_and_which_licence_go_with_the_model() {
    let mut answer = page_answer("example-lab/example-8b-GGUF", &[]);
    // Such as a long chat template.
    answer["gguf"] = json!({"chat_template": "x".repeat(2 * 1024 * 1024)});
    answer["gated"] = json!("manual");
    answer["cardData"] = json!({
        "license": "other",
        "license_name": "example-model-licence",
        "base_model": "example-lab/example-8b",
    });
    let page = read(answer.clone()).await.unwrap();
    assert!(page.asks_for_terms);
    assert_eq!(page.license.as_deref(), Some("example-model-licence"));
    assert_eq!(page.made_from, ["example-lab/example-8b"]);
    assert_eq!(page.versions, []);

    answer["cardData"] =
        json!({"license": "mit", "license_name": "something else", "base_model": 3});
    let page = read(answer.clone()).await.unwrap();
    assert_eq!(page.license.as_deref(), Some("mit"));
    assert_eq!(page.made_from, Vec::<String>::new());

    answer["cardData"] = json!({"license": "other", "base_model": ["no id", "example-lab/a"]});
    let page = read(answer).await.unwrap();
    assert_eq!(page.license.as_deref(), Some("other"));
    assert_eq!(page.made_from, ["example-lab/a"]);
}

#[tokio::test]
async fn an_answer_that_lacks_an_exact_version_is_not_read() {
    for (key, value) in [
        ("sha", json!("main")),
        ("sha", json!("z".repeat(40))),
        ("sha", Value::Null),
        ("id", json!("../elsewhere")),
        ("id", json!("no-owner")),
        ("siblings", Value::Null),
    ] {
        let mut answer = page_answer("example-lab/example-8b-GGUF", &[]);
        answer[key] = value.clone();
        assert_eq!(
            read(answer).await,
            Err(HubError::Unreadable),
            "{key} {value}"
        );
    }
}

#[tokio::test]
async fn a_link_to_a_file_leaves_only_the_version_with_it() {
    let id = "example-lab/example-8b-GGUF";
    let files = [
        listed("Q4/example 8b-Q4_0.gguf", 1, 'a'),
        listed("example-8b-Q8_0.gguf", 2, 'b'),
    ];
    let answer = page_answer(id, &files).to_string();
    let site = MadeUpSite::start(vec![(path_of(id), 200, answer)]).await;
    let named = format!("https://huggingface.co/{id}/blob/main/Q4/example%208b-Q4_0.gguf");
    let page = site.site.page(&link(&named), WAIT).await.unwrap();
    assert_eq!(page.versions.len(), 1);
    assert_eq!(
        page.versions[0].files,
        [file("Q4/example 8b-Q4_0.gguf", 1, 'a')]
    );

    // The main branch, a folder and the model's own page show every version.
    for typed in [
        format!("https://huggingface.co/{id}/resolve/main"),
        format!("huggingface.co/{id}/tree/main/Q4"),
        format!("  HF.co/{id}/  "),
        format!("http://www.huggingface.co/{id}?library=llama.cpp#files"),
        format!("https://huggingface.co/{id}/discussions/3"),
    ] {
        assert_eq!(link(&typed), ModelLink::named(id).unwrap(), "{typed}");
    }
}

#[tokio::test]
async fn a_renamed_model_is_read_under_its_new_name_and_nowhere_else() {
    let (old, new) = ("example-lab/old-GGUF", "example-lab/new-GGUF");
    let page = page_answer(new, &[]).to_string();
    let read_old = async |to: String| {
        let answers = vec![(path_of(old), 307, to), (path_of(new), 200, page.clone())];
        let site = MadeUpSite::start(answers).await;
        let read = site.site.page(&ModelLink::named(old).unwrap(), WAIT).await;
        read.map(|page| page.id)
    };
    assert_eq!(read_old(path_of(new)).await.as_deref(), Ok(new));
    let elsewhere = MadeUpSite::start(vec![(path_of(new), 200, page.clone())]).await;
    let port = elsewhere.port;
    for to in [
        format!("http://127.0.0.1:{port}{}", path_of(new)),
        "/login".to_owned(),
        path_of(old),
    ] {
        assert_eq!(read_old(to).await, Err(HubError::Status(307)));
    }
    assert_eq!(elsewhere.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn a_search_that_could_read_no_model_says_why() {
    let list = json!([{"id": "a/gone"}, {"id": "a/busy"}]).to_string();
    let answers = vec![
        (SEARCH.to_owned(), 200, list),
        (path_of("a/busy"), 429, "{}".to_owned()),
    ];
    let site = MadeUpSite::start(answers).await;
    let found = site.site.search("example 8b", WAIT).await;
    assert_eq!(found, Err(HubError::TooManyRequests));

    let list = json!([{"id": "a/gone"}]).to_string();
    let site = MadeUpSite::start(vec![(SEARCH.to_owned(), 200, list)]).await;
    let found = site.site.search("example 8b", WAIT).await.unwrap();
    assert_eq!((found.models.len(), found.unread), (0, 1));
}

#[test]
fn a_version_that_anybody_can_propose_is_never_read_as_the_owners() {
    for version in ["refs%2Fpr%2F7", COMMIT, "dev", "refs/pr/7", "mai%6e"] {
        for kind in ["tree", "blob", "resolve", "raw"] {
            let typed = format!("huggingface.co/example-lab/example-8b/{kind}/{version}/a.gguf");
            assert_eq!(SearchText::of(&typed), SearchText::OtherVersion, "{typed}");
        }
    }
}

#[test]
fn what_is_no_link_to_a_model_is_searched_for_or_called_another_link() {
    for words in [
        "nemotron 8b",
        "example-lab/example-8b",
        "",
        "huggingface",
        "a.co/b/c",
    ] {
        assert_eq!(SearchText::of(words), SearchText::Words(words.to_owned()));
    }
    for other in [
        "https://models.example/example-lab/example-8b",
        "https://huggingface.co.example/example-lab/example-8b",
        "https://huggingface.co@files.example/example-lab/example-8b",
        "ftp://huggingface.co/example-lab/example-8b",
        "https://huggingface.co/datasets/example-lab/questions",
        "https://huggingface.co/example-lab",
        "huggingface.co",
        "https://huggingface.co/example-lab/bad%2Fname",
        "https://huggingface.co/example-lab/example-8b/blob/main/%FF.gguf",
        "https://huggingface.co/example-lab/example-8b/blob/main/a%0Ab.gguf",
        "https://huggingface.co/example-lab/example-8b/blob/main/a%2.gguf",
    ] {
        assert_eq!(SearchText::of(other), SearchText::OtherLink, "{other}");
    }
    let long = "a".repeat(97);
    for id in [
        "a",
        "a/",
        "/b",
        "a/b/c",
        "../b",
        "a/..",
        "a b/c",
        "a/b?c",
        &format!("a/{long}"),
    ] {
        assert_eq!(ModelLink::named(id), None, "{id}");
    }
    assert!(ModelLink::named(&format!("a/{}", &long[1..])).is_some());
}

#[tokio::test]
async fn each_failure_says_what_happened() {
    let id = "example-lab/example-8b-GGUF";
    for (status, text, expected) in [
        (404, "{}", HubError::NoSuchModel),
        (401, "{}", HubError::NoSuchModel),
        (403, "{}", HubError::NoSuchModel),
        (429, "{}", HubError::TooManyRequests),
        (503, "{}", HubError::Status(503)),
        (302, "/login", HubError::Status(302)),
        (200, "not json", HubError::Unreadable),
        (200, "[]", HubError::Unreadable),
    ] {
        let site = MadeUpSite::start(vec![(path_of(id), status, text.to_owned())]).await;
        let page = site.site.page(&ModelLink::named(id).unwrap(), WAIT).await;
        assert_eq!(page, Err(expected), "{status} {text}");
    }
    let site = MadeUpSite::start(vec![(SEARCH.to_owned(), 200, "{}".to_owned())]).await;
    let found = site.site.search("example 8b", WAIT).await;
    assert_eq!(found, Err(HubError::Unreadable));
    site.task.abort();
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = unused.local_addr().unwrap().port();
    drop(unused);
    let address = ServerUrl::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    let nobody = HuggingFace::at(&address).unwrap();
    let found = nobody.search("example 8b", WAIT).await;
    assert_eq!(found, Err(HubError::Unreachable));
}

#[tokio::test]
async fn an_answer_that_takes_too_long_is_not_waited_for() {
    // Connections to it open, and nobody ever answers.
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    let address = ServerUrl::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    let site = HuggingFace::at(&address).unwrap();
    let wait = Duration::from_millis(1);
    let search = site.search("example 8b", wait).await;
    assert_eq!(search, Err(HubError::TimedOut));
    let link = ModelLink::named("example-lab/example-8b-GGUF").unwrap();
    assert_eq!(site.page(&link, wait).await, Err(HubError::TimedOut));
}
