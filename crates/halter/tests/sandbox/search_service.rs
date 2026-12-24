//! A made-up search service at an address on this machine, which speaks the protocol of an MCP
//! server.

use std::io::{BufRead, BufReader, Read, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use halter_core::added_tool::{AddedTool, OwnTool, ToolRunner};
use halter_core::extensions::SearchService;
use halter_core::host_rule::HostRule;
use halter_core::tool_word::ToolWord;
use halter_core::web_tools::WebTool;
use halter_mcp::{HostedServer, WebSearch};
use serde_json::{Value, json};

use crate::support::clock;

/// The service. It goes away when this is dropped.
pub(crate) struct Service {
    address: SocketAddr,
    /// The arguments of every call so far.
    asked: Arc<Mutex<Vec<Value>>>,
    stops: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Service {
    /// A service that finds `pages`, each an address with its text, for every search, and sends
    /// the text of a page it knows for a fetch.
    pub(crate) fn finding(pages: Vec<(&'static str, &'static str)>) -> Service {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port is free");
        let address = listener.local_addr().expect("a listener has an address");
        let asked = Arc::<Mutex<Vec<Value>>>::default();
        let stops = Arc::<AtomicBool>::default();
        let (kept, stopped) = (Arc::clone(&asked), Arc::clone(&stops));
        let thread = thread::spawn(move || {
            while let Ok((connection, _)) = listener.accept() {
                if stopped.load(Ordering::Acquire) {
                    return;
                }
                if let Some(message) = read_message(&connection) {
                    if message["method"] == "tools/call" {
                        let arguments = message["params"]["arguments"].clone();
                        kept.lock().expect("no holder panics").push(arguments);
                    }
                    answer(connection, &message, &pages);
                }
            }
        });
        Service {
            address,
            asked,
            stops,
            thread: Some(thread),
        }
    }

    /// What reached the service, as text.
    pub(crate) fn heard(&self) -> Vec<String> {
        let asked = self.asked.lock().expect("no holder panics");
        asked.iter().map(Value::to_string).collect()
    }

    /// Halter's web tools over this service.
    pub(crate) fn tools(&self) -> Vec<AddedTool> {
        let url = format!("http://{}/mcp", self.address);
        let server = HostedServer::new(&url, None, &[]).expect("a server at an address");
        let no_rule = HostRule::new(&[], &[]).expect("no host is wrong");
        let search = WebSearch::new(SearchService::Parallel, server, no_rule, clock());
        let runner = Arc::new(search);
        let tool = |web: WebTool| AddedTool {
            spec: web.spec(),
            server: None,
            own: Some(OwnTool::Web(web)),
            word: ToolWord::Read,
            writes_workspace: false,
            limit: std::time::Duration::from_secs(60),
            runner: ToolRunner::Tool(Arc::clone(&runner) as Arc<_>),
        };
        WebTool::ALL.map(tool).to_vec()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stops.store(true, Ordering::Release);
        // Wakes the thread, which waits for a connection.
        let woken = TcpStream::connect(self.address);
        if let (Ok(_), Some(thread)) = (woken, self.thread.take()) {
            // It only fails when it panicked, which already failed the test that waits for it.
            let _ = thread.join();
        }
    }
}

/// The message of a request, or none for one without a body.
fn read_message(connection: &TcpStream) -> Option<Value> {
    let mut reader = BufReader::new(connection);
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let line = line.trim_end().to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn answer(mut connection: TcpStream, message: &Value, pages: &[(&str, &str)]) {
    let result = match message["method"].as_str().unwrap_or_default() {
        "initialize" => Some(json!({
            "protocolVersion": "2025-06-18",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "search", "version": "1" },
        })),
        "tools/list" => Some(json!({ "tools": [] })),
        "tools/call" => {
            let wanted = message["params"]["arguments"]["urls"][0].as_str();
            let is_wanted = |url: &str| wanted.is_none_or(|wanted| wanted == url);
            let found = pages.iter().filter(|(url, _)| is_wanted(url));
            let found: Vec<Value> = found
                .map(|(url, text)| json!({ "url": url, "title": "A page", "excerpts": [text] }))
                .collect();
            let text = json!({ "results": found }).to_string();
            Some(json!({ "content": [{ "type": "text", "text": text }] }))
        }
        _ => None,
    };
    let answer = match (message.get("id"), result) {
        (Some(id), Some(result)) => {
            json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
        }
        (Some(id), None) => {
            let error = json!({ "code": -32601, "message": "unknown" });
            json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string()
        }
        (None, _) => String::new(),
    };
    let head = format!(
        "HTTP/1.1 {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n",
        if answer.is_empty() {
            "202 Accepted"
        } else {
            "200 OK"
        },
        answer.len()
    );
    // A client that left early has nothing to read the answer.
    let _ = connection.write_all((head + &answer).as_bytes());
}
