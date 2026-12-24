//! A stand-in for an OpenAI-compatible model server on the local machine. It answers each
//! request with the next scripted reply and keeps every request it got.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use serde_json::{Value, json};

/// What the server does with one request.
pub(crate) enum Reply {
    /// A 200 that streams this body and closes the connection.
    Stream(String),
    /// Reads the request and sends nothing until the client hangs up.
    Silence,
    /// A reply with this status and JSON body, such as a refused key.
    Status(u16, Value),
    /// Does this first, as when the user saves a file mid-session, then sends the reply.
    After(Box<dyn FnOnce() + Send>, Box<Reply>),
}

/// A request as the server read it.
#[derive(Debug, Clone)]
pub(crate) struct Request {
    /// The `authorization` header, if any.
    pub(crate) authorization: Option<String>,
    pub(crate) body: Value,
}

pub(crate) struct ModelServer {
    pub(crate) base_url: String,
    requests: Arc<Mutex<Vec<Request>>>,
    thread: Option<JoinHandle<()>>,
}

impl ModelServer {
    /// Starts a server that answers one request with each reply, in order, then stops.
    pub(crate) fn start(replies: Vec<Reply>) -> ModelServer {
        let count = replies.len();
        let mut replies = replies.into_iter();
        Self::serve(&own_path(), count, move |_| replies.next().unwrap())
    }

    /// The same, with its API where Halter looks for a model server when it knows only the port.
    pub(crate) fn start_to_be_found(replies: Vec<Reply>) -> ModelServer {
        let count = replies.len();
        let mut replies = replies.into_iter();
        Self::serve("", count, move |_| replies.next().unwrap())
    }

    /// Starts a server that answers each turn's request with that turn's reply, however often
    /// the turn is asked, as when a resume makes a lost call again. A request's turn is the
    /// number of assistant messages in it. It answers at most `most` requests.
    pub(crate) fn start_by_turn(replies: Vec<fn() -> Reply>, most: usize) -> ModelServer {
        Self::serve(&own_path(), most, move |request| {
            let turn = request.body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "assistant")
                .count();
            replies[turn]()
        })
    }

    /// Starts a server that answers each of `count` requests with what `reply_to` makes of it.
    #[cfg(feature = "crash-points")]
    pub(crate) fn start_answering(
        count: usize,
        reply_to: impl FnMut(&Request) -> Reply + Send + 'static,
    ) -> ModelServer {
        Self::serve(&own_path(), count, reply_to)
    }

    /// Answers `count` requests for an address under `path`.
    fn serve(
        path: &str,
        count: usize,
        mut reply_to: impl FnMut(&Request) -> Reply + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}{path}/v1", listener.local_addr().unwrap());
        let path = format!("{path}/");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&requests);
        let thread = thread::spawn(move || {
            let mut answered = 0;
            while answered < count {
                let Ok((connection, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(connection);
                let (address, request) = read_request(&mut reader);
                // The system can give this port to a server right after another test's has stopped,
                // while a Halter of that test still tries to reach it.
                if !address.starts_with(&path) {
                    continue;
                }
                answered += 1;
                let reply = reply_to(&request);
                kept.lock().unwrap().push(request);
                send(reader.into_inner(), reply);
            }
        });
        ModelServer {
            base_url,
            requests,
            thread: Some(thread),
        }
    }

    /// Every request so far, in the order they came.
    pub(crate) fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// Waits until every scripted reply has been sent.
    pub(crate) fn finish(mut self) -> Vec<Request> {
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
        self.requests()
    }
}

fn send(mut connection: TcpStream, reply: Reply) {
    // The client may have hung up after a cancel or a crash, which is no failure here.
    match reply {
        Reply::Stream(body) => {
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\
                connection: close\r\n\r\n";
            let _ = connection.write_all(head.as_bytes());
            let _ = connection.write_all(body.as_bytes());
        }
        Reply::Status(status, body) => {
            let body = body.to_string();
            let head = format!(
                "HTTP/1.1 {status} Example\r\ncontent-type: application/json\r\n\
                 content-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = connection.write_all(head.as_bytes());
            let _ = connection.write_all(body.as_bytes());
        }
        Reply::After(first, reply) => {
            first();
            send(connection, *reply);
        }
        Reply::Silence => {
            // Returns once the client closes the connection.
            let _ = connection.read_to_end(&mut Vec::new());
        }
    }
}

/// The path that no other test's server has.
fn own_path() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("/{}-{number}", std::process::id())
}

