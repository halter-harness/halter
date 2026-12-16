//! A server on the local machine that answers each request with the next stored reply, and
//! keeps every request it got, so an adapter can be tested without reaching a provider.

#![expect(
    clippy::unwrap_used,
    reason = "test support, where a panic fails the test that hit it, as a test's own unwrap does"
)]

use std::fmt::Write;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// A request as the server read it.
#[derive(Debug, Clone)]
pub(crate) struct RecordedRequest {
    pub(crate) path: String,
    /// Header names in lowercase, in the order they came.
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Value,
}

impl RecordedRequest {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What the server sends back for one request.
pub(crate) struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    chunks: Vec<Vec<u8>>,
    then: Then,
}

/// What the server does after the stored part of a reply.
#[derive(Clone, Copy)]
enum Then {
    Close,
    KeepQuiet,
}

impl Reply {
    /// A 200 that streams `body` in small pieces, so the reader has to put lines and characters
    /// back together across them.
    pub(crate) fn stream(body: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("content-type".to_owned(), "text/event-stream".to_owned())],
            chunks: body.as_bytes().chunks(7).map(<[u8]>::to_vec).collect(),
            then: Then::Close,
        }
    }

    /// A reply with this status and body in one piece. The body need not be text.
    pub(crate) fn status(status: u16, body: impl AsRef<[u8]>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            chunks: vec![body.as_ref().to_vec()],
            then: Then::Close,
        }
    }

    /// Reads the request and then sends nothing, holding the connection open.
    pub(crate) fn silence() -> Self {
        Self {
            status: 0,
            headers: Vec::new(),
            chunks: Vec::new(),
            then: Then::KeepQuiet,
        }
    }

    pub(crate) fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }
}

pub(crate) struct ScriptedServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    quiet: Arc<Notify>,
    task: JoinHandle<()>,
}

impl ScriptedServer {
    /// Starts a server that answers one request with each reply, in order, then stops.
    pub(crate) async fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let quiet = Arc::new(Notify::new());
        let gone_quiet = Arc::clone(&quiet);
        let task = tokio::spawn(async move {
            for reply in replies {
                let (mut connection, _) = listener.accept().await.unwrap();
                let request = read_request(&mut connection).await;
                recorded.lock().unwrap().push(request);
                write_reply(&mut connection, reply, &gone_quiet).await;
            }
        });
        Self {
            base_url,
            requests,
            quiet,
            task,
        }
    }

    pub(crate) fn base_url(&self) -> &str {
        &self.base_url
    }

    pub(crate) fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// Runs `call`, pausing the test's clock once a reply has gone quiet, and returns what the
    /// call gave with the time the clock paused at. From then on the clock jumps straight to the
    /// next timer whenever the runtime is idle, so a stall limit of minutes passes at once.
    ///
    /// The clock must run while the connection opens: a paused clock jumps whenever no socket
    /// is ready at that instant, and on macOS a loopback connection is not always ready yet,
    /// so the client's connect limit would fire first. A call that ends before the server goes
    /// quiet fails the test rather than leaving it waiting.
    pub(crate) async fn call_pausing_time_once_quiet<T>(
        &self,
        call: impl Future<Output = T>,
    ) -> (T, Instant) {
        let mut call = std::pin::pin!(call);
        tokio::select! {
            _ = call.as_mut() => panic!("the call ended before the server went quiet"),
            () = self.quiet.notified() => {}
        }
        tokio::time::pause();
        let paused_at = Instant::now();
        (call.await, paused_at)
    }
}

impl Drop for ScriptedServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn read_request(connection: &mut TcpStream) -> RecordedRequest {
    let mut bytes = Vec::new();
    let head_end = loop {
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
        read_more(connection, &mut bytes).await;
    };
    let head = String::from_utf8(bytes[..head_end].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let path = lines.next().unwrap().split(' ').nth(1).unwrap().to_owned();
    let headers: Vec<(String, String)> = lines
        .map(|line| {
            let (name, value) = line.split_once(':').unwrap();
            (name.trim().to_lowercase(), value.trim().to_owned())
        })
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .map_or(0, |(_, value)| value.parse().unwrap());
    let body_start = head_end + 4;
    while bytes.len() < body_start + length {
        read_more(connection, &mut bytes).await;
    }
    let body =
        serde_json::from_slice(&bytes[body_start..body_start + length]).unwrap_or(Value::Null);
    RecordedRequest {
        path,
        headers,
        body,
    }
}

async fn read_more(connection: &mut TcpStream, bytes: &mut Vec<u8>) {
    let mut buffer = [0; 4096];
    let read = connection.read(&mut buffer).await.unwrap();
    assert!(read > 0, "the client closed the connection mid-request");
    bytes.extend_from_slice(&buffer[..read]);
}

async fn write_reply(connection: &mut TcpStream, reply: Reply, gone_quiet: &Notify) {
    if reply.status != 0 {
        // No length is given and the connection closes after the body, so the body ends
        // wherever the stored reply ends, even part way through an event.
        let mut head = format!(
            "HTTP/1.1 {} Scripted\r\nconnection: close\r\n",
            reply.status
        );
        for (name, value) in &reply.headers {
            write!(head, "{name}: {value}\r\n").unwrap();
        }
        head.push_str("\r\n");
        connection.write_all(head.as_bytes()).await.unwrap();
        for chunk in reply.chunks {
            connection.write_all(&chunk).await.unwrap();
            connection.flush().await.unwrap();
        }
    }
    match reply.then {
        Then::Close => connection.shutdown().await.unwrap(),
        Then::KeepQuiet => {
            gone_quiet.notify_one();
            std::future::pending::<()>().await;
        }
    }
}
