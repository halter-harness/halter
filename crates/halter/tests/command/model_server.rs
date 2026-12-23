//! A stand-in for an OpenAI-compatible model server on the local machine. It answers each
//! request with the next scripted reply and keeps every request it got.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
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
        Self::serve(count, move |_| replies.next().unwrap())
    }

    /// Starts a server that answers each turn's request with that turn's reply, however often
    /// the turn is asked, as when a resume makes a lost call again. A request's turn is the
    /// number of assistant messages in it. It answers at most `most` requests.
    pub(crate) fn start_by_turn(replies: Vec<fn() -> Reply>, most: usize) -> ModelServer {
        Self::serve(most, move |request| {
            let turn = request.body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "assistant")
                .count();
            replies[turn]()
        })
    }

    fn serve(count: usize, mut reply_to: impl FnMut(&Request) -> Reply + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&requests);
        let thread = thread::spawn(move || {
            for _ in 0..count {
                let Ok((connection, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(connection);
                let request = read_request(&mut reader);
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

fn read_request(reader: &mut BufReader<TcpStream>) -> Request {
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
    Request {
        authorization,
        body,
    }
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
