//! Downloads made-up model files from a stand-in for Hugging Face on this machine.

#![expect(
    clippy::unwrap_used,
    reason = "the stand-in belongs to the tests, where a panic is a failed test"
)]

use std::collections::VecDeque;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::file_lock::FileLock;
use halter_core::server_url::ServerUrl;
use halter_core::sha256::sha256_hex;
use halter_models::{
    DownloadProgress, DownloadStage, HubFiles, KEPT_FREE, ModelDownloadError, ModelFolder,
    RepositoryFile, WantedModel,
};
use jiff::Timestamp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const KEY: &str = "hf_made_up_key";
/// Longer than what is written at a time.
const LONG: usize = 9_000_000;

/// What the stand-in answers to one request.
struct Reply {
    status: u16,
    header: String,
    body: Vec<u8>,
    /// How many bytes of the body it says it has.
    promised: usize,
    then: Then,
}

/// What the stand-in does once the body is sent.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    Close,
    KeepSilent,
}

/// A reply that never comes.
const SILENCE: u16 = 0;

impl Reply {
    fn new(status: u16, header: &str, body: &[u8]) -> Reply {
        Reply {
            status,
            header: header.to_owned(),
            body: body.to_vec(),
            promised: body.len(),
            then: Then::Close,
        }
    }

    fn whole(body: &[u8]) -> Reply {
        Reply::new(200, "", body)
    }

    /// The bytes of `body` from `from` on.
    fn rest(body: &[u8], from: usize) -> Reply {
        let (last, size) = (body.len() - 1, body.len());
        let header = format!("content-range: bytes {from}-{last}/{size}\r\n");
        Reply::new(206, &header, &body[from..])
    }

    fn to(address: &str) -> Reply {
        Reply::new(302, &format!("location: {address}\r\n"), b"")
    }

    /// The same, but the connection breaks after `sent` bytes of the body.
    fn cut_after(mut self, sent: usize) -> Reply {
        self.body.truncate(sent);
        self
    }

    /// The same, but nothing comes after `sent` bytes of the body.
    fn silent_after(mut self, sent: usize) -> Reply {
        self.body.truncate(sent);
        self.then = Then::KeepSilent;
        self
    }
}

/// A request that the stand-in got.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    path: String,
    range: Option<String>,
    key: Option<String>,
}

fn asked(path: &str, range: Option<&str>, key: Option<&str>) -> Asked {
    Asked {
        path: path.to_owned(),
        range: range.map(str::to_owned),
        key: key.map(|key| format!("Bearer {key}")),
    }
}

/// A server that gives its replies one after another, and 500 when it has none left.
struct StandIn {
    port: u16,
    asked: watch::Sender<Vec<Asked>>,
    task: JoinHandle<()>,
}

impl StandIn {
    async fn start(replies: impl IntoIterator<Item = Reply>) -> StandIn {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = watch::Sender::new(Vec::new());
        let noted = requests.clone();
        let mut replies: VecDeque<Reply> = replies.into_iter().collect();
        let task = tokio::spawn(async move {
            let mut silent = Vec::new();
            while let Ok((mut connection, _)) = listener.accept().await {
                let Some(request) = read_request(&mut connection).await else {
                    continue;
                };
                noted.send_modify(|requests| requests.push(request));
                let none_left = || Reply::new(500, "", b"");
                let reply = replies.pop_front().unwrap_or_else(none_left);
                if send(&mut connection, &reply).await == Then::KeepSilent {
                    silent.push(connection);
                }
            }
        });
        StandIn {
            port,
            asked: requests,
            task,
        }
    }

    fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn files(&self, key: Option<&str>) -> HubFiles {
        HubFiles::at(&ServerUrl::parse(&self.address()).unwrap(), key).unwrap()
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.borrow().clone()
    }

