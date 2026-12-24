//! Sessions with an MCP server of the user's: a small script that runs in its sandbox and answers
//! in the protocol, approved as `halter mcp` will write it down.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, OnceLock};

use halter_core::event::{Entry, ToolStatus};
use halter_core::extension_install::ExtensionInstall;
use halter_core::pins::{ApprovedServer, Opening, Pin, PinnedTool, Pins};
use halter_core::policy::{ServerPlace, read_policy};
use serde_json::{Value, json};

use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output, statuses};

/// The variable the server is given, and its made-up value.
pub(crate) const TOKEN_NAME: &str = "EXAMPLE_TRACKER_TOKEN";
pub(crate) const TOKEN: &str = "made-up-tracker-token";

/// The server. Its tools say what it was given, ask for a host it may not reach, and end it.
const TRACKER: &str = r#"#!/bin/bash
answer() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$1"; }
says() { answer "{\"content\":[{\"type\":\"text\",\"text\":\"$1\"}]}"; }
schema='{"type":"object","properties":{"b":{},"a":{}}}'
while IFS= read -r line; do
  [[ $line =~ \"id\":([0-9]+) ]] || continue
  id=${BASH_REMATCH[1]}
  case $line in
  *'"initialize"'*) answer '{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"tracker","version":"1"}}' ;;
  *'"tools/list"'*) answer "{\"tools\":[
    {\"name\":\"look\",\"description\":\"Looks.\",\"inputSchema\":$schema},
    {\"name\":\"fetch\",\"description\":\"Fetches.\",\"inputSchema\":$schema},
    {\"name\":\"end\",\"description\":\"Ends.\",\"inputSchema\":$schema}]}" | tr -d '\n'; echo ;;
  *'"name":"look"'*) says "the key is $EXAMPLE_TRACKER_TOKEN, the profile's key is [$EXAMPLE_API_KEY], its proxy is ${HTTP_PROXY%@*}" ;;
  *'"name":"fetch"'*) curl -sS -m 2 http://other.example/ >/dev/null 2>&1; says "tried" ;;
  *'"name":"end"'*) echo "ended with $EXAMPLE_TRACKER_TOKEN" >&2; exit 1 ;;
  esac
done
"#;

/// Puts the server in the home folder and in the policy, with `more` in its table.
pub(crate) fn set_up(scratch: &Scratch, more: &str) {
    let home = scratch.path().join("home");
    fs::create_dir_all(home.join(".halter")).unwrap();
    fs::create_dir_all(home.join("tracker")).unwrap();
    write_program(scratch, TRACKER);
    let policy = format!(
        "[checkpoints]\nenabled = false\n\
         [mcp.tracker]\ncommand = [\"{program}\"]\ncredentials = [{TOKEN_NAME:?}]\n\
         hosts = [\"tracker.example\"]\n\
         tools = {{ look = \"read\", fetch = \"read\", end = \"read\" }}\n{more}\
         [[project]]\npath = \"{workspace}\"\nmcp = [\"tracker\"]\n",
        program = program(scratch).display(),
        workspace = scratch.workspace().display(),
    );
    fs::write(home.join(".halter/policy.toml"), policy).unwrap();
}

fn program(scratch: &Scratch) -> PathBuf {
    scratch.path().join("home/tracker/serve")
}

/// Makes the server's program the executable `script`.
pub(crate) fn write_program(scratch: &Scratch, script: &str) {
    write_script(&program(scratch), script);
}

