//! Gets a made-up build of llama.cpp from a stand-in for its makers' site on this machine.

#![expect(
    clippy::unwrap_used,
    reason = "the stand-in belongs to the tests, where a panic is a failed test"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::file_lock::FileLock;
use halter_core::server_url::ServerUrl;
use halter_core::sha256::sha256_hex;
use halter_models::{ProgramArchive, ProgramError, ProgramSource};
use jiff::Timestamp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// A folder that goes away with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("halter-llama-program-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Scratch(path)
    }

    /// Where the programs go, a folder that isn't there yet.
    fn programs(&self) -> PathBuf {
        self.0.join("home/llama.cpp")
    }

    /// The bytes of an archive with one folder, in which the file `name` is a program.
    fn archive_with(&self, name: &str) -> Vec<u8> {
        let folder = self.0.join("llama-made-up");
        fs::create_dir_all(&folder).unwrap();
        let program = folder.join(name);
        fs::write(&program, "#!/bin/sh\necho it runs\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let packed = Command::new("tar")
            .arg("-C")
            .arg(&self.0)
            .args(["-czf", "-", "llama-made-up"])
            .output()
            .unwrap();
        fs::remove_dir_all(folder).unwrap();
        assert!(packed.status.success());
        packed.stdout
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

/// A server that answers every request with `reply` and keeps the connection open. It notes the
/// paths.
struct StandIn {
    address: ServerUrl,
    asked: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl StandIn {
    async fn start(reply: Vec<u8>) -> StandIn {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&asked);
        let task = tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((mut connection, _)) = listener.accept().await {
                let mut request = vec![0; 4096];
                let read = connection.read(&mut request).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default();
                noted.lock().unwrap().push(path.to_owned());
                // The other end may be gone already.
                let _ = connection.write_all(&reply).await;
                open.push(connection);
            }
        });
        StandIn {
            address: ServerUrl::parse(&address).unwrap(),
            asked,
            task,
        }
    }

    fn source(&self, archive: ProgramArchive) -> ProgramSource {
        ProgramSource::at(&self.address, archive).unwrap()
    }

    fn requests(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// An answer with `body` that says it has `size` bytes.
fn whole(body: &[u8], size: usize) -> Vec<u8> {
    let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {size}\r\n\r\n");
    [head.as_bytes(), body].concat()
}

fn listed(bytes: &[u8]) -> ProgramArchive {
    ProgramArchive {
        name: "made-up.tar.gz".to_owned(),
        bytes: bytes.len() as u64,
        sha256: sha256_hex(bytes),
    }
}

fn clock() -> ManualClock {
    ManualClock::new(Timestamp::UNIX_EPOCH)
}

async fn get(source: &ProgramSource, folder: &Path) -> Result<PathBuf, ProgramError> {
    let clock = clock();
    let getting = source.get(folder, &clock);
    let ended = tokio::time::timeout(Duration::from_secs(10), getting).await;
    ended.expect("it ends")
}

fn names_in(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let name = |entry: fs::DirEntry| entry.file_name().into_string().unwrap();
    let mut names: Vec<String> = entries.map(|entry| name(entry.unwrap())).collect();
    names.sort();
    names
}

#[tokio::test]
async fn the_program_is_downloaded_once_and_can_be_started() {
    let scratch = Scratch::new();
    let archive = scratch.archive_with("llama-server");
    let server = StandIn::start(whole(&archive, archive.len())).await;
    let source = server.source(listed(&archive));
    // What a try that was cut off left behind.
    let left = scratch.programs().join("b13435.part");
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("broken"), "").unwrap();

    let program = get(&source, &scratch.programs()).await.unwrap();
    assert_eq!(program, scratch.programs().join("b13435/llama-server"));
    let ran = Command::new(&program).output().unwrap();
    assert_eq!(ran.stdout, b"it runs\n");
    assert_eq!(names_in(program.parent().unwrap()), ["llama-server"]);
    assert_eq!(names_in(&scratch.programs()), ["b13435", "lock"]);

    assert_eq!(get(&source, &scratch.programs()).await, Ok(program.clone()));
    let path = "/ggml-org/llama.cpp/releases/download/b13435/made-up.tar.gz";
    assert_eq!(server.requests(), [path]);

    // A folder that has lost the program is made again.
    fs::rename(&program, program.with_file_name("a-library")).unwrap();
    // The stand-in answers one request on each connection.
    let source = server.source(listed(&archive));
    assert_eq!(get(&source, &scratch.programs()).await, Ok(program.clone()));
    assert_eq!(names_in(program.parent().unwrap()), ["llama-server"]);
}

#[tokio::test]
async fn an_archive_that_is_not_the_expected_one_leaves_no_program() {
    let scratch = Scratch::new();
    let good = scratch.archive_with("llama-server");
    let mut changed = good.clone();
    *changed.last_mut().unwrap() ^= 1;
    let other = scratch.archive_with("another-program");
    let refused = |why: &str| ProgramError::Refused(format!("github.com {why}"));
    let not_found = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_vec();
    for (reply, archive, error) in [
        (
            whole(&changed, good.len()),
            &good,
            ProgramError::WrongChecksum,
        ),
        (
            whole(b"a page", 6),
            &good,
            refused("sent a file of another size"),
        ),
        (not_found, &good, refused("answered with status 404")),
        (
            whole(&other, other.len()),
            &other,
            ProgramError::NotSaved("it holds no llama-server".to_owned()),
        ),
    ] {
        let server = StandIn::start(reply).await;
        let got = get(&server.source(listed(archive)), &scratch.programs()).await;
        assert_eq!(got, Err(error));
        assert!(!scratch.programs().join("b13435").exists());
    }

    let text = b"no archive".to_vec();
    let server = StandIn::start(whole(&text, text.len())).await;
    let got = get(&server.source(listed(&text)), &scratch.programs()).await;
    let said = got.unwrap_err().to_string();
    let begin = "llama.cpp could not be saved: tar failed: ";
    assert!(
        said.starts_with(begin) && said.len() > begin.len(),
        "{said}"
    );
}

#[tokio::test]
async fn a_server_that_falls_silent_is_given_up_after_a_minute() {
    let scratch = Scratch::new();
    let archive = scratch.archive_with("llama-server");
    for reply in [Vec::new(), whole(&archive[..10], archive.len())] {
        let server = StandIn::start(reply).await;
        let source = server.source(listed(&archive));
        let (clock, folder) = (clock(), scratch.programs());
        let getting = source.get(&folder, &clock);
        let waiting = async {
            // Every wait for the next bytes starts a new minute.
            loop {
                clock.advance_through_sleep(Duration::from_mins(1)).await;
            }
        };
        let ended = async {
            tokio::select! { got = getting => got, () = waiting => unreachable!() }
        };
        let ended = tokio::time::timeout(Duration::from_secs(10), ended).await;
        assert_eq!(ended.expect("it ends"), Err(ProgramError::Unreachable));
    }
}

#[tokio::test]
async fn a_session_waits_for_the_program_that_another_one_gets() {
    let scratch = Scratch::new();
    let server = StandIn::start(Vec::new()).await;
    let folder = scratch.programs();
    fs::create_dir_all(folder.join("b13435")).unwrap();
    let lock = FileLock::try_take(&folder.join("lock")).unwrap().unwrap();
    let (clock, source) = (clock(), server.source(listed(b"")));
    let other = async {
        fs::write(folder.join("b13435/llama-server"), "").unwrap();
        drop(lock);
        clock.advance_through_sleep(Duration::from_secs(1)).await;
    };
    let both = async { tokio::join!(source.get(&folder, &clock), other) };
    let both = tokio::time::timeout(Duration::from_secs(10), both).await;
    let (got, ()) = both.expect("it ends");
    assert_eq!(got, Ok(folder.join("b13435/llama-server")));
    assert_eq!(server.requests(), Vec::<String>::new());
}

#[test]
fn there_is_a_build_for_each_machine_that_can_run_models() {
    let has_one = cfg!(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64")
    ));
    assert_eq!(ProgramArchive::for_this_machine().is_some(), has_one);
}
