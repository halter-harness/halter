//! Tests of the folder where commands write the files of pages.

use std::fs;
use std::io::{self, ErrorKind, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::model_change::{OTHER_KEY, keep_the_conversation, save_another_model, start};
use crate::model_server::{ModelServer, text, tool_call};
use crate::named_files::desktop;
use crate::scratch::{Scratch, last_error_line, output};
use crate::screen::{Last, OnTerminal, PROMPT_END_MARK, wait_for_the_prompts_end};

/// The project's folder for pages, when Halter made one.
fn project(scratch: &Scratch) -> Option<PathBuf> {
    let pages = scratch.path().join("home/.halter/pages");
    let mut projects = fs::read_dir(pages).ok()?;
    let project = projects.next()?.unwrap().path();
    assert!(projects.next().is_none());
    Some(project)
}

/// What the call before `request` of `server` gave the model.
fn result(server: &ModelServer, request: usize) -> String {
    let requests = server.requests();
    let messages = requests[request].body["messages"].as_array().unwrap();
    let content = messages.last().unwrap()["content"].as_str();
    content.unwrap().to_owned()
}

#[test]
fn a_session_at_the_terminal_writes_pages_that_the_next_one_can_change() {
    let write = "echo one > \"$HALTER_PAGES/report.md\"; echo \"[$HALTER_PAGES]\"; \
                 ls \"$HALTER_PAGES/../kept\"; echo x > \"$HALTER_PAGES/../planted\"";
    let again = "echo two >> \"$HALTER_PAGES/report.md\"; cat \"$HALTER_PAGES/report.md\"";
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": write})),
        text("Done."),
        tool_call("call_2", "shell", &json!({"command": again})),
        text("Done again."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let args = ["--sandbox", "os", "--no-checkpoints", "--profile"];
    let args: Vec<&str> = args.into_iter().chain(profile.to_str()).collect();
    let mut halter = OnTerminal::start_with_env(&scratch, &args, &[]);
    halter.written.wait_for("Type what you want done");
    // As when an earlier session showed a page.
    let project = project(&scratch).expect("the session has a folder for pages");
    fs::create_dir(project.join("kept")).unwrap();
    fs::write(project.join("kept/secret"), "").unwrap();
    halter.press("write a report\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let files = project.join("files");
    let first = result(&server, 1);
    assert!(first.contains(&format!("[{}]", files.display())), "{first}");
    // The rest of the folder stays Halter's own.
    assert!(!first.contains("secret"), "{first}");
    assert!(!project.join("planted").exists());
    assert_eq!(
        fs::read_to_string(files.join("report.md")).unwrap(),
        "one\n"
    );

    let resumed = output(scratch.resume(&["Add to it."]));
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "{}",
        last_error_line(&resumed)
    );
    let second = result(&server, 3);
    assert!(second.contains("one\ntwo\n"), "{second}");
    // The model of a session keeps the tools it was told of.
    let tools = |request: usize| server.requests()[request].body["tools"].clone();
    assert!(tools(0).to_string().contains("\"show\""), "{}", tools(0));
    assert_eq!(tools(2), tools(0));
}

/// The port and the path that the file at `place` sends a browser to.
fn address_in(place: &Path) -> (u16, String) {
    let html = fs::read_to_string(place).expect("the browser can read it");
    let (_, address) = html
        .split_once("url=http://127.0.0.1:")
        .expect("an address");
    let (address, _) = address.split_once('"').expect("it ends");
    let (port, path) = address.split_once('/').expect("it has a path");
    (port.parse().expect("a number"), format!("/{path}"))
}

/// What the server on `port` sends a browser that goes to `path` with `cookie`.
fn visit(port: u16, path: &str, cookie: &str) -> io::Result<String> {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Dest: document\r\n\
         Cookie: {cookie}\r\nConnection: close\r\n\r\n"
    )?;
    io::read_to_string(stream)
}

/// A page that a browser has open.
struct OpenPage {
    port: u16,
    path: String,
    cookie: String,
    secret: String,
}

impl OpenPage {
    /// What the browser gets there.
    fn read(&self) -> io::Result<String> {
        visit(self.port, &self.path, &self.cookie)
    }
}

/// The page that a browser gets to by the file at `place`.
fn followed(place: &Path) -> OpenPage {
    let (port, way_in) = address_in(place);
    let welcome = visit(port, &way_in, "").expect("the server is there");
    let between = |start: &str, end: &str| {
        let (_, rest) = welcome.split_once(start).expect("it is let in");
        rest.split_once(end).expect("it ends").0.to_owned()
    };
    OpenPage {
        port,
        path: format!("/page/{}", between("/page/", "\"")),
        cookie: between("set-cookie: ", ";"),
        secret: between("data-secret=\"", "\""),
    }
}

/// What the server answers when `page` sends it `comments`.
fn send_comments(page: &OpenPage, comments: &str) -> io::Result<String> {
    let OpenPage {
        port,
        path,
        cookie,
        secret,
    } = page;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, *port))?;
    write!(
        stream,
        "POST {path}/comments HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {cookie}\r\n\
         Origin: http://127.0.0.1:{port}\r\nSec-Fetch-Dest: empty\r\nX-Halter: {secret}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n\
         {comments}",
        comments.len()
    )?;
    io::read_to_string(stream)
}

