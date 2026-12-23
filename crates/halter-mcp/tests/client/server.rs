//! A small server for each version of the protocol, speaking plain JSON lines.
//!
//! It is written without the protocol library, so the tests check what goes over the wire.

use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::task::JoinHandle;

/// Which version a server speaks, and how it takes a question it does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Speaks {
    /// The version of July 2026.
    New,
    /// The version of June 2025, answering an unknown request with an error.
    Old,
    /// The same, saying nothing to an unknown request.
    OldAndSilent,
    /// The same, ending at an unknown request.
    OldAndBrittle,
    /// The version of July 2026, though it is opened in the old way.
    NewOpenedAsOld,
    /// Neither, so it refuses both openings.
    Neither,
    /// Nothing at all, whatever it is asked.
    Mute,
}

/// Halter's two ends of the pipes, every message the server read, and the server's task.
#[derive(Debug)]
pub(crate) struct Started {
    pub(crate) output: DuplexStream,
    pub(crate) input: DuplexStream,
    pub(crate) seen: Seen,
    pub(crate) task: JoinHandle<()>,
}

/// Every message a server read, in order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Seen(Arc<Mutex<Vec<Value>>>);

impl Seen {
    fn push(&self, message: Value) {
        self.messages().push(message);
    }

    fn messages(&self) -> MutexGuard<'_, Vec<Value>> {
        self.0.lock().expect("no test panics while it holds this")
    }

    pub(crate) fn methods(&self) -> Vec<String> {
        self.messages()
            .iter()
            .filter_map(|message| message["method"].as_str().map(str::to_owned))
            .collect()
    }

    /// The names of the tools that were called, in order.
    pub(crate) fn calls(&self) -> Vec<String> {
        self.messages()
            .iter()
            .filter(|message| message["method"] == "tools/call")
            .filter_map(|message| message["params"]["name"].as_str().map(str::to_owned))
            .collect()
    }

    pub(crate) fn last(&self, method: &str) -> Value {
        let messages = self.messages();
        let found = messages.iter().rfind(|message| message["method"] == method);
        found.expect("the server read such a message").clone()
    }
}

/// Starts a server that offers `tools`, one list of them per page.
pub(crate) fn start(speaks: Speaks, pages: Vec<Value>) -> Started {
    let (output, to_halter) = tokio::io::duplex(1024);
    let (input, from_halter) = tokio::io::duplex(1024);
    let seen = Seen::default();
    let server = Server {
        speaks,
        pages,
        lines: BufReader::new(from_halter).lines(),
        to_halter,
        seen: seen.clone(),
    };
    Started {
        output,
        input,
        seen,
        task: tokio::spawn(server.run()),
    }
}

struct Server {
    speaks: Speaks,
    pages: Vec<Value>,
    lines: Lines<BufReader<DuplexStream>>,
    to_halter: DuplexStream,
    seen: Seen,
}

impl Server {
    /// Serves until Halter closes its end, or a call tells it to stop.
    async fn run(mut self) {
        while let Some(message) = self.next().await {
            // Notifications want no answer, and a mute server gives none.
            if message.get("id").is_none() || self.speaks == Speaks::Mute {
                continue;
            }
            let method = message["method"].as_str().unwrap_or_default();
            let known = match method {
                "tools/list" => {
                    let page = self.page(&message);
                    self.reply(&message, page).await;
                    true
                }
                "tools/call" => {
                    if !self.call(&message).await {
                        return;
                    }
                    true
                }
                "server/discover" if self.speaks == Speaks::New => {
                    self.reply(&message, discovered(&["2026-07-28"])).await;
                    true
                }
                "initialize"
                    if matches!(
                        self.speaks,
                        Speaks::Old | Speaks::OldAndSilent | Speaks::OldAndBrittle
                    ) =>
                {
                    self.reply(&message, initialized("2025-06-18")).await;
                    true
                }
                "initialize" if self.speaks == Speaks::NewOpenedAsOld => {
                    self.reply(&message, initialized("2026-07-28")).await;
                    true
                }
                "ping" if self.speaks != Speaks::New => {
                    self.reply(&message, json!({})).await;
                    true
                }
                _ => false,
            };
            if !known && self.speaks == Speaks::OldAndBrittle {
                return;
            }
            if !known && self.speaks != Speaks::OldAndSilent {
                self.refuse(&message, "Method not found").await;
            }
        }
    }

    async fn next(&mut self) -> Option<Value> {
        let line = self.lines.next_line().await.expect("a pipe in memory")?;
        let message: Value = serde_json::from_str(&line).expect("Halter sends JSON");
        self.seen.push(message.clone());
        Some(message)
    }

