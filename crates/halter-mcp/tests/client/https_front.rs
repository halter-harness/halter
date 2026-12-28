//! Puts the scripted server behind an address on this machine, speaking plain HTTP by hand, so
//! the tests check what goes over the wire.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines,
};
use tokio::net::TcpListener;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::task::JoinHandle;

use crate::server::{Seen, Speaks, start};

/// The session a server of the older versions opens.
pub(crate) const SESSION: &str = "made-up-session";

/// How a hosted server sends what it says to a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answers {
    /// The answer alone, as one JSON text.
    Json,
    /// Everything it says until the answer, as one event each.
    Events,
}

/// A hosted server. It goes away when this is dropped.
#[derive(Debug)]
pub(crate) struct Front {
    pub(crate) port: u16,
    /// Every message the server behind the address read.
    pub(crate) seen: Seen,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

#[derive(Debug)]
struct Shared {
    answers: Answers,
    /// The first lines and headers of every request.
    heads: Mutex<Vec<String>>,
    /// Whole responses to give instead, each to the next request with this method.
    instead: Mutex<VecDeque<(&'static str, String)>>,
    /// What the next calls return, one each, without the server seeing them.
    results: Mutex<VecDeque<Value>>,
    to_server: tokio::sync::Mutex<DuplexStream>,
    from_server: tokio::sync::Mutex<Lines<BufReader<DuplexStream>>>,
}

impl Drop for Front {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Front {
    pub(crate) async fn new(speaks: Speaks, answers: Answers) -> Front {
        Front::at(0, speaks, answers, json!([])).await
    }

    /// A server that offers `tools` at `port`, or at any free one for port 0.
    pub(crate) async fn at(port: u16, speaks: Speaks, answers: Answers, tools: Value) -> Front {
        let listener = TcpListener::bind(("127.0.0.1", port)).await;
        let listener = listener.expect("the port is free");
        let server = start(speaks, vec![tools]);
        let shared = Arc::new(Shared {
            answers,
            heads: Mutex::default(),
            instead: Mutex::default(),
            results: Mutex::default(),
            to_server: tokio::sync::Mutex::new(server.input),
            from_server: tokio::sync::Mutex::new(BufReader::new(server.output).lines()),
        });
        Front {
            port: listener.local_addr().expect("an address").port(),
            seen: server.seen,
            shared: Arc::clone(&shared),
            task: tokio::spawn(accept(listener, shared)),
        }
    }

    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    /// Gives `response` to the next request with this method, which the server never sees, and
    /// closes the connection.
    pub(crate) fn instead(&self, method: &'static str, response: impl Into<String>) {
        let mut instead = self.shared.instead.lock().expect("no test panics here");
        instead.push_back((method, response.into()));
    }

    /// Returns `result` to the next call, which the server never sees.
    pub(crate) fn returns(&self, result: Value) {
        let mut results = self.shared.results.lock().expect("no test panics here");
        results.push_back(result);
    }

    /// Waits until no connection waits for an answer any more.
    pub(crate) async fn until_nobody_waits(&self) {
        let _free = self.shared.from_server.lock().await;
    }