/// Halter at the terminal of a user with a desktop. A file it opens is named in the given file.
fn on_a_desktop(scratch: &Scratch, more_env: &[(&str, &str)]) -> (OnTerminal, PathBuf) {
    on_a_desktop_with(scratch, &[], more_env)
}

/// The same, started with `flags` too.
fn on_a_desktop_with(
    scratch: &Scratch,
    flags: &[&str],
    more_env: &[(&str, &str)],
) -> (OnTerminal, PathBuf) {
    let (programs, opened) = desktop(scratch);
    let path = std::env::var("PATH").unwrap_or_default();
    let path = format!("{}:{path}", programs.display());
    let desktop = [
        ("PATH", path.as_str()),
        ("SSH_CONNECTION", ""),
        ("DISPLAY", ":0"),
    ];
    let env = [&desktop, more_env].concat();
    let flags = [&["--sandbox", "os", "--no-checkpoints"], flags].concat();
    let halter = start(scratch, &flags, &env);
    (halter, opened)
}

/// Waits until Halter opens a file in the browser, which comes to the page. Returns where the file is
/// too.
fn browser_comes(halter: &mut OnTerminal, opened: &Path) -> (PathBuf, OpenPage) {
    halter
        .written
        .wait_until("the file for the browser", || opened.exists());
    let place = PathBuf::from(fs::read_to_string(opened).unwrap());
    fs::remove_file(opened).unwrap();
    // Only the user can read it.
    let mode = fs::metadata(&place).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let page = followed(&place);
    assert!(!place.exists());
    (place, page)
}