    /// Waits until `count` requests are here.
    async fn wait_until_asked(&self, count: usize) {
        let mut asked = self.asked.subscribe();
        asked.wait_for(|asked| asked.len() >= count).await.unwrap();
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn read_request(connection: &mut TcpStream) -> Option<Asked> {
    let mut request = String::new();
    let mut buffer = [0; 4096];
    while !request.contains("\r\n\r\n") {
        let read = connection.read(&mut buffer).await.ok()?;
        if read == 0 {
            return None;
        }
        request.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }
    let header = |name: &str| {
        let line = request.lines().find_map(|line| line.strip_prefix(name));
        line.map(str::to_owned)
    };
    Some(Asked {
        path: request.split(' ').nth(1)?.to_owned(),
        range: header("range: "),
        key: header("authorization: "),
    })
}

/// Sends `reply` and returns what to do with the connection. The other end may be gone already.
async fn send(connection: &mut TcpStream, reply: &Reply) -> Then {
    let head = format!(
        "HTTP/1.1 {} Made Up\r\n{}content-length: {}\r\nconnection: close\r\n\r\n",
        reply.status, reply.header, reply.promised
    );
    if reply.status == SILENCE {
        return Then::KeepSilent;
    }
    let _ = connection.write_all(head.as_bytes()).await;
    let _ = connection.write_all(&reply.body).await;
    reply.then
}

/// A folder for models that goes away with the test.
struct Scratch {
    path: PathBuf,
    folder: ModelFolder,
}

impl Scratch {
    fn new() -> Scratch {
        Scratch::with_space(|_| Ok(u64::MAX))
    }

    fn with_space(free_space: fn(&Path) -> io::Result<u64>) -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("halter-model-download-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        let folder = ModelFolder::new(path.join("models"), free_space);
        Scratch { path, folder }
    }

    /// Where the file `path` of the made-up model goes.
    fn place(&self, path: &str) -> PathBuf {
        let models = self.path.join("models");
        models
            .join("example-lab/example-8b")
            .join(COMMIT)
            .join(path)
    }

    /// Leaves `bytes` of the file `path` as an earlier download would.
    fn keep(&self, path: &str, bytes: &[u8]) {
        let place = self.place(path);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, bytes).unwrap();
    }

    async fn download(&self, model: &WantedModel, from: &HubFiles) -> Outcome {
        self.download_on(model, from, &clock()).await
    }

    async fn download_on(
        &self,
        model: &WantedModel,
        from: &HubFiles,
        clock: &ManualClock,
    ) -> Outcome {
        let progress = progress();
        let downloading = self.folder.download(model, from, clock, &progress);
        let ended = tokio::time::timeout(Duration::from_secs(10), downloading).await;
        ended.expect("the download ends")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.path).unwrap();
    }
}

type Outcome = Result<Vec<PathBuf>, ModelDownloadError>;

fn clock() -> ManualClock {
    ManualClock::new(Timestamp::UNIX_EPOCH)
}

fn progress() -> watch::Sender<DownloadProgress> {
    watch::Sender::new(DownloadProgress {
        done: 0,
        total: 0,
        stage: DownloadStage::Downloading,
    })
}

/// A model with these files.
fn model(files: &[(&str, &[u8])]) -> WantedModel {
    let files = files.iter().map(|(path, bytes)| RepositoryFile {
        path: (*path).to_owned(),
        bytes: bytes.len() as u64,
        sha256: sha256_hex(bytes),
    });
    WantedModel {
        id: "example-lab/example-8b".to_owned(),
        commit: COMMIT.to_owned(),
        files: files.collect(),
    }
}

fn made_up_bytes(count: usize) -> Vec<u8> {
    (0..count)
        .map(|at| u8::try_from(at % 251).unwrap())
        .collect()
}

fn path_of(file: &str) -> String {
    format!("/example-lab/example-8b/resolve/{COMMIT}/{file}")
}