    fn page(&self, request: &Value) -> Value {
        let at: usize = request["params"]["cursor"]
            .as_str()
            .map_or(0, |cursor| cursor.parse().expect("a page number"));
        let mut page = json!({ "tools": self.pages[at % self.pages.len()] });
        if self.speaks == Speaks::New {
            // Long enough that a client which keeps lists would never ask again.
            page["ttlMs"] = json!(60_000);
            page["cacheScope"] = json!("private");
        }
        // A list with one empty page never ends.
        if at + 1 < self.pages.len() || self.pages == [json!([])] {
            page["nextCursor"] = json!((at + 1).to_string());
        }
        page
    }

    /// Does what the called tool's name says. False means that the server is gone.
    async fn call(&mut self, request: &Value) -> bool {
        match request["params"]["name"].as_str().expect("a name") {
            "echo" => {
                let text = request["params"]["arguments"].to_string();
                let result = json!({ "content": [{ "type": "text", "text": text }] });
                self.reply(request, result).await;
            }
            "answer" => {
                let result = request["params"]["arguments"].clone();
                self.reply(request, result).await;
            }
            "refuse" | "web_search" | "web_fetch" => self.refuse(request, "No such issue").await,
            "ask" => self.ask(request).await,
            "print" => {
                let line = request["params"]["arguments"]["line"]
                    .as_str()
                    .expect("a line");
                self.print(line).await;
            }
            // With its line ending this is 16 MiB to the byte.
            "print_the_most" => {
                self.print(&" ".repeat(16 * 1024 * 1024 - 1)).await;
                self.reply(request, json!({ "content": [] })).await;
            }
            "print_too_much" => self.print(&" ".repeat(16 * 1024 * 1024)).await,
            "never_answer" => {}
            "hang" => std::future::pending().await,
            "die" => return false,
            // Reads nothing meanwhile, so no answer to these gets through once the pipe is full.
            "only_ask" => {
                let id = "x".repeat(1024);
                for number in 0..1_000 {
                    let ping = json!({ "jsonrpc": "2.0", "id": format!("{number}{id}"), "method": "ping" });
                    self.print(&ping.to_string()).await;
                }
                self.reply(request, json!({ "content": [] })).await;
            }
            // Reads each answer before the next request.
            "ask_often" => {
                for number in 0..100 {
                    let ping = json!({ "jsonrpc": "2.0", "id": number, "method": "ping" });
                    self.print(&ping.to_string()).await;
                    let answer = self.next().await.expect("an answer");
                    assert_eq!(answer["id"], number);
                }
                self.reply(request, json!({ "content": [] })).await;
            }
            "answer_and_die" => {
                self.reply(request, json!({ "content": [] })).await;
                return false;
            }
            other => panic!("the test server has no tool {other}"),
        }
        true
    }

    /// Asks the user a question, the way each version does it.
    async fn ask(&mut self, request: &Value) {
        let question = json!({
            "method": "elicitation/create",
            "params": {
                "mode": "form",
                "message": "Which account?",
                "requestedSchema": { "type": "object", "properties": {} },
            },
        });
        if self.speaks == Speaks::New {
            let result = json!({
                "resultType": "input_required",
                "inputRequests": { "account": question },
            });
            return self.reply(request, result).await;
        }
        let mut asked = question;
        asked["jsonrpc"] = json!("2.0");
        asked["id"] = json!("question");
        self.print(&asked.to_string()).await;
        let answer = self.next().await.expect("an answer");
        assert_eq!(answer["id"], "question");
        let text = format!("got {}", answer["error"]["code"]);
        let result = json!({ "content": [{ "type": "text", "text": text }], "isError": true });
        self.reply(request, result).await;
    }

    async fn reply(&mut self, request: &Value, mut result: Value) {
        if self.speaks == Speaks::New && result.get("resultType").is_none() {
            result["resultType"] = json!("complete");
        }
        let answer = json!({ "jsonrpc": "2.0", "id": request["id"], "result": result });
        self.print(&answer.to_string()).await;
    }

    async fn refuse(&mut self, request: &Value, why: &str) {
        let error = json!({ "code": -32601, "message": why });
        let answer = json!({ "jsonrpc": "2.0", "id": request["id"], "error": error });
        self.print(&answer.to_string()).await;
    }

    async fn print(&mut self, line: &str) {
        // Halter may have closed its end over what was printed before.
        let _: Result<(), _> = self
            .to_halter
            .write_all(format!("{line}\n").as_bytes())
            .await;
    }
}

pub(crate) fn discovered(versions: &[&str]) -> Value {
    json!({
        "resultType": "complete",
        "supportedVersions": versions,
        "capabilities": { "tools": {} },
        "ttlMs": 0,
        "cacheScope": "private",
    })
}

fn initialized(version: &str) -> Value {
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "made-up", "version": "1.0.0" },
    })
}
