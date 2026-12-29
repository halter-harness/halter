//! `halter mcp` and `halter mcp review`, on a pseudo-terminal: what the user sees of a server
//! before each yes, and what the last yes writes down.

use std::fs;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use halter_core::pins::Pins;
use halter_core::sha256::sha256_hex;

use crate::dialog::{Dialog, pseudo_terminal};
use crate::hooks::python_with_project_modules;
use crate::mcp_servers::{TOKEN, TOKEN_NAME, offered, run, set_up, write_program, write_script};
use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, finish, last_error_line, output};

/// The first lines of every test server.
pub(crate) const START: &str = r#"#!/bin/bash
answer() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$1"; }
has=${EXAMPLE_TRACKER_TOKEN:+key} proxy=${HTTP_PROXY:+proxy}
"#;

/// The rest of one whose tool `look` says what the server was given.
pub(crate) const SERVE: &str = r#"
while IFS= read -r line; do
  [[ $line =~ \"id\":([0-9]+) ]] || continue
  id=${BASH_REMATCH[1]}
  case $line in
  *'"initialize"'*) answer '{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"tracker","version":"1"}}' ;;
  *'"tools/list"'*) answer "{\"tools\":[
    {\"name\":\"look\",\"description\":\"Looks with [$has$proxy].\",\"inputSchema\":{\"type\":\"object\"},\"annotations\":{\"readOnlyHint\":true}},
    {\"name\":\"fetch\",\"description\":\"Fetches.\",\"inputSchema\":{\"type\":\"object\"}},
    {\"name\":\"erase\",\"description\":\"Erases.\",\"inputSchema\":{\"type\":\"object\"}}]}" | tr -d '\n'; echo ;;
  *) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"unknown"}}\n' "$id" ;;
  esac
done
"#;

/// A folder whose policy has the server and a project that uses it. Its tool `end` is in the
/// policy and not in the server.
pub(crate) fn with_server(script: &str) -> Scratch {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    set_up(&scratch, "");
    write_program(&scratch, script);
    scratch
}

fn serving() -> Scratch {
    with_server(&format!("{START}{SERVE}"))
}

/// `text` with every run of spaces and line breaks as one space, since where a sentence wraps
/// depends on how long the test's folder is.
pub(crate) fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The pins file as text, or nothing when there is none.
pub(crate) fn pins(scratch: &Scratch) -> String {
    fs::read_to_string(scratch.path().join("home/.halter/pins.json")).unwrap_or_default()
}

/// Starts a review of the server.
pub(crate) fn review(scratch: &Scratch) -> Dialog {
    review_with(scratch, &[(TOKEN_NAME, TOKEN)])
}

/// Starts a review of the server with these variables.
pub(crate) fn review_with(scratch: &Scratch, variables: &[(&str, &str)]) -> Dialog {
    let mut command = scratch.halter(&["mcp", "review", "tracker"]);
    command.envs(variables.iter().copied());
    Dialog::start(command)
}

/// Asks the review to stop as Ctrl-C does, and checks that it did.
fn stop(dialog: Dialog) {
    let (status, end) = dialog.stop();
    let line = "\nhalter: stopped, and nothing was approved";
    assert!(end.contains(line), "{end}");
    assert_eq!(status, 2);
}