    /// The first lines and headers of every request so far, in lower case.
    pub(crate) fn heads(&self) -> MutexGuard<'_, Vec<String>> {
        self.shared.heads.lock().expect("no test panics here")
    }
}

/// Takes connections until it is stopped, which closes them all.
async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let mut connections = tokio::task::JoinSet::new();
    while let Ok((stream, _)) = listener.accept().await {
        let (from_halter, to_halter) = stream.into_split();
        let shared = Arc::clone(&shared);
        connections.spawn(serve(BufReader::new(from_halter), to_halter, shared));
    }
}

/// Answers the request of one connection.
async fn serve(
    mut from_halter: BufReader<OwnedReadHalf>,
    mut to_halter: OwnedWriteHalf,
    shared: Arc<Shared>,
) {
    if let Some((head, body)) = read_request(&mut from_halter).await {
        let stopped = head.starts_with("delete");
        shared.heads.lock().expect("no test panics here").push(head);
        if stopped {
            write(
                &mut to_halter,
                "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
            )
            .await;
            return hang_up_on_the_next(from_halter).await;
        }
        let message: Value = serde_json::from_slice(&body).expect("a message");
        if let Some(response) =
            take_instead(&shared, &message).or_else(|| take_result(&shared, &message))
        {
            write(&mut to_halter, &response).await;
            return;
        }
        write_line(&shared, &message).await;
        if message.get("id").is_none() || message.get("method").is_none() {
            write(
                &mut to_halter,
                "HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\n\r\n",
            )
            .await;
            return hang_up_on_the_next(from_halter).await;
        }
        tokio::select! {
            () = answer(&message, &mut to_halter, &shared) => {}
            // Halter hung up, so nobody waits for the answer.
            _ = from_halter.read_u8() => {}
        }
    }
}

/// Keeps a connection open and closes it as soon as another request comes. A server that starts
/// again, or that closes a connection after a quiet time, does this to a request that is on its
/// way at that moment.
async fn hang_up_on_the_next(mut from_halter: BufReader<OwnedReadHalf>) {
    // Halter may close the connection first.
    let _ = from_halter.read_u8().await;
}

/// The first lines and headers of a request, in lower case, and its body.
pub(crate) async fn read_request(
    from_halter: &mut BufReader<impl AsyncRead + Unpin>,
) -> Option<(String, Vec<u8>)> {
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        if from_halter.read_line(&mut head).await.ok()? == 0 {
            return None;
        }
    }
    let head = head.to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "));
    let length = length.map_or(0, |length| length.parse().expect("a length"));
    let mut body = vec![0; length];
    from_halter.read_exact(&mut body).await.ok()?;
    Some((head, body))
}

fn take_instead(shared: &Shared, message: &Value) -> Option<String> {
    let mut instead = shared.instead.lock().expect("no test panics here");
    let at = instead
        .iter()
        .position(|(method, _)| message["method"] == *method)?;
    instead.remove(at).map(|(_, response)| response)
}

fn take_result(shared: &Shared, message: &Value) -> Option<String> {
    let mut results = shared.results.lock().expect("no test panics here");
    if message["method"] != "tools/call" {
        return None;
    }
    let result = results.pop_front()?;
    let body = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
    Some(json_response("200 OK", "", &body.to_string()))
}

/// Passes on what the server says to `request`, and closes the connection after it.
async fn answer(request: &Value, to_halter: &mut OwnedWriteHalf, shared: &Shared) {
    let mut from_server = shared.from_server.lock().await;
    let session = if request["method"] == "initialize" {
        format!("mcp-session-id: {SESSION}\r\n")
    } else {
        String::new()
    };
    if shared.answers == Answers::Events {
        let head = format!(
            "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-type: text/event-stream; charset=utf-8\r\n{session}\r\n: hello\n\n"
        );
        write(to_halter, &head).await;
    }
    while let Ok(Some(line)) = from_server.next_line().await {
        let message: Value = serde_json::from_str(&line).unwrap_or_default();
        let last = message["id"] == request["id"] && message.get("method").is_none();
        if shared.answers == Answers::Events {
            write(to_halter, &format!("event: message\ndata: {line}\n\n")).await;
        } else if last {
            write(to_halter, &json_response("200 OK", &session, &line)).await;
        }
        if last {
            return;
        }
    }
}

/// A response that holds the JSON text `body`.
pub(crate) fn json_response(status: &str, headers: &str, body: &str) -> String {
    let length = body.len();
    format!(
        "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {length}\r\n{headers}\r\n{body}"
    )
}

async fn write_line(shared: &Shared, message: &Value) {
    let line = format!("{message}\n");
    let mut to_server = shared.to_server.lock().await;
    // The server may be gone, and then its output ends too.
    let _: Result<(), _> = to_server.write_all(line.as_bytes()).await;
}

async fn write(to_halter: &mut OwnedWriteHalf, text: &str) {
    // Halter may have closed the connection already.
    let _: Result<(), _> = to_halter.write_all(text.as_bytes()).await;
}