#[test]
fn a_document_opens_in_the_browser_and_again_on_a_key() {
    let write = "printf '# Three agents\\n\\nWords\\n' > \"$HALTER_PAGES/report.md\"";
    let show = json!({"path": "$HALTER_PAGES/report.md"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": write})),
        tool_call("call_2", "show", &show),
        text("It is there."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let (mut halter, opened) = on_a_desktop(&scratch, &[]);
    halter.press("write a report\r");
    let (place, page) = browser_comes(&mut halter, &opened);
    halter.written.wait_for_a_row("Opened in your browser.");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let shown = page.read().unwrap();
    assert!(shown.contains("<title>Three agents</title>"), "{shown}");
    assert!(shown.contains("<p>Words</p>"), "{shown}");
    let stranger = visit(page.port, &page.path, "").unwrap();
    assert!(stranger.starts_with("HTTP/1.1 404"), "{stranger}");

    halter.press("\u{13}");
    let (again, _) = browser_comes(&mut halter, &opened);
    assert_eq!(again, place);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let closed = page.read().unwrap_err();
    assert_eq!(closed.kind(), ErrorKind::ConnectionRefused);
    let told = result(&server, 2);
    let start = "Three agents: document, version 1. It is open in the user's browser.";
    assert_eq!(told, start);
}

#[test]
fn in_bypass_a_document_waits_for_the_users_key_whatever_they_chose() {
    let write = "printf '# Three agents\\n' > \"$HALTER_PAGES/report.md\"";
    let show = json!({"path": "$HALTER_PAGES/report.md"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": write})),
        tool_call("call_2", "show", &show),
        text("It is there."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let (mut halter, opened) = on_a_desktop_with(&scratch, &["--mode", "bypass"], &[]);
    halter.press("/open-pages on\r");
    halter.press("write a report\r");
    halter.written.wait_for("It is there.");
    wait_for_the_prompts_end(&mut halter, &scratch);
    assert!(!opened.exists());
    assert!(result(&server, 2).contains("The user opens it with ctrl+s."));

    halter.press("\u{13}");
    browser_comes(&mut halter, &opened);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn an_open_page_goes_on_when_the_session_opens_again_on_another_model() {
    let write = "printf '# Three agents\\n\\nWords\\n' > \"$HALTER_PAGES/report.md\"";
    let show = json!({"path": "$HALTER_PAGES/report.md"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": write})),
        tool_call("call_2", "show", &show),
        text("It is there."),
        tool_call("call_3", "show", &show),
        text("It is there again."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let (mut halter, opened) = on_a_desktop(&scratch, &[OTHER_KEY]);
    halter.press("write a report\r");
    let (_, page) = browser_comes(&mut halter, &opened);
    wait_for_the_prompts_end(&mut halter, &scratch);

    save_another_model(&scratch, true);
    halter.press("/model example-model-2\r");
    keep_the_conversation(&mut halter, "example-model-1", "example-model-2");
    halter.press("once more\r");
    halter.written.wait_for("It is there again.");
    let shown = page.read().unwrap();
    assert!(shown.contains("data-version=\"2\""), "{shown}");
    assert!(!opened.exists(), "it opened a second tab");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn comments_on_a_page_are_the_next_prompt() {
    let write = "printf '# Three agents\\n\\nThe gap grew.\\n' > \"$HALTER_PAGES/report.md\"";
    let show = json!({"path": "$HALTER_PAGES/report.md"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": write})),
        tool_call("call_2", "show", &show),
        text("It is there."),
        text("I read them."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let (mut halter, opened) = on_a_desktop(&scratch, &[]);
    halter.press("write a report\r");
    let (_, page) = browser_comes(&mut halter, &opened);
    halter.written.wait_for("It is there.");
    wait_for_the_prompts_end(&mut halter, &scratch);

    halter.press("half a thought");
    let comments = r#"{"version":1,"comments":[
        {"quote":"The gap grew.","words":"Say when."},{"quote":null,"words":"Shorter."}]}"#;
    let shown_so_far = halter.written.seen.len();
    let answer = send_comments(&page, comments).unwrap();
    assert!(answer.starts_with("HTTP/1.1 204"), "{answer}");
    halter.written.wait_for("I read them.");
    halter.written.wait_until("the second prompt's end", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    halter.written.wait_for_after(PROMPT_END_MARK, shown_so_far);

    let messages = server.requests()[3].body["messages"].clone();
    let last = messages.as_array().unwrap().last().unwrap().clone();
    let prompt = "[1] Say when.\n\n[2] Shorter.\n\n<commented_page version=\"1\">\n\
                  \"Three agents\"\n[1] is on \"The gap grew.\"\n[2] is on the whole page\n\
                  </commented_page>";
    assert_eq!(last, json!({"role": "user", "content": prompt}));
    // What the user was typing is still in the box, so the first key empties it.
    let (ended, written) = halter.end_with(Last::Keys("\u{3}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn the_user_edits_saves_and_deletes_a_page_from_the_list() {
    let write = "printf '# Three agents\\n\\nWords\\n' > \"$HALTER_PAGES/report.md\"";
    let show = json!({"path": "$HALTER_PAGES/report.md"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": write})),
        tool_call("call_2", "show", &show),
        text("It is there."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let editor = "sh -c 'echo Mine >> \"$1\"' editor";
    let (mut halter, opened) = on_a_desktop(&scratch, &[("VISUAL", editor)]);
    halter.press("/open-pages off\r");
    halter.press("write a report\r");
    halter.written.wait_for("It is there.");
    wait_for_the_prompts_end(&mut halter, &scratch);
    // The setting holds from the moment that it is changed.
    assert!(!opened.exists());

    halter.press("/pages\r");
    halter
        .written
        .wait_for_a_row("save a copy where you want it");
    halter.press("e");
    halter
        .written
        .wait_for_a_row("The page is at version 2 now.");
    let project = project(&scratch).unwrap();
    let source = project.join("files/report.md");
    assert_eq!(
        fs::read_to_string(&source).unwrap(),
        "# Three agents\n\nWords\nMine\n"
    );

    halter.press("s");
    halter.written.wait_for_a_row("save the Markdown instead");
    halter.press("\r");
    halter.written.wait_for_a_row("The copy is at ");
    let copy = scratch.path().join("home/report.html");
    let copy = fs::read_to_string(copy).unwrap();
    assert!(copy.contains("Mine"), "{copy}");

    // A file that is gone begins as the newest version that Halter kept.
    fs::remove_file(&source).unwrap();
    halter.press("e");
    halter
        .written
        .wait_for_a_row("The page is at version 3 now.");
    assert_eq!(
        fs::read_to_string(&source).unwrap(),
        "# Three agents\n\nWords\nMine\nMine\n"
    );

    halter.press("dy");
    halter.written.wait_for_a_row("The page is deleted.");
    assert_eq!(fs::read_dir(project.join("kept")).unwrap().count(), 0);
    assert!(source.exists());
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_run_with_nobody_there_has_no_folder_for_pages() {
    let command = "echo \"[$HALTER_PAGES]\"";
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": command})),
        text("Done."),
        tool_call("call_2", "shell", &json!({"command": command})),
        text("Done again."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    let resumed = output(scratch.resume(&["Again."]));
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "{}",
        last_error_line(&resumed)
    );
    for request in [1, 3] {
        let result = result(&server, request);
        assert!(result.contains("[]"), "{result}");
        // Nor the tool that shows them.
        let tools = server.requests()[request].body["tools"].to_string();
        assert!(!tools.contains("\"show\""), "{tools}");
    }
    assert_eq!(project(&scratch), None);
}