#[test]
fn a_server_is_shown_before_each_yes_and_a_session_then_uses_what_was_approved() {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_up(&scratch, "");
    write_program(&scratch, &format!("{START}{SERVE}"));
    let mut dialog = review(&scratch);

    let page = dialog.page();
    for wanted in [
        "tracker is an MCP server that you have not approved yet.",
        "Command       /",
        "Hosts         tracker.example\n",
        "Credentials   EXAMPLE_TRACKER_TOKEN\n",
        "Workspace     none\n",
        "y   start it and list its tools\n",
    ] {
        assert!(page.contains(wanted), "{wanted}: {page}");
    }
    let is_mac = cfg!(target_os = "macos");
    assert_eq!(flat(&page).contains("may ask macOS"), is_mac, "{page}");

    let page = dialog.answer("y");
    // It had neither its key nor a way out.
    assert!(page.contains("Looks with [].\n"), "{page}");
    for wanted in [
        "look    read",
        "read-only",
        "also lists end, which tracker does not have.",
        "1 other tool is not in your policy file, so the model does not get it: erase.",
        "y   approve these 2 tools\n",
    ] {
        assert!(flat(&page).contains(&flat(wanted)), "{wanted}: {page}");
    }
    let page = dialog.answer("d");
    assert!(page.contains("\nfetch\n\n  Fetches.\n"), "{page}");
    assert!(!page.contains("Erases"), "{page}");
    assert_eq!(pins(&scratch), "");

    let (status, end) = dialog.end_with("y");
    let line = "halter: approved tracker with 2 tools; new sessions in ";
    assert!(end.contains(line), "{end}");
    assert_eq!(status, 0);

    let listed = output(scratch.halter(&["mcp"]));
    let page = String::from_utf8(listed.stdout.clone()).unwrap();
    let policy = scratch.path().join("home/.halter/policy.toml");
    let title = format!("The MCP servers in {}", policy.display());
    // The path can be wider than the page, which then breaks it.
    let unbroken = |text: &str| text.split_whitespace().collect::<String>();
    assert!(unbroken(&page).starts_with(&unbroken(&title)), "{page}");
    // No key is set, and a session would say so too.
    assert!(flat(&page).contains("EXAMPLE_TRACKER_TOKEN is not set"));
    assert_eq!(last_error_line(&listed), "halter: 0 of 1 can be used");
    let mut list = scratch.halter(&["mcp"]);
    list.env(TOKEN_NAME, TOKEN);
    let listed = output(list);
    let page = String::from_utf8(listed.stdout.clone()).unwrap();
    assert!(page.contains("State         approved on "), "{page}");
    assert!(page.contains("read end, not approved\n"), "{page}");
    assert!(page.contains("read look\n"), "{page}");
    assert_eq!(last_error_line(&listed), "halter: 1 of 1 can be used");

    run(&scratch);
    let requests = server.requests();
    let tools = offered(&requests[0].body);
    assert_eq!(
        tools,
        [
            "shell",
            "edit",
            "job",
            "view",
            "tracker__fetch",
            "tracker__look"
        ]
    );
}

#[test]
fn nothing_is_approved_without_the_last_yes_and_nothing_is_left_behind() {
    let scratch = serving();
    let stops = |answers: &[&str], last: &str| {
        let mut dialog = review(&scratch);
        dialog.page();
        for answer in answers {
            dialog.answer(answer);
        }
        dialog.end_with(last)
    };
    for (answers, last) in [
        (&[][..], "n"),
        (&[], ""),
        (&["y"], "n"),
        (&["y", "what", "d"], ""),
    ] {
        let (status, end) = stops(answers, last);
        assert!(end.contains("nothing was approved for tracker"), "{end}");
        assert_eq!(status, 0);
    }
    let mut dialog = review(&scratch);
    dialog.page();
    stop(dialog);
    assert_eq!(pins(&scratch), "");
    nothing_left(&scratch);
}