#[tokio::test]
async fn every_file_of_a_split_model_is_downloaded_from_its_exact_version() {
    let long = made_up_bytes(LONG);
    let model = model(&[("Q4 K/a-1.gguf", &long), ("Q4 K/a-2.gguf", b"second")]);
    let server = StandIn::start([Reply::whole(&long), Reply::whole(b"second")]).await;
    let scratch = Scratch::new();
    let places = scratch.download(&model, &server.files(None)).await.unwrap();
    let expected = [
        scratch.place("Q4 K/a-1.gguf"),
        scratch.place("Q4 K/a-2.gguf"),
    ];
    assert_eq!(places, expected);
    assert!(fs::read(&places[0]).unwrap() == long);
    assert_eq!(fs::read(&places[1]).unwrap(), b"second");
    let paths = ["Q4%20K/a-1.gguf", "Q4%20K/a-2.gguf"].map(path_of);
    assert_eq!(
        server.asked(),
        paths.each_ref().map(|path| asked(path, None, None))
    );

    // What is here already is not asked for again.
    let again = scratch.download(&model, &server.files(None)).await;
    assert_eq!(again.unwrap(), expected);
    assert_eq!(server.asked().len(), 2);
}

#[tokio::test]
async fn a_download_goes_on_from_the_byte_where_an_earlier_one_stopped() {
    let bytes = made_up_bytes(1_000);
    let server = StandIn::start([Reply::rest(&bytes, 400)]).await;
    let scratch = Scratch::new();
    scratch.keep("a.gguf.part", &bytes[..400]);
    let model = model(&[("a.gguf", &bytes)]);
    assert_eq!(scratch.folder.kept(&model), 400);
    let places = scratch.download(&model, &server.files(None)).await.unwrap();
    assert_eq!(fs::read(&places[0]).unwrap(), bytes);
    assert_eq!(scratch.folder.kept(&model), 1_000);
    assert!(!scratch.place("a.gguf.part").exists());
    let expected = asked(&path_of("a.gguf"), Some("bytes=400-"), None);
    assert_eq!(server.asked(), [expected]);
}

#[tokio::test]
async fn a_file_that_was_whole_but_unchecked_is_only_checked() {
    let server = StandIn::start([]).await;
    let scratch = Scratch::new();
    scratch.keep("a.gguf.part", b"whole");
    let model = model(&[("a.gguf", b"whole")]);
    let places = scratch.download(&model, &server.files(None)).await.unwrap();
    assert_eq!(fs::read(&places[0]).unwrap(), b"whole");
    assert_eq!(server.asked(), []);
}

#[tokio::test]
async fn a_server_that_cannot_begin_part_way_gives_the_whole_file_again() {
    let bytes = made_up_bytes(200_000);
    let server = StandIn::start([Reply::whole(&bytes)]).await;
    let scratch = Scratch::new();
    scratch.keep("a.gguf.part", &bytes[..150_000]);
    let model = model(&[("a.gguf", &bytes)]);
    let places = scratch.download(&model, &server.files(None)).await.unwrap();
    assert!(fs::read(&places[0]).unwrap() == bytes);
}

#[tokio::test]
async fn what_is_here_stays_when_the_whole_file_that_comes_again_breaks_off() {
    let bytes = made_up_bytes(1_000);
    let again = Reply::whole(&bytes).cut_after(100);
    let server = StandIn::start([again, Reply::new(404, "", b"")]).await;
    let scratch = Scratch::new();
    scratch.keep("a.gguf.part", &bytes[..400]);
    let model = model(&[("a.gguf", &bytes)]);
    let (files, clock) = (server.files(None), clock());
    let downloading = scratch.download_on(&model, &files, &clock);
    let waiting = clock.advance_through_sleep(Duration::from_secs(1));
    let (outcome, ()) = tokio::join!(downloading, waiting);
    assert_eq!(outcome, Err(ModelDownloadError::Status(404)));
    let kept = fs::read(scratch.place("a.gguf.part")).unwrap();
    assert_eq!(kept, bytes[..400]);
}