/// Reads one request, and the path it is for.
fn read_request(reader: &mut BufReader<TcpStream>) -> (String, Request) {
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut length = 0;
    let mut authorization = None;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap(),
                "authorization" => authorization = Some(value.trim().to_owned()),
                _ => {}
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body = match length {
        0 => Value::Null,
        _ => serde_json::from_slice(&body).unwrap(),
    };
    let request = Request {
        authorization,
        body,
    };
    (path, request)
}

#[test]
fn a_request_that_is_meant_for_another_server_takes_no_reply() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let address = server.base_url.trim_start_matches("http://");
    let (host, own) = address.split_once('/').unwrap();
    let ask = |path: &str| {
        let mut connection = TcpStream::connect(host).unwrap();
        let request = format!("POST /{path}/chat/completions HTTP/1.1\r\n\r\n");
        connection.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        // A connection that is closed without an answer can also end in an error.
        let _ = connection.read_to_string(&mut answer);
        answer
    };
    assert_eq!(ask("v1"), "");
    assert_eq!(ask(&format!("1{own}")), "");
    assert!(ask(own).contains("Hello."));
    assert_eq!(server.finish().len(), 1);
}

/// A streamed reply that asks for one tool call.
pub(crate) fn tool_call(id: &str, name: &str, input: &Value) -> Reply {
    said_then_tool_call(None, id, name, input)
}

/// A streamed reply that says `text`, if any, then asks for one tool call.
pub(crate) fn said_then_tool_call(
    text: Option<&str>,
    id: &str,
    name: &str,
    input: &Value,
) -> Reply {
    let start = json!({"index": 0, "delta": {"role": "assistant", "content": text, "tool_calls": [
        {"index": 0, "id": id, "type": "function",
         "function": {"name": name, "arguments": input.to_string()}}
    ]}, "finish_reason": null});
    let end = json!({"index": 0, "delta": {}, "finish_reason": "tool_calls"});
    Reply::Stream(stream(&[start, end]))
}

/// A streamed reply that says `text` and asks for no tool.
pub(crate) fn text(text: &str) -> Reply {
    let start = json!({"index": 0, "delta": {"role": "assistant", "content": text},
        "finish_reason": null});
    let end = json!({"index": 0, "delta": {}, "finish_reason": "stop"});
    Reply::Stream(stream(&[start, end]))
}

/// `reply`, with the tokens that the server says its request and it had.
#[cfg(feature = "crash-points")]
pub(crate) fn with_tokens(reply: Reply, request: u64, output: u64) -> Reply {
    let Reply::Stream(body) = reply else {
        panic!("only a streamed reply reports tokens");
    };
    let counted = body
        .replace(
            "\"prompt_tokens\":1000",
            &format!("\"prompt_tokens\":{request}"),
        )
        .replace(
            "\"completion_tokens\":50",
            &format!("\"completion_tokens\":{output}"),
        );
    assert_ne!(counted, body, "the reply's tokens are written another way");
    Reply::Stream(counted)
}

fn stream(choices: &[Value]) -> String {
    let mut body = String::new();
    for choice in choices {
        let chunk = json!({"id": "example-1", "object": "chat.completion.chunk",
            "model": "example-model-1", "choices": [choice]});
        write!(body, "data: {chunk}\n\n").unwrap();
    }
    let usage = json!({"id": "example-1", "object": "chat.completion.chunk",
        "model": "example-model-1", "choices": [],
        "usage": {"prompt_tokens": 1000, "completion_tokens": 50, "total_tokens": 1050}});
    write!(body, "data: {usage}\n\ndata: [DONE]\n\n").unwrap();
    body
}
