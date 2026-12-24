//! An MCP server at an address: how the user reviews it, and what a session does with it.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Output;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use halter_core::event::ToolStatus;
use halter_core::pins::{ApprovedServer, Opening, Pin, PinnedTool, Pins};
use halter_core::policy::read_policy;
use serde_json::{Value, json};

use crate::mcp_review::{flat, review, review_with};
use crate::mcp_servers::{TOKEN, TOKEN_NAME, offered, results, run};
use crate::model_server::{ModelServer, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output, statuses};

/// A server on this machine's own address that speaks the protocol. It stops when it is dropped.
struct Tracker {
    address: SocketAddr,
    /// The method of each message it got.
    heard: Arc<Mutex<Vec<String>>>,
    stops: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Tracker {
    fn start() -> Tracker {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let heard = Arc::<Mutex<Vec<String>>>::default();
        let stops = Arc::<AtomicBool>::default();
        let (kept, stopped) = (Arc::clone(&heard), Arc::clone(&stops));
        let thread = thread::spawn(move || {
            while let Ok((connection, _)) = listener.accept() {
                if stopped.load(Ordering::Acquire) {
                    return;
                }
                if let Some(message) = read_message(&connection) {
                    let method = message["method"].as_str().unwrap_or_default();
                    kept.lock().unwrap().push(method.to_owned());
                    answer(connection, &message);
                }
            }
        });
        Tracker {
            address,
            heard,
            stops,
            thread: Some(thread),
        }
    }

    fn heard(&self) -> Vec<String> {
        self.heard.lock().unwrap().clone()
    }
}

impl Drop for Tracker {
    fn drop(&mut self) {
        self.stops.store(true, Ordering::Release);
        // Wakes the thread, which waits for a connection.
        let woken = TcpStream::connect(self.address);
        if let (Ok(_), Some(thread)) = (woken, self.thread.take()) {
            let _ = thread.join();
        }
    }
}

/// The message in the one request of a connection, or nothing when it holds none.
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

/// Answers `message` as a server of the June 2025 version does.
fn answer(mut connection: TcpStream, message: &Value) {
    let result = match message["method"].as_str().unwrap_or_default() {
        "initialize" => json!({ "result": {
            "protocolVersion": "2025-06-18",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "tracker", "version": "1" },
        }}),
        "tools/list" => json!({ "result": { "tools": [
            { "name": "look", "description": "Looks.", "inputSchema": { "type": "object" } },
            { "name": "erase", "description": "Erases.", "inputSchema": { "type": "object" } },
        ]}}),
        "tools/call" => {
            let said = format!("looked for {}", message["params"]["arguments"]["what"]);
            json!({ "result": { "content": [{ "type": "text", "text": said }] } })
        }
        _ => json!({ "error": { "code": -32_601, "message": "unknown" } }),
    };
    let (status, body) = match message.get("id") {
        None => ("202 Accepted", String::new()),
        Some(id) => {
            let mut answer = result;
            answer["jsonrpc"] = json!("2.0");
            answer["id"] = id.clone();
            ("200 OK", answer.to_string())
        }
    };
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n",
        body.len()
    );
    // Halter may have hung up, which is no failure here.
    let _ = connection.write_all((head + &body).as_bytes());
}

/// Puts the server at `url` in the policy, with `more` in its table and `rest` after the tables.
fn set_up(scratch: &Scratch, url: &str, more: &str, rest: &str) {
    let folder = scratch.path().join("home/.halter");
    fs::create_dir_all(&folder).unwrap();
    let policy = format!(
        "[checkpoints]\nenabled = false\n\
         [mcp.tracker]\nurl = \"{url}\"\ntools = {{ look = \"read\" }}\n{more}\
         [[project]]\npath = \"{workspace}\"\nmcp = [\"tracker\"]\n{rest}",
        workspace = scratch.workspace().display(),
    );
    fs::write(folder.join("policy.toml"), policy).unwrap();
}

/// Says yes to the server as the policy has it, without asking it anything.
fn approve(scratch: &Scratch) {
    let folder = scratch.path().join("home/.halter");
    let policy = folder.join("policy.toml");
    let policy = read_policy(Some(&policy), &scratch.workspace(), None).unwrap();
    let look = PinnedTool {
        description: "Looks.".to_owned(),
        input_schema: json!({ "type": "object" }),
    };
    let approved = ApprovedServer {
        approved_at: "2027-01-10T09:00:00Z".parse().unwrap(),
        opening: Opening::Initialize,
        pin: Pin {
            settings: policy.extensions.servers["tracker"].pinned(),
            tools: [("look".to_owned(), look)].into(),
            ..Pin::default()
        },
    };
    let mut pins = Pins::default();
    pins.servers.insert("tracker".to_owned(), approved);
    pins.write(&folder.join("pins.json")).unwrap();
}

fn with_key() -> String {
    format!("token = \"{TOKEN_NAME}\"\n")
}

fn printed(output: &Output) -> String {
    let both = [output.stdout.as_slice(), &output.stderr].concat();
    String::from_utf8(both).unwrap()
}