#[tokio::test]
async fn a_part_from_another_place_in_the_file_is_refused() {
    let server = StandIn::start([Reply::rest(b"0123456789", 2)]).await;
    let scratch = Scratch::new();
    scratch.keep("a.gguf.part", b"0123");
    let model = model(&[("a.gguf", b"0123456789")]);
    let outcome = scratch.download(&model, &server.files(None)).await;
    assert_eq!(outcome, Err(ModelDownloadError::OtherSize));
    assert_eq!(fs::read(scratch.place("a.gguf.part")).unwrap(), b"0123");
}

#[tokio::test]
async fn an_answer_of_another_size_is_refused_before_it_is_written() {
    let bytes = made_up_bytes(1_000);
    let longer = made_up_bytes(1_001);
    let page = b"<html>Sign in to the network</html>";
    // The right size of the file, but one byte more or less than the rest of it.
    let range = "content-range: bytes 400-999/1000\r\n";
    let too_long = Reply::new(206, range, &longer[400..]);
    let too_short = Reply::new(206, range, &bytes[401..]);
    let of_another = Reply::rest(&longer, 400);
    for reply in [Reply::whole(page), of_another, too_long, too_short] {
        let server = StandIn::start([reply]).await;
        let scratch = Scratch::new();
        scratch.keep("a.gguf.part", &bytes[..400]);
        let model = model(&[("a.gguf", &bytes)]);
        let outcome = scratch.download(&model, &server.files(None)).await;
        assert_eq!(outcome, Err(ModelDownloadError::OtherSize));
        assert_eq!(scratch.folder.kept(&model), 400);
    }
}

#[tokio::test]
async fn a_link_in_the_place_of_an_unfinished_file_stops_the_download() {
    let scratch = Scratch::new();
    let model = model(&[("a.gguf", b"the file")]);
    let elsewhere = scratch.path.join("elsewhere");
    fs::write(&elsewhere, b"mine").unwrap();
    scratch.keep("b.gguf", b"");
    symlink(&elsewhere, scratch.place("a.gguf.part")).unwrap();
    let server = StandIn::start([Reply::whole(b"the file")]).await;
    let outcome = scratch.download(&model, &server.files(None)).await;
    assert!(matches!(outcome, Err(ModelDownloadError::Disk(_))));
    assert_eq!(server.asked(), []);
    assert_eq!(fs::read(&elsewhere).unwrap(), b"mine");
}

#[tokio::test]
async fn another_size_of_the_model_can_be_downloaded_at_the_same_time() {
    let scratch = Scratch::new();
    scratch.keep("large.gguf.part", b"");
    let lock = FileLock::try_take(&scratch.place("large.gguf.lock")).unwrap();
    let server = StandIn::start([Reply::whole(b"the file")]).await;
    let model = model(&[("small.gguf", b"the file")]);
    let places = scratch.download(&model, &server.files(None)).await.unwrap();
    assert_eq!(places, [scratch.place("small.gguf")]);
    drop(lock);
}