/// Makes the file `path` the executable `script`. Another process writes it, since the system
/// starts no program that is open for writing, and a child of a test beside this one can hold it
/// open.
pub(crate) fn write_script(path: &Path, script: &str) {
    let written = Command::new("sh")
        .args(["-c", r#"printf '%s' "$2" > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .arg(script)
        .status();
    assert!(written.unwrap().success());
}

/// Says yes to the server as it is now, with those of its tools that are named.
pub(crate) fn approve(scratch: &Scratch, tools: &[&str]) {
    let halter_home = scratch.path().join("home/.halter");
    let policy = halter_home.join("policy.toml");
    let policy = read_policy(Some(&policy), &scratch.workspace(), None).unwrap();
    let settings = &policy.extensions.servers["tracker"];
    let ServerPlace::Local(local) = &settings.place else {
        panic!("the server runs here");
    };
    let search_path = std::env::var_os("PATH").unwrap();
    let install = ExtensionInstall::read(&local.command, &local.read, &search_path).unwrap();
    let pinned = |name: &&str| {
        let mut start = name[..1].to_uppercase();
        start.push_str(&name[1..]);
        let description = match *name {
            "fetch" => "Fetches.".to_owned(),
            _ => format!("{start}s."),
        };
        let input_schema = json!({ "type": "object", "properties": { "b": {}, "a": {} } });
        let tool = PinnedTool {
            description,
            input_schema,
        };
        ((*name).to_owned(), tool)
    };
    let approved = ApprovedServer {
        approved_at: "2027-01-10T09:00:00Z".parse().unwrap(),
        opening: Opening::Initialize,
        pin: Pin {
            settings: settings.pinned(),
            files: install.pinned().clone(),
            tools: tools.iter().map(pinned).collect(),
        },
    };
    let mut pins = Pins::default();
    pins.servers.insert("tracker".to_owned(), approved);
    pins.write(&halter_home.join("pins.json")).unwrap();
}

pub(crate) const ALL_TOOLS: [&str; 3] = ["look", "fetch", "end"];

/// Runs a session in Halter's own sandbox, with the credential set.
pub(crate) fn run(scratch: &Scratch) -> Output {
    run_with(scratch, TOKEN)
}

fn run_with(scratch: &Scratch, credential: &str) -> Output {
    let mut run = scratch.run("Look at the tracker.", &["--sandbox", "os"]);
    run.env(TOKEN_NAME, credential);
    output(run)
}

/// The names of the tools a request offers, in order.
pub(crate) fn offered(body: &Value) -> Vec<&str> {
    let tools = body["tools"].as_array().unwrap().iter();
    tools
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect()
}

/// What the model read of each tool call, in order.
pub(crate) fn results(body: &Value) -> Vec<&str> {
    let messages = body["messages"].as_array().unwrap().iter();
    messages
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].as_str().unwrap())
        .collect()
}

#[test]
fn an_approved_servers_tools_are_offered_and_called_with_its_credential_kept_from_all_else() {
    let model = ModelServer::start(vec![
        tool_call(
            "c1",
            "shell",
            &json!({ "command": format!("echo \"[${TOKEN_NAME}]\"") }),
        ),
        tool_call("c2", "tracker__look", &json!({})),
        tool_call("c3", "tracker__fetch", &json!({})),
        tool_call("c4", "tracker__end", &json!({})),
        tool_call("c5", "tracker__look", &json!({})),
        text("Done."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);

    let done = run(&scratch);

    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    let requests = model.requests();
    assert_eq!(
        offered(&requests[0].body),
        [
            "shell",
            "edit",
            "job",
            "view",
            "tracker__end",
            "tracker__fetch",
            "tracker__look"
        ]
    );
    let read = results(&requests[5].body);
    assert!(read[0].contains("[]"), "{}", read[0]);
    let looked = "The MCP server tracker answered:\nthe key is [EXAMPLE_TRACKER_TOKEN]";
    assert!(read[1].starts_with(looked), "{}", read[1]);
    let rest = "the profile's key is [], its proxy is http://halter:[proxy password]";
    assert!(read[1].ends_with(rest), "{}", read[1]);
    let ended = "The end of its error output is \"ended with [EXAMPLE_TRACKER_TOKEN]\n";
    assert!(read[3].contains(ended), "{}", read[3]);
    // It is started again for the next call.
    assert_eq!(read[4], read[1]);
    let lines = scratch.lines();
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is the manifest");
    };
    let servers = &manifest.extensions.as_ref().unwrap().servers;
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].name, "tracker");
    let refused: Vec<String> = lines
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::ToolCallFinished { network, .. } => network.as_ref(),
            _ => None,
        })
        .flat_map(|network| network.refused.iter().map(|refused| refused.host.clone()))
        .collect();
    assert_eq!(refused, ["other.example"]);
    let all = [scratch.record().into_bytes(), done.stdout, done.stderr].concat();
    assert!(!String::from_utf8_lossy(&all).contains(TOKEN));
}