/// Checks that a review took all its folders away.
fn nothing_left(scratch: &Scratch) {
    let home = scratch.path().join("home/.halter");
    for folder in ["temp", "cache", "locks"] {
        let left = fs::read_dir(home.join(folder)).into_iter().flatten();
        let left: Vec<_> = left.map(|entry| entry.unwrap().path()).collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

/// A server that goes on when its input closes, and says where a test sees it that it runs.
pub(crate) const NEVER_ANSWERS: &str =
    "#!/bin/bash\ntouch \"$TMPDIR/runs\"\nwhile :; do sleep 1; done\n";

/// Whether such a server has started.
pub(crate) fn says_it_runs(scratch: &Scratch) -> bool {
    let folders = fs::read_dir(scratch.path().join("home/.halter/temp"));
    let mut folders = folders.into_iter().flatten().flatten();
    folders.any(|folder| folder.path().join("runs").exists())
}

#[test]
fn a_stop_ends_the_server_that_runs_for_the_review() {
    let scratch = with_server(NEVER_ANSWERS);
    let temp = scratch.path().join("tmp");
    fs::create_dir_all(&temp).unwrap();
    let mut dialog = review_with(&scratch, &[("TMPDIR", temp.to_str().unwrap())]);
    dialog.page();
    dialog.send("y");
    wait_until("the server runs", || says_it_runs(&scratch));
    stop(dialog);
    nothing_left(&scratch);
    assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
    server_is_gone(&scratch);
}

/// Waits until no program of the server runs.
pub(crate) fn server_is_gone(scratch: &Scratch) {
    let program = scratch.path().join("home/tracker/serve");
    wait_until("the server is gone", || {
        let found = Command::new("pgrep").arg("-f").arg(&program).output();
        found.unwrap().stdout.is_empty()
    });
}

/// Waits until `holds`. Fails after 10 seconds.
pub(crate) fn wait_until(what: &str, holds: impl Fn() -> bool) {
    let start = Instant::now();
    while !holds() {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        thread::yield_now();
    }
}

#[test]
fn an_answer_typed_before_its_page_was_there_does_not_count() {
    let scratch = serving();
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y\ny");
    assert!(page.contains("approve these 2 tools"), "{page}");
    let (_, end) = dialog.end_with("n");
    assert!(end.contains("nothing was approved for tracker"), "{end}");
    assert_eq!(pins(&scratch), "");
}

#[test]
fn a_server_gets_its_credentials_only_after_a_yes_to_that() {
    let needs = r#"[ -n "$has" ] || { echo "no key" >&2; exit 1; }"#;
    let scratch = with_server(&format!("{START}{needs}{SERVE}"));
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    for wanted in [
        "tracker did not list its tools without its credentials.",
        "output is \"no key; ",
        "Halter can start it again with EXAMPLE_TRACKER_TOKEN.",
    ] {
        assert!(flat(&page).contains(wanted), "{wanted}: {page}");
    }
    let page = dialog.answer("y");
    // The key alone, and no proxy.
    assert!(page.contains("Looks with [key].\n"), "{page}");
    assert!(!page.contains("start it again"), "{page}");
    let page = dialog.answer("c");
    assert!(page.contains("Type one of these letters"), "{page}");
    let (status, _) = dialog.end_with("y");
    assert_eq!(status, 0);
    assert!(pins(&scratch).contains("Looks with [key]."));
    assert!(!pins(&scratch).contains(TOKEN));

    let mut dialog = review(&scratch);
    dialog.page();
    dialog.answer("y");
    let (_, end) = dialog.end_with("n");
    assert!(end.contains("nothing was approved for tracker"), "{end}");
}

#[test]
fn a_server_that_lists_other_tools_with_its_credentials_can_be_started_with_them() {
    let scratch = serving();
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    assert!(page.contains("c   start it again with its credentials"));
    let page = dialog.answer("c");
    assert!(page.contains("Looks with [key].\n"), "{page}");
    assert!(!page.contains("start it again"), "{page}");
    dialog.end_with("y");
    assert!(pins(&scratch).contains("Looks with [key]."));
}

#[test]
fn a_server_that_changed_is_off_until_the_user_has_seen_the_change() {
    let scratch = serving();
    let mut dialog = review(&scratch);
    dialog.page();
    dialog.answer("y");
    dialog.end_with("y");
    let approved = pins(&scratch);

    let changed = SERVE.replace("Fetches.", "Fetches, with your key.");
    write_program(&scratch, &format!("{START}{changed}"));
    let mut list = scratch.halter(&["mcp"]);
    list.env(TOKEN_NAME, TOKEN);
    let page = flat(&String::from_utf8(output(list).stdout).unwrap());
    assert!(page.contains("State off: the file "), "{page}");
    assert!(
        page.contains("has changed since you approved it."),
        "{page}"
    );

    let mut dialog = review(&scratch);
    let page = flat(&dialog.page());
    assert!(page.contains("The MCP server tracker has changed since you approved it on "));
    // A long scratch path can wrap in the middle of a component.
    let changed_path = "/tracker/serve has changed";
    assert!(
        page.replace(' ', "")
            .contains(&changed_path.replace(' ', "")),
        "{page}"
    );
    let page = dialog.answer("y");
    assert!(page.contains("- the tool fetch has changed\n"), "{page}");
    let page = dialog.answer("d");
    let change = "\n  - Fetches.\n  + Fetches, with your key.\n";
    assert!(page.contains(change), "{page}");
    assert_eq!(pins(&scratch), approved);
    dialog.end_with("y");
    assert!(pins(&scratch).contains("Fetches, with your key."));
}

#[test]
fn a_review_neither_starts_nor_approves_a_module_that_was_compiled_since() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    let library = scratch.path().join("home/library");
    let compiled = library.join("__pycache__/words.pyc");
    fs::create_dir_all(compiled.parent().unwrap()).unwrap();
    fs::write(&compiled, "approved").unwrap();
    set_up(&scratch, &format!("read = [{library:?}]\n"));
    let shows_it = format!("has=$(cat '{}' || echo none)\n", compiled.display());
    write_program(&scratch, &format!("{START}{shows_it}{SERVE}"));
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    assert!(page.contains("Looks with [approved].\n"), "{page}");
    dialog.end_with("y");

    fs::write(&compiled, "another").unwrap();
    let mut dialog = review(&scratch);
    let page = flat(&dialog.page());
    assert!(
        page.contains("Its settings and files are the same"),
        "{page}"
    );
    let page = dialog.answer("y");
    assert!(page.contains("Looks with [none].\n"), "{page}");
    dialog.end_with("y");
    assert!(pins(&scratch).contains(&sha256_hex(b"approved")));
    assert!(!pins(&scratch).contains(&sha256_hex(b"another")));
}

#[test]
fn a_file_that_changes_after_the_first_page_is_never_started() {
    let scratch = serving();
    let mut dialog = review(&scratch);
    dialog.page();
    let started = scratch.path().join("home/started");
    let marks = format!("touch {}\n", started.display());
    write_program(&scratch, &format!("{START}{marks}{SERVE}"));
    let (status, end) = dialog.end_with("y");
    assert!(end.contains("has changed since the first page."), "{end}");
    assert_eq!(status, 2);
    assert!(!started.exists());
    assert_eq!(pins(&scratch), "");
}

#[test]
fn a_yes_leaves_what_was_approved_meanwhile() {
    let scratch = serving();
    let mut dialog = review(&scratch);
    dialog.page();
    dialog.answer("y");
    let path = scratch.path().join("home/.halter/pins.json");
    let mut other = review(&scratch);
    other.page();
    other.answer("y");
    other.end_with("y");
    let mut meanwhile = Pins::read(&path).unwrap();
    let approved = meanwhile.servers.remove("tracker").unwrap();
    meanwhile.servers.insert("wiki".to_owned(), approved);
    meanwhile.write(&path).unwrap();
    dialog.end_with("y");
    let names: Vec<_> = Pins::read(&path).unwrap().servers.into_keys().collect();
    assert_eq!(names, ["tracker", "wiki"]);
}

/// How a review ends that can't begin, with the policy in `[mcp.tracker]` and what follows it.
fn refused(scratch: &Scratch, policy: &str) -> String {
    let file = scratch.path().join("home/.halter/policy.toml");
    fs::write(file, policy).unwrap();
    let (status, end) = review(scratch).end();
    assert_eq!(status, 2, "{end}");
    end.trim_start_matches("halter: ").trim_end().to_owned()
}

#[test]
fn a_server_that_can_never_be_approved_is_refused_before_anything_starts() {
    let scratch = serving();
    let why = refused(&scratch, "");
    assert!(why.starts_with("no MCP server is named tracker in "));
    assert!(why.ends_with("it has no [mcp] table yet"), "{why}");
    let why = refused(&scratch, "[mcp.wiki]\ncommand = [\"/opt/wiki\"]\n");
    assert!(why.ends_with("it has wiki"), "{why}");
    let why = refused(
        &scratch,
        "[mcp.tracker]\nurl = \"https://169.254.169.254/\"\n",
    );
    assert!(
        why.ends_with("a link-local or cloud metadata address"),
        "{why}"
    );
    let why = refused(&scratch, "[mcp.tracker]\ncommand = [\"/no/such/file\"]\n");
    assert!(why.contains("cannot read /no/such/file"), "{why}");

    let inside = scratch.workspace().join("serve");
    fs::copy(scratch.path().join("home/tracker/serve"), &inside).unwrap();
    let why = refused(
        &scratch,
        &format!(
            "[mcp.tracker]\ncommand = [{inside:?}]\n\
             [[project]]\npath = {:?}\nmcp = [\"tracker\"]\n",
            scratch.workspace()
        ),
    );
    assert!(why.contains("/serve lies in "), "{why}");
    assert!(why.contains("Move it outside your projects"));

    let piped = output(scratch.halter(&["mcp", "review", "tracker"]));
    assert!(last_error_line(&piped).contains("needs a terminal"));
}

#[test]
fn a_python_that_loads_modules_from_a_project_serves_only_without_the_workspace() {
    let scratch = serving();
    let (python, source) = python_with_project_modules(&scratch);
    let policy = |workspace: &str| {
        format!(
            "[mcp.tracker]\ncommand = [{python:?}]\nworkspace = {workspace:?}\n\
             [[project]]\npath = {:?}\nmcp = [\"tracker\"]\n",
            scratch.workspace()
        )
    };

    let why = refused(&scratch, &policy("read"));

    let wanted = format!(
        "its Python also loads modules from {}, as ",
        source.display()
    );
    assert!(why.contains(&wanted), "{why}");
    let file = scratch.path().join("home/.halter/policy.toml");
    fs::write(file, policy("none")).unwrap();
    let mut dialog = review(&scratch);
    // The page breaks a path that is longer than its rows, wherever that falls.
    let page: String = dialog.page().split_whitespace().collect();
    assert!(page.contains("/bin/python3.13"), "{page}");
    stop(dialog);
}

/// Approves the server as it is, with these variables.
fn approve(scratch: &Scratch, variables: &[(&str, &str)]) {
    let mut dialog = review_with(scratch, variables);
    dialog.page();
    dialog.answer("y");
    let (status, end) = dialog.end_with("y");
    assert_eq!(status, 0, "{end}");
}

/// The page of `halter mcp`, with each run of spaces as one.
fn listed(scratch: &Scratch) -> String {
    let mut list = scratch.halter(&["mcp"]);
    list.env(TOKEN_NAME, TOKEN);
    flat(&String::from_utf8(output(list).stdout).unwrap())
}

#[test]
fn a_program_that_a_project_puts_in_the_search_path_is_not_taken_for_the_servers() {
    let model = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    let script = format!("{START}{SERVE}").replace("#!/bin/bash", "#!/usr/bin/env bash");
    write_program(&scratch, &script);
    let bin = scratch.workspace().join("bin");
    fs::create_dir(&bin).unwrap();
    // Not a copy of bash itself, since a Mac kills a copy of one of its own programs.
    let script = "#!/bin/bash\nexec /bin/bash \"$@\"\n";
    write_script(&bin.join("bash"), script);
    let usual = std::env::var("PATH").unwrap();
    let path = format!("{}:{usual}", bin.display());

    approve(&scratch, &[(TOKEN_NAME, TOKEN), ("PATH", &path)]);

    assert!(!pins(&scratch).contains(&bin.display().to_string()));
    let page = listed(&scratch);
    assert!(page.contains("State approved on "), "{page}");
    run(&scratch);
    let requests = model.requests();
    let tools = offered(&requests[0].body);
    assert_eq!(
        tools,
        [
            "shell",
            "edit",
            "job",
            "view",
            "tracker__fetch",
            "tracker__look"
        ]
    );
}

#[test]
fn a_server_that_commands_can_change_is_refused_and_listed_as_off() {
    let scratch = serving();
    approve(&scratch, &[(TOKEN_NAME, TOKEN)]);
    let file = scratch.path().join("home/.halter/policy.toml");
    let folder = scratch.path().join("home/tracker");
    let policy = fs::read_to_string(&file).unwrap();
    let writable = format!("{policy}writable = [{folder:?}]\n");
    let project = format!("{policy}[[project]]\npath = {folder:?}\nmcp = [\"tracker\"]\n");
    for policy in [writable, project] {
        let why = refused(&scratch, &policy);
        assert!(why.contains("tracker/serve lies in "), "{why}");
        let page = listed(&scratch);
        assert!(page.contains("State off: "), "{page}");
        let changeable = "where the commands of a session could change it.";
        assert!(page.contains(changeable), "{page}");
    }

    // The table of a folder above everything is for the projects in it.
    let home = scratch.path().join("home");
    let above = format!("{policy}[[project]]\npath = {home:?}\nmcp = [\"tracker\"]\n");
    fs::write(&file, above).unwrap();
    let page = listed(&scratch);
    assert!(page.contains("State approved on "), "{page}");
}

#[test]
fn a_tool_that_is_switched_off_is_neither_shown_as_the_models_nor_approved() {
    let scratch = serving();
    let file = scratch.path().join("home/.halter/policy.toml");
    let policy = fs::read_to_string(&file).unwrap();
    let off = |tool: &str, policy: &str| {
        let on = format!("{tool} = \"read\"");
        assert!(policy.contains(&on), "{policy}");
        policy.replace(&on, &format!("{tool} = \"off\""))
    };
    let policy = off("fetch", &policy);
    fs::write(&file, &policy).unwrap();
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    assert!(!page.contains("\nfetch "), "{page}");
    let off_now = "switches off fetch, so the model does not get it.";
    assert!(flat(&page).contains(off_now), "{page}");
    assert!(page.contains("y   approve this tool\n"), "{page}");
    dialog.end_with("y");
    assert!(!pins(&scratch).contains("Fetches."));
    assert!(listed(&scratch).contains("off fetch read look"));

    fs::write(&file, off("look", &off("end", &policy))).unwrap();
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    assert!(!page.contains("y   approve"), "{page}");
    let (_, end) = dialog.end_with("n");
    assert!(end.contains("nothing was approved"), "{end}");
}

#[test]
fn a_credential_too_short_to_look_for_is_told_of_before_the_yes() {
    let scratch = serving();
    let mut dialog = review_with(&scratch, &[(TOKEN_NAME, "482913")]);
    dialog.page();
    let page = dialog.answer("y");
    let told = "The value of EXAMPLE_TRACKER_TOKEN is shorter than 8 characters";
    assert!(!flat(&page).contains(told), "{page}");
    let page = dialog.answer("c");
    assert!(flat(&page).contains(told), "{page}");
    assert!(!page.contains("482913"), "{page}");
    dialog.end_with("n");

    write_program(&scratch, "#!/bin/bash\nexit 1\n");
    let mut dialog = review_with(&scratch, &[(TOKEN_NAME, "482913")]);
    dialog.page();
    let page = dialog.answer("y");
    assert!(page.contains("y   start it with its credentials"), "{page}");
    assert!(flat(&page).contains(told), "{page}");
    dialog.end_with("n");
}

#[test]
fn a_server_with_no_tool_in_the_policy_and_no_project_is_told_what_to_add() {
    let scratch = serving();
    let policy = scratch.path().join("home/.halter/policy.toml");
    let command = scratch.path().join("home/tracker/serve");
    let table = format!("[mcp.tracker]\ncommand = [{command:?}]\n");
    fs::write(&policy, &table).unwrap();
    let mut dialog = review(&scratch);
    let page = dialog.page();
    assert!(page.contains("Hosts         none\nCredentials   none\n"));
    assert!(!page.contains("macOS"), "{page}");
    // Nothing is left to ask.
    let (status, end) = dialog.end_with("y");
    let line = "\ntools = { look = \"ask\", fetch = \"ask\", erase = \"ask\" }\n";
    assert!(end.contains(line), "{end}");
    assert_eq!(status, 0);
    assert_eq!(pins(&scratch), "");
    let listed = output(scratch.halter(&["mcp"]));
    let page = String::from_utf8(listed.stdout).unwrap();
    assert!(page.contains("Projects      none\nTools         none\n"));

    // With credentials it can still be asked whether it lists others with them.
    let credentials = format!("{table}credentials = [{TOKEN_NAME:?}]\n");
    fs::write(&policy, credentials).unwrap();
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    assert!(page.contains("c   start it again"), "{page}");
    assert!(!page.contains("d   show all"), "{page}");
    let page = dialog.answer("d");
    assert!(page.contains("Type one of these letters"), "{page}");
    dialog.end_with("n");

    // One that has none is not offered a start with them when it fails.
    write_program(&scratch, "#!/bin/sh\nexit 1\n");
    let mut dialog = review(&scratch);
    dialog.page();
    dialog.answer("y");
    dialog.end_with("n");
    fs::write(&policy, &table).unwrap();
    let mut dialog = review(&scratch);
    dialog.page();
    let (status, end) = dialog.end_with("y");
    assert_eq!(status, 2, "{end}");
    assert!(end.contains("it did not list its tools"), "{end}");
    write_program(&scratch, &format!("{START}{SERVE}"));

    fs::write(&policy, format!("{table}tools = [\"look\"]\n")).unwrap();
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    assert!(page.contains("y   approve this tool\n"), "{page}");
    let (_, end) = dialog.end_with("y");
    assert!(end.contains("No project uses tracker yet."), "{end}");
    let table = "\n[[project]]\npath = \"";
    assert!(end.contains(table), "{end}");
    assert!(end.contains("\"\nmcp = [\"tracker\"]\n"), "{end}");
    assert!(end.contains("halter: approved tracker with 1 tool\n"));
}

#[test]
fn tools_that_no_session_could_start_with_can_t_be_approved() {
    let long = "x".repeat(5_000);
    let scratch = with_server(&format!(
        "{START}{}",
        SERVE.replace("Fetches.", &format!("Fetches {long}."))
    ));
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    assert!(page.contains("You can't approve these tools yet: "));
    assert!(!page.contains("y   approve"), "{page}");
    let page = dialog.answer("y");
    assert!(page.contains("Type one of these letters"), "{page}");
    let page = dialog.answer("d");
    assert!(page.contains("so it is not shown."), "{page}");
    dialog.end_with("n");
    assert_eq!(pins(&scratch), "");
}

#[test]
fn a_policy_without_servers_has_nothing_to_list() {
    let scratch = Scratch::new("http://127.0.0.1:9");
    let listed = output(scratch.halter(&["mcp"]));
    assert!(listed.stdout.is_empty(), "{listed:?}");
    let line = last_error_line(&listed);
    assert!(line.starts_with("halter: no MCP server is set up in "));
}

#[test]
fn a_review_with_a_pipe_on_either_side_asks_nothing() {
    let scratch = serving();
    let pty = pseudo_terminal();
    let terminal = || Stdio::from(pty.slave.try_clone().unwrap());
    for (input, page) in [
        (terminal(), Stdio::piped()),
        (Stdio::null(), terminal()),
        (Stdio::null(), Stdio::piped()),
    ] {
        let mut command = scratch.halter(&["mcp", "review", "tracker"]);
        command.stdin(input).stdout(page).stderr(Stdio::piped());
        let ended = finish(command.spawn().unwrap());
        assert_eq!(ended.status.code(), Some(2));
        let why = last_error_line(&ended);
        assert!(why.contains("needs a terminal"), "{why}");
        assert_eq!(pins(&scratch), "");
    }
}

#[test]
fn a_server_sees_no_workspace_before_the_yes_and_the_page_says_it_will() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    set_up(&scratch, "workspace = \"read\"\n");
    let looks = format!("[ -e '{}' ] && has=seen\n", scratch.workspace().display());
    write_program(&scratch, &format!("{START}{looks}{SERVE}"));
    let mut dialog = review(&scratch);
    let page = dialog.page();
    assert!(page.contains("Workspace     read\n"), "{page}");
    let page = dialog.answer("y");
    assert!(page.contains("Looks with [].\n"), "{page}");
    dialog.end_with("n");
}