#[tokio::test]
async fn a_broken_connection_waits_longer_each_time_and_goes_on() {
    let bytes = made_up_bytes(1_000);
    let server = StandIn::start([
        Reply::new(503, "", b""),
        Reply::new(429, "", b""),
        Reply::whole(&bytes).cut_after(600),
        Reply::new(SILENCE, "", b""),
        Reply::rest(&bytes, 600),
    ])
    .await;
    let scratch = Scratch::new();
    let model = model(&[("a.gguf", &bytes)]);
    let clock = clock();
    let progress = progress();
    let files = server.files(None);
    let waits = async {
        let mut told = progress.subscribe();
        // After some bytes came, the wait begins from the shortest again.
        for (kept, wait) in [(0, 1), (0, 2), (600, 1), (600, 2)] {
            if (kept, wait) == (600, 2) {
                // One given up sooner would leave its reply to the next request.
                server.wait_until_asked(4).await;
                clock.advance_through_sleep(Duration::from_secs(60)).await;
            }
            let waiting = told.wait_for(|progress| {
                (progress.stage, progress.done) == (DownloadStage::WaitingForTheServer, kept)
            });
            assert_eq!(waiting.await.unwrap().total, 1_000);
            clock.advance_through_sleep(Duration::from_secs(wait)).await;
        }
    };
    let downloading = scratch.folder.download(&model, &files, &clock, &progress);
    let both = async { tokio::join!(downloading, waits) };
    let (places, ()) = tokio::time::timeout(Duration::from_secs(10), both)
        .await
        .unwrap();
    assert_eq!(fs::read(&places.unwrap()[0]).unwrap(), bytes);
    let ranges: Vec<_> = server
        .asked()
        .into_iter()
        .map(|asked| asked.range)
        .collect();
    let later = |from: &str| Some(format!("bytes={from}-"));
    assert_eq!(ranges, [None, None, None, later("600"), later("600")]);
}

#[tokio::test]
async fn a_file_with_a_wrong_checksum_is_deleted() {
    let scratch = Scratch::new();
    let model = model(&[("a.gguf", b"the file")]);
    // The second comes after a longer file was left there.
    for left in [b"".as_slice(), b"the file and more"] {
        scratch.keep("a.gguf.part", left);
        let server = StandIn::start([Reply::whole(b"not this")]).await;
        let outcome = scratch.download(&model, &server.files(None)).await;
        let path = "a.gguf".to_owned();
        assert_eq!(outcome, Err(ModelDownloadError::WrongChecksum { path }));
        assert_eq!(scratch.folder.kept(&model), 0);
        assert!(!scratch.place("a.gguf").exists());
    }
}

#[tokio::test]
async fn the_key_goes_to_the_site_and_to_no_server_it_leads_to() {
    let storage = StandIn::start([Reply::whole(b"the file")]).await;
    let site = StandIn::start([Reply::to("/moved"), Reply::to(&storage.address())]).await;
    let files = site.files(Some(KEY));
    let scratch = Scratch::new();
    let model = model(&[("a.gguf", b"the file")]);
    scratch.download(&model, &files).await.unwrap();
    let of_site = [
        asked(&path_of("a.gguf"), None, Some(KEY)),
        asked("/moved", None, Some(KEY)),
    ];
    assert_eq!(site.asked(), of_site);
    assert_eq!(storage.asked(), [asked("/", None, None)]);
    assert!(!format!("{files:?}").contains(KEY));
}

#[tokio::test]
async fn a_failure_that_trying_again_cannot_help_ends_the_download() {
    let around = || (0..9).map(|_| Reply::to("/around"));
    let cases = [
        (
            vec![Reply::new(401, "", b"")],
            ModelDownloadError::NotAllowed,
        ),
        (
            vec![Reply::new(403, "", b"")],
            ModelDownloadError::NotAllowed,
        ),
        (
            vec![Reply::new(404, "", b"")],
            ModelDownloadError::Status(404),
        ),
        (
            vec![Reply::to("ftp://files.example/a")],
            ModelDownloadError::UnsafeRedirect,
        ),
        (
            vec![Reply::new(302, "", b"")],
            ModelDownloadError::UnsafeRedirect,
        ),
        (around().collect(), ModelDownloadError::UnsafeRedirect),
    ];
    for (replies, error) in cases {
        let server = StandIn::start(replies).await;
        let scratch = Scratch::new();
        let model = model(&[("a.gguf", b"the file")]);
        let outcome = scratch.download(&model, &server.files(None)).await;
        assert_eq!(outcome, Err(error));
        assert!(server.asked().len() <= 6);
    }
}