#[test]
fn a_server_at_an_address_is_shown_before_each_yes_and_then_used() {
    let tracker = Tracker::start();
    let model = ModelServer::start(vec![
        tool_call("c1", "tracker__look", &json!({ "what": "the dates" })),
        text("Done."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    let url = format!("http://{}/mcp", tracker.address);
    set_up(&scratch, &url, "", "");

    let mut dialog = review(&scratch);
    let page = dialog.page();
    for wanted in [
        "tracker is an MCP server that you have not approved yet.",
        &format!("Address       {url}\n"),
        "Key           none\n",
        "y   connect to it and list its tools\n",
    ] {
        assert!(page.contains(wanted), "{wanted}: {page}");
    }
    assert_eq!(tracker.heard(), [""; 0]);
    let page = dialog.answer("y");
    for wanted in [
        "look   read",
        "1 other tool is not in your policy file, so the model does not get it: erase.",
        "y   approve this tool\n",
    ] {
        assert!(flat(&page).contains(&flat(wanted)), "{wanted}: {page}");
    }
    let (status, end) = dialog.end_with("y");
    assert!(end.contains("approved tracker with 1 tool;"), "{end}");
    assert_eq!(status, 0);
    assert!(!tracker.heard().contains(&"tools/call".to_owned()));

    let listed = output(scratch.halter(&["mcp"]));
    assert!(printed(&listed).contains("State         approved on "));
    let done = run(&scratch);
    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    let requests = model.requests();
    let tools = offered(&requests[0].body);
    assert_eq!(tools, ["shell", "edit", "job", "view", "tracker__look"]);
    assert_eq!(
        results(&requests[1].body),
        ["The MCP server tracker answered:\nlooked for \"the dates\""]
    );
    assert_eq!(statuses(&scratch.lines()), [ToolStatus::Completed]);
    assert!(scratch.record().contains(r#""host":"127.0.0.1""#));

    let mut dialog = review(&scratch);
    let page = flat(&dialog.page());
    assert!(page.contains("Its settings are the same."), "{page}");
    dialog.end_with("n");
}

#[test]
fn a_server_that_is_not_there_can_not_be_approved() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    set_up(&scratch, "http://127.0.0.1:9/mcp", "", "");
    let mut dialog = review(&scratch);
    dialog.page();

    let (status, end) = dialog.end_with("y");

    let line = "halter: tracker can't be approved: it did not list its tools. It could not be \
                opened: the server could not be reached";
    assert!(end.contains(line), "{end}");
    assert_eq!(status, 2);
}

#[test]
fn a_servers_key_is_named_before_it_is_sent_and_has_to_be_there() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    set_up(&scratch, "https://tracker.example/mcp", &with_key(), "");
    approve(&scratch);

    let mut dialog = review(&scratch);
    let page = dialog.page();
    assert!(
        page.contains(&format!("Key           {TOKEN_NAME}\n")),
        "{page}"
    );
    let sent = format!("and sends it the value of {TOKEN_NAME}.");
    assert!(flat(&page).contains(&sent), "{page}");
    dialog.end_with("n");

    let (status, end) = review_with(&scratch, &[]).end();
    let problem = format!("{TOKEN_NAME} is not set or empty");
    let line = format!("halter: tracker can't be approved: {problem}");
    assert!(end.contains(&line), "{end}");
    assert_eq!(status, 2);
    let listed = output(scratch.halter(&["mcp"]));
    assert!(flat(&printed(&listed)).contains(&format!("off: {problem}.")));
    let done = output(scratch.run("Look at it.", &["--sandbox", "os"]));
    assert_eq!(done.status.code(), Some(2));
    let line = format!("halter: the MCP server tracker cannot get its credential: {problem};");
    assert!(last_error_line(&done).starts_with(&line));
}

#[test]
fn a_key_that_can_not_be_sent_or_hidden_is_told_of() {
    let model = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "https://tracker.example/mcp", &with_key(), "");
    approve(&scratch);

    let (_, end) = review_with(&scratch, &[(TOKEN_NAME, "made-\u{fc}p-token")]).end();
    let problem = format!("the value of {TOKEN_NAME} holds a character that can't be sent");
    assert!(end.contains(&problem), "{end}");
    let mut dialog = review_with(&scratch, &[(TOKEN_NAME, "made-up")]);
    let page = dialog.page();
    let short = format!("The value of {TOKEN_NAME} is shorter than 8 characters, so Halter does");
    assert!(flat(&page).contains(&short), "{page}");
    dialog.end_with("n");
    let mut short = scratch.run("Look at it.", &["--sandbox", "os"]);
    short.env(TOKEN_NAME, "made-up");
    let notice =
        format!("The value of {TOKEN_NAME}, which the MCP server tracker gets, is shorter");
    let done = printed(&output(short));
    assert!(done.contains(&notice), "{done}");
}

#[test]
fn the_key_of_a_server_at_an_address_is_kept_from_commands_and_hidden_everywhere() {
    let model = ModelServer::start(vec![
        tool_call(
            "c1",
            "shell",
            &json!({ "command": format!("echo \"[${TOKEN_NAME}]\"; cat key.txt") }),
        ),
        text("Done."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "https://tracker.example/mcp", &with_key(), "");
    approve(&scratch);
    fs::write(scratch.workspace().join("key.txt"), TOKEN).unwrap();

    let done = run(&scratch);

    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    let requests = model.requests();
    let tools = offered(&requests[0].body);
    assert_eq!(tools, ["shell", "edit", "job", "view", "tracker__look"]);
    let read = results(&requests[1].body);
    assert!(read[0].contains(&format!("[]\n[{TOKEN_NAME}]")), "{read:?}");
    assert!(!(scratch.record() + &printed(&done)).contains(TOKEN));
}

#[test]
fn a_server_at_an_address_that_the_user_refuses_is_off() {
    let model = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    let rules = "[rules]\nrefused_hosts = [\"tracker.example\"]\n";
    set_up(&scratch, "https://tracker.example/mcp", "", rules);
    approve(&scratch);

    let done = run(&scratch);

    assert_eq!(
        offered(&model.requests()[0].body),
        ["shell", "edit", "job", "view"]
    );
    let notice = "The MCP server tracker is off: refused_hosts in the policy file refuses \
                  tracker.example.";
    assert!(printed(&done).contains(notice), "{}", printed(&done));
}