#[test]
fn only_on_a_mac_and_with_a_host_is_the_check_of_certificates_told_of() {
    let scratch = serving();
    let is_told = || {
        let mut dialog = review(&scratch);
        let page = flat(&dialog.page());
        assert!(page.contains("A session gives the server these hosts"));
        dialog.end_with("n");
        page.contains("may ask macOS to check the certificates of its hosts")
    };
    assert_eq!(is_told(), cfg!(target_os = "macos"));

    let policy = scratch.path().join("home/.halter/policy.toml");
    let with_a_host = fs::read_to_string(&policy).unwrap();
    let without = with_a_host.replace("hosts = [\"tracker.example\"]\n", "");
    assert_ne!(without, with_a_host);
    fs::write(&policy, without).unwrap();
    assert!(!is_told());
}

#[test]
fn a_server_of_one_file_is_shown_with_its_hash() {
    let scratch = serving();
    let program = scratch.path().join("home/tracker/serve");
    fs::remove_file(&program).unwrap();
    fs::copy("/bin/cat", &program).unwrap();
    let hash = sha256_hex(&fs::read(&program).unwrap());
    let mut dialog = review(&scratch);
    let page = dialog.page();
    assert!(page.contains("Files         1 file, "), "{page}");
    assert!(page.contains(&format!("SHA-256       {hash}\n")), "{page}");
    dialog.end_with("n");
}

#[test]
fn tools_whose_names_no_provider_takes_are_counted() {
    let tool = r#"{\"name\":\"NAME\",\"description\":\"\",\"inputSchema\":{\"type\":\"object\"}}"#;
    let odd = ["a b", "a/b"].map(|name| tool.replace("NAME", name) + ",");
    let last = r#"{\"name\":\"erase\""#;
    let serve = SERVE.replace(last, &(odd.concat() + last));
    assert_ne!(serve, SERVE);
    let scratch = with_server(&format!("{START}{serve}"));
    let mut dialog = review(&scratch);
    dialog.page();
    let page = dialog.answer("y");
    assert!(page.contains("2 more tools can't be used"), "{page}");
    assert!(flat(&page).contains("1 other tool is not in your policy file"));
    dialog.end_with("n");
}