#[tokio::test]
async fn a_download_leaves_10_gb_free_and_says_how_much_is_missing() {
    // Room for 700 of the 1,000 bytes.
    let scratch = Scratch::with_space(|_| Ok(KEPT_FREE + 700));
    let bytes = made_up_bytes(1_000);
    let model = model(&[("a.gguf", &bytes)]);
    let server = StandIn::start([Reply::rest(&bytes, 300)]).await;
    let outcome = scratch.download(&model, &server.files(None)).await;
    assert_eq!(outcome, Err(ModelDownloadError::NoSpace { missing: 300 }));
    assert_eq!(server.asked(), []);

    scratch.keep("a.gguf.part", &bytes[..300]);
    let places = scratch.download(&model, &server.files(None)).await.unwrap();
    assert_eq!(fs::read(&places[0]).unwrap(), bytes);
}

#[tokio::test]
async fn a_disk_that_fills_part_way_stops_the_download_and_keeps_what_came() {
    // There is room until the first bytes are written.
    let scratch = Scratch::with_space(|home| {
        let has_begun = home.join("a.gguf.part").exists();
        Ok(if has_begun { KEPT_FREE } else { u64::MAX })
    });
    let bytes = made_up_bytes(LONG);
    let model = model(&[("a.gguf", &bytes)]);
    let server = StandIn::start([Reply::whole(&bytes)]).await;
    let outcome = scratch.download(&model, &server.files(None)).await;
    let kept = scratch.folder.kept(&model);
    let missing = LONG as u64 - kept;
    let part = usize::try_from(kept).unwrap();
    assert_eq!(outcome, Err(ModelDownloadError::NoSpace { missing }));
    assert!(kept > 4_000_000, "{kept}");
    assert!(fs::read(scratch.place("a.gguf.part")).unwrap() == bytes[..part]);
}

#[tokio::test]
async fn a_second_session_shows_the_progress_of_the_first_and_then_has_the_files() {
    let scratch = Scratch::new();
    let model = model(&[("a.gguf", b"the file")]);
    scratch.keep("a.gguf.part", b"the");
    let lock = FileLock::try_take(&scratch.place("a.gguf.lock")).unwrap();
    let server = StandIn::start([]).await;
    let (files, clock, progress) = (server.files(None), clock(), progress());
    let first = async {
        let mut told = progress.subscribe();
        let is_other = |progress: &DownloadProgress| {
            progress.stage == DownloadStage::InAnotherSession && progress.done == 3
        };
        told.wait_for(is_other).await.unwrap();
        fs::remove_file(scratch.place("a.gguf.part")).unwrap();
        scratch.keep("a.gguf", b"the file");
        drop(lock);
        clock.advance_through_sleep(Duration::from_secs(1)).await;
    };
    let second = scratch.folder.download(&model, &files, &clock, &progress);
    let both = async { tokio::join!(second, first) };
    let (places, ()) = tokio::time::timeout(Duration::from_secs(10), both)
        .await
        .unwrap();
    assert_eq!(places.unwrap(), [scratch.place("a.gguf")]);
    assert_eq!(server.asked(), []);
}

#[tokio::test]
async fn a_download_that_is_dropped_keeps_its_bytes_and_lets_another_one_go_on() {
    let bytes = made_up_bytes(LONG);
    let sent = 5_000_000;
    let server = StandIn::start([Reply::whole(&bytes).silent_after(sent)]).await;
    let scratch = Scratch::new();
    let model = model(&[("a.gguf", &bytes)]);
    let (files, progress) = (server.files(None), progress());
    {
        let clock = clock();
        let downloading = scratch.folder.download(&model, &files, &clock, &progress);
        let mut told = progress.subscribe();
        let has_begun = told.wait_for(|progress| progress.done > 0);
        let either = async {
            tokio::select! {
                _ = downloading => panic!("the server is silent"),
                begun = has_begun => begun.unwrap().done,
            }
        };
        let done = tokio::time::timeout(Duration::from_secs(10), either).await;
        assert!(done.unwrap() >= 4_000_000);
    }
    let kept = usize::try_from(scratch.folder.kept(&model)).unwrap();
    let server = StandIn::start([Reply::rest(&bytes, kept)]).await;
    let places = scratch.download(&model, &server.files(None)).await.unwrap();
    assert!(fs::read(&places[0]).unwrap() == bytes);
}