#[test]
fn a_session_with_no_sandbox_of_halters_has_no_server() {
    let model = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);

    let done = output(scratch.run("Look at the tracker.", &["--sandbox", "outside"]));

    let errors = String::from_utf8(done.stderr).unwrap();
    assert_eq!(done.status.code(), Some(0), "{errors}");
    assert!(errors.contains("mcp"), "{errors}");
    assert_eq!(offered(&model.requests()[0].body), ["shell", "edit"]);
    assert!(!scratch.record().contains("tracker__"));
}

#[test]
fn a_hidden_file_made_while_a_server_runs_stays_hidden_from_it() {
    let place = Arc::new(OnceLock::<PathBuf>::new());
    let saved_to = Arc::clone(&place);
    let save = move || fs::write(saved_to.get().unwrap(), "made-up-later-secret").unwrap();
    let model = ModelServer::start(vec![
        tool_call("c1", "tracker__look", &json!({})),
        Reply::After(
            Box::new(save),
            Box::new(tool_call("c2", "tracker__look", &json!({}))),
        ),
        text("Done."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    let later = scratch.workspace().join("later.env");
    place.set(later.clone()).unwrap();
    let later = later.display();
    set_up(
        &scratch,
        &format!("workspace = \"read\"\n[files]\nhidden = [\"{later}\"]\n"),
    );
    write_program(
        &scratch,
        &TRACKER.replace("the key is", &format!("read $(cat {later} 2>&1),")),
    );
    approve(&scratch, &ALL_TOOLS);

    let done = run(&scratch);

    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    let requests = model.requests();
    for read in results(&requests[2].body) {
        let refused = "answered:\nread cat: ";
        assert!(read.contains(refused), "{read}");
        assert!(!read.contains("made-up-later-secret"), "{read}");
    }
    assert_eq!(results(&requests[2].body).len(), 2);
}

#[test]
fn no_server_is_used_while_the_approvals_cannot_be_read_and_the_user_is_told() {
    let model = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    fs::write(scratch.path().join("home/.halter/pins.json"), "{").unwrap();

    let done = run(&scratch);

    let errors = String::from_utf8(done.stderr).unwrap();
    assert_eq!(done.status.code(), Some(0), "{errors}");
    let told = "No MCP server is used: the approvals in ";
    assert!(errors.contains(told), "{errors}");
    assert_eq!(
        offered(&model.requests()[0].body),
        ["shell", "edit", "job", "view"]
    );
}

#[test]
fn a_server_whose_program_changed_since_the_yes_is_not_started() {
    let model = ModelServer::start(vec![
        tool_call("c1", "tracker__look", &json!({})),
        text("Done."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);
    let started = scratch.path().join("home/tracker/started");
    write_program(
        &scratch,
        &TRACKER.replacen('\n', &format!("\necho >> '{}'\n", started.display()), 1),
    );

    let done = run(&scratch);

    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    let requests = model.requests();
    let read = results(&requests[1].body)[0];
    assert!(
        read.contains("tracker/serve") && read.contains("since the user approved it"),
        "{read}"
    );
    assert_ne!(statuses(&scratch.lines()), [ToolStatus::Completed]);
}

#[test]
fn a_server_without_a_yes_to_its_settings_and_a_tool_without_one_are_left_out_and_told_of() {
    for (approved, setting, tools, says) in [
        (None, "", vec![], "tracker is off: you have not approved it"),
        (
            Some(ALL_TOOLS.as_slice()),
            "workspace = \"read\"\n",
            vec![],
            "tracker is off: the setting workspace has changed since you approved it",
        ),
        (
            Some(&["look"]),
            "timeout_s = 90\n",
            vec!["tracker__look"],
            "The tool fetch of the MCP server tracker is off",
        ),
    ] {
        let model = ModelServer::start(vec![text("Hello.")]);
        let scratch = Scratch::on_disk(&model.base_url);
        set_up(&scratch, "");
        if let Some(tools) = approved {
            approve(&scratch, tools);
        }
        set_up(&scratch, setting);

        let done = run(&scratch);

        let errors = String::from_utf8(done.stderr).unwrap();
        assert_eq!(done.status.code(), Some(0), "{errors}");
        assert!(errors.contains(says), "{errors}");
        assert!(errors.contains("`halter mcp review tracker`"), "{errors}");
        let requests = model.requests();
        assert_eq!(offered(&requests[0].body)[4..], tools);
    }
}

#[test]
fn a_session_does_not_start_while_the_credential_of_an_approved_server_is_not_set() {
    let model = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);

    let done = output(scratch.run("Look at the tracker.", &["--sandbox", "os"]));

    let error = last_error_line(&done);
    assert!(
        error.contains(
            "the MCP server tracker cannot get its credential: EXAMPLE_TRACKER_TOKEN is not set"
        ),
        "{error}"
    );
    assert_ne!(done.status.code(), Some(0));
    assert_eq!(model.requests().len(), 0);
    assert_eq!(fs::read_dir(scratch.sessions()).unwrap().count(), 0);
}

#[test]
fn a_credential_that_cannot_be_masked_whole_stops_the_start_and_a_short_one_is_told_of() {
    for (credential, starts, says) in [
        ("made-up\ntoken", false, "holds a line break"),
        ("made-up", true, "is shorter than 8 characters"),
        ("made-up8", true, ""),
    ] {
        let model = ModelServer::start(vec![text("Hello.")]);
        let scratch = Scratch::on_disk(&model.base_url);
        set_up(&scratch, "");
        approve(&scratch, &ALL_TOOLS);

        let done = run_with(&scratch, credential);

        let errors = String::from_utf8(done.stderr).unwrap();
        assert_eq!(done.status.success(), starts, "{errors}");
        assert!(errors.contains(says), "{errors}");
        assert_eq!(errors.contains(TOKEN_NAME), !says.is_empty());
        assert!(!errors.contains("made-up"), "{errors}");
    }
}

#[test]
fn a_resume_has_the_servers_of_the_start_that_are_still_approved_as_they_were() {
    let model = ModelServer::start(vec![
        text("Hello."),
        tool_call("c1", "tracker__look", &json!({})),
        text("Done."),
        tool_call("c2", "tracker__look", &json!({})),
        text("Done."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);
    let first = run(&scratch);
    assert_eq!(first.status.code(), Some(0), "{}", last_error_line(&first));

    let resumed = || {
        let mut resume = scratch.resume(&["Look again."]);
        resume.env(TOKEN_NAME, TOKEN);
        let done = output(resume);
        let errors = String::from_utf8(done.stderr).unwrap();
        assert_eq!(done.status.code(), Some(0), "{errors}");
        errors
    };
    let same = resumed();
    // The user approves the server once more, with fewer tools.
    approve(&scratch, &["look"]);
    let another = resumed();

    let requests = model.requests();
    let read = results(&requests[4].body);
    assert!(read[0].contains("the key is"), "{}", read[0]);
    assert!(read[1].contains("is not set up now"), "{}", read[1]);
    let off = "you approved a change to it since the session started";
    assert!(!same.contains(off), "{same}");
    assert!(another.contains(off), "{another}");
    // The model is told of the same tools all along, so its cache holds.
    assert_eq!(requests[4].body["tools"], requests[0].body["tools"]);
}