#[tokio::test]
async fn a_disk_that_cannot_be_written_is_named() {
    let scratch = Scratch::new();
    fs::write(scratch.path.join("models"), "a file").unwrap();
    let server = StandIn::start([]).await;
    let model = model(&[("a.gguf", b"the file")]);
    let outcome = scratch.download(&model, &server.files(None)).await;
    assert!(matches!(outcome, Err(ModelDownloadError::Disk(_))));
}

#[test]
fn the_free_space_of_a_real_disk_is_read() {
    assert!(halter_models::free_space(&std::env::temp_dir()).unwrap() > 0);
    let missing = std::env::temp_dir().join("halter-no-such-folder");
    assert!(halter_models::free_space(&missing).is_err());
}

#[tokio::test]
async fn deleting_a_model_leaves_nothing_of_it_and_all_of_the_others() {
    let two = model(&[("Q4/a-1.gguf", b"first"), ("Q4/a-2.gguf", b"second")]);
    let server = StandIn::start([Reply::whole(b"first"), Reply::whole(b"second")]).await;
    let scratch = Scratch::new();
    let places = scratch.download(&two, &server.files(None)).await.unwrap();
    scratch.keep("Q8/other.gguf", b"another size");
    // As after a kill part way, the second file is there twice.
    scratch.keep("Q4/a-2.gguf.part", b"sec");
    assert_eq!(scratch.folder.delete(&places), Ok(14));
    assert!(!scratch.place("Q4").exists());
    assert!(scratch.place("Q8/other.gguf").exists());
    assert_eq!(scratch.folder.delete(&places), Ok(0));
    let last = [scratch.place("Q8/other.gguf")];
    assert_eq!(scratch.folder.delete(&last), Ok(12));
    let models = scratch.path.join("models");
    assert_eq!(fs::read_dir(models).unwrap().count(), 0);
}

#[test]
fn only_files_in_the_folder_of_models_are_deleted() {
    let scratch = Scratch::new();
    scratch.keep("a.gguf", b"first");
    let inside = scratch.place("a.gguf");
    let outside = scratch.path.join("mine.gguf");
    fs::write(&outside, "mine").unwrap();
    // One that the user put there is not Halter's either.
    let beside = scratch.path.join("models/mine.gguf");
    let others = [
        beside,
        outside.clone(),
        scratch.path.join("models/../mine.gguf"),
        scratch.place("../../../../mine.gguf"),
        // The folder of a version is no file, and one of the user's own has another name.
        inside.parent().unwrap().to_owned(),
        scratch
            .path
            .join("models/example-lab/mine")
            .join("my".repeat(20))
            .join("mine.gguf"),
    ];
    for other in others {
        assert!(!scratch.folder.holds(std::slice::from_ref(&other)));
        let refused = scratch.folder.delete(&[inside.clone(), other]);
        assert!(matches!(refused, Err(ModelDownloadError::Disk(_))));
    }
    assert!(inside.exists() && outside.exists());
    assert!(scratch.folder.holds(&[inside]));
}

#[test]
fn a_model_that_another_session_downloads_is_not_deleted() {
    let scratch = Scratch::new();
    scratch.keep("a.gguf", b"first");
    let file = scratch.place("a.gguf");
    let lock = FileLock::try_take(&file.with_added_extension("lock")).unwrap();
    let files = [file];
    let refused = Err(ModelDownloadError::InAnotherSession);
    assert_eq!(scratch.folder.delete(&files), refused);
    drop(lock);
    assert_eq!(scratch.folder.delete(&files), Ok(5));
}
