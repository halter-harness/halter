//! Adding an MCP server on the settings page, from its config to its review.

use std::fs;

use crate::mcp_review::{SERVE, START, pins};
use crate::mcp_servers::{TOKEN, TOKEN_NAME, write_script};
use crate::model_server::ModelServer;
use crate::scratch::Scratch;
use crate::screen::OnTerminal;
use crate::server_review_here::{FIRST_STEP, SECOND_STEP, leave, say_yes};

/// Opens a session in which no server is set up and goes to the page that adds one.
fn on_the_page_that_adds_one(scratch: &Scratch) -> OnTerminal {
    on_the_page_with(scratch, &[])
}

/// Does the same in a Halter that is started with these environment variables.
fn on_the_page_with(scratch: &Scratch, env: &[(&str, &str)]) -> OnTerminal {
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(scratch, &flags, env);
    halter.written.wait_for("Type what you want done");
    halter.press("/settings\r");
    halter.written.wait_for_a_row("open the MCP servers");
    halter.press("\r");
    halter.written.wait_for_a_row("add a server");
    halter.press("\r");
    halter.written.wait_for_a_row("sign in with GitHub");
    halter.press("\u{1b}[B\r");
    halter.written.wait_for_a_row("Paste the JSON config");
    halter
}

/// Pastes `text` as a terminal that marks a paste does.
fn paste(halter: &mut OnTerminal, text: &str) {
    halter.press(&format!("\u{1b}[200~{text}\u{1b}[201~"));
}

fn policy(scratch: &Scratch) -> String {
    let file = scratch.path().join("home/.halter/policy.toml");
    fs::read_to_string(file).unwrap_or_default()
}

#[test]
fn a_command_is_added_with_every_tool_off_until_the_user_allows_one() {
    let model = ModelServer::start(Vec::new());
    let scratch = Scratch::on_disk(&model.base_url);
    let program = scratch.path().join("home/tools/tracker");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    write_script(&program, &format!("{START}{SERVE}"));
    let mut halter = on_the_page_that_adds_one(&scratch);

    paste(&mut halter, "~/tools/tracker --quiet");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("Enter the hosts that tracker needs");
    halter.press("https://a.example");
    halter.press_until_a_row("\r", "policy.toml can't take this server.");
    assert_eq!(policy(&scratch), "");
    halter.press(&"\u{7f}".repeat("https://a.example".len()));
    halter.press("a.example b.example");
    halter.press_until_a_row("\r", FIRST_STEP);
    let table = format!(
        "[mcp.tracker]\ncommand = [\"{}\", \"--quiet\"]\nhosts = [\"a.example\", \"b.example\"]\n",
        program.canonicalize().unwrap().display()
    );
    assert_eq!(policy(&scratch), table);

    say_yes(&mut halter, SECOND_STEP);
    halter
        .written
        .wait_for_a_row("The model gets no tool of tracker like this.");
    let off = "\n[mcp.tracker.tools]\nerase = \"off\"\nfetch = \"off\"\nlook = \"off\"\n";
    assert_eq!(policy(&scratch), format!("{table}{off}"));
    halter.press("\r");
    halter.written.wait_for_a_row("Permission for erase");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row(SECOND_STEP);
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Not reviewed yet");
    halter.press_until_a_row("\r", FIRST_STEP);
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Not reviewed yet");
    leave(halter, &scratch);
    assert_eq!(pins(&scratch), "");
}

#[test]
fn a_tool_that_a_new_server_has_only_with_its_key_is_listed_off_too() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    let program = scratch.path().join("home/tools/tracker");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    let start = SERVE.find(",\n    {\\\"name\\\":\\\"erase").unwrap();
    let end = start + SERVE[start..].find("]}\"").unwrap();
    let serve = format!("{}$erase{}", &SERVE[..start], &SERVE[end..]);
    let erase = r#"[[ $has ]] && erase=',{"name":"erase","inputSchema":{"type":"object"}}'"#;
    write_script(&program, &format!("{START}{erase}{serve}"));
    let mut halter = on_the_page_with(&scratch, &[(TOKEN_NAME, TOKEN)]);

    paste(&mut halter, &format!("{TOKEN_NAME}= ~/tools/tracker"));
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("Enter the hosts that tracker needs");
    halter.press_until_a_row("\r", FIRST_STEP);
    say_yes(&mut halter, SECOND_STEP);
    let named = "[mcp.tracker.tools]\nfetch = \"off\"\nlook = \"off\"\n";
    assert!(policy(&scratch).ends_with(named), "{}", policy(&scratch));

    halter.press_slowly_until_a_row("c", "erase ");
    halter.written.wait_for_a_row(SECOND_STEP);
    let named = format!("{named}erase = \"off\"\n");
    assert!(policy(&scratch).ends_with(&named), "{}", policy(&scratch));
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Not reviewed yet");
    leave(halter, &scratch);
    assert_eq!(pins(&scratch), "");
}

#[test]
fn a_key_that_is_set_already_is_never_sent_to_a_new_address() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    let mut halter = on_the_page_with(&scratch, &[("TRACKER_TOKEN", TOKEN)]);
    let config = r#"{"tracker": {"url": "https://tracker.example/mcp",
        "headers": {"Authorization": "Bearer <your token>"}}}"#;
    paste(&mut halter, config);
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("tracker gets MCP_TRACKER_TOKEN");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("add a server");
    leave(halter, &scratch);
    assert_eq!(policy(&scratch), "");
}

#[test]
fn a_server_at_an_address_of_this_machine_is_added_without_a_question() {
    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    let mut halter = on_the_page_that_adds_one(&scratch);

    paste(&mut halter, "http://127.0.0.1:9/mcp");
    halter.press("\r");
    halter.written.wait_for_a_row(FIRST_STEP);
    leave(halter, &scratch);
    let table = "[mcp.server]\nurl = \"http://127.0.0.1:9/mcp\"\n";
    assert_eq!(policy(&scratch), table);
}

// On a Mac the key would go into the Keychain of whoever runs the tests.
#[cfg(target_os = "linux")]
#[test]
fn a_package_is_added_from_its_config_and_its_key_goes_into_the_key_file() {
    use serde_json::json;

    use crate::server_review_here::looks_around;

    let scratch = Scratch::on_disk("http://127.0.0.1:9");
    let mut halter = on_the_page_that_adds_one(&scratch);

    let config = json!({"mcpServers": {"Tracker": {
        "command": "npx",
        "args": ["-y", "@acme/tracker-mcp@1.2.0"],
        "env": { TOKEN_NAME: TOKEN, "EXAMPLE_SPACE_KEY": "<your key>" },
    }}});
    paste(&mut halter, &serde_json::to_string_pretty(&config).unwrap());
    halter.press("\r");
    let command = "npm install --prefix ~/mcp/tracker @acme/tracker-mcp@1.2.0";
    halter.written.wait_for_a_row(command);
    halter
        .written
        .wait_for_a_row(&format!("{TOKEN_NAME} goes into ~/.halter/keys.json"));
    halter.press_until_a_row("\r", "Halter doesn't find it yet.");

    let package = "home/mcp/tracker/node_modules/@acme/tracker-mcp";
    let package = scratch.path().join(package);
    fs::create_dir_all(package.join("bin")).unwrap();
    let program = package.join("bin/serve");
    write_script(&program, &looks_around());
    let about = json!({"version": "1.2.0", "bin": {"tracker-mcp": "./bin/serve"}});
    fs::write(package.join("package.json"), about.to_string()).unwrap();
    // To ask for the other key, the session looked into the key file before it had either.
    halter.press_until_a_row("\r", "tracker gets EXAMPLE_SPACE_KEY");
    halter.press("made-up-space");
    halter.press_until_a_row("\r", "Enter the hosts that tracker needs");
    // The review comes at once, since the session has the keys that were just stored.
    halter.press_until("\r", || !policy(&scratch).is_empty());
    halter.written.wait_for_a_row(FIRST_STEP);
    halter.written.wait_for_a_row(TOKEN_NAME);
    let shown = leave(halter, &scratch);

    let table = format!(
        "[mcp.tracker]\ncommand = [\"{}\"]\ncredentials = [\"EXAMPLE_SPACE_KEY\", {TOKEN_NAME:?}]\n",
        program.canonicalize().unwrap().display()
    );
    assert_eq!(policy(&scratch), table);
    let kept = fs::read_to_string(scratch.path().join("home/.halter/keys.json")).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept["names"][TOKEN_NAME], TOKEN);
    assert_eq!(kept["names"]["EXAMPLE_SPACE_KEY"], "made-up-space");
    for key in [TOKEN, "made-up-space"] {
        assert!(!shown.contains(key), "{shown}");
    }
}

// On a Mac the key would come from the Keychain of whoever runs the tests.
#[cfg(target_os = "linux")]
#[test]
fn a_server_with_its_key_in_the_key_file_offers_the_one_tool_that_the_user_allows() {
    use halter_core::key_store::{KeyOwner, KeyStore};
    use serde_json::json;

    use crate::mcp_servers::{offered, results, set_up, write_program};
    use crate::model_server::{text, tool_call};
    use crate::server_review_here::{go_back, looks_around, on_the_list_with, say_yes_again};

    let model = ModelServer::start(vec![
        tool_call("c1", "tracker__look", &json!({})),
        text("I looked."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    write_program(&scratch, &looks_around());
    let program = scratch.path().join("home/tracker/serve");
    let halter_home = scratch.path().join("home/.halter");
    let table = format!(
        "[mcp.tracker]\ncommand = [{program:?}]\ncredentials = [{TOKEN_NAME:?}]\n\n\
         [mcp.tracker.tools]\nerase = \"off\"\nfetch = \"off\"\nlook = \"off\"\n"
    );
    fs::write(halter_home.join("policy.toml"), table).unwrap();
    KeyStore::in_a_file(&halter_home)
        .add(&KeyOwner::Name(TOKEN_NAME.to_owned()), TOKEN)
        .unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = on_the_list_with(&scratch, &flags, &[]);
    halter.press("\r");
    halter.written.wait_for_a_row(FIRST_STEP);

    say_yes(&mut halter, SECOND_STEP);
    halter.press("\u{1b}[B\u{1b}[B\r");
    halter.written.wait_for_a_row("Permission for look");
    halter.press("\u{1b}[A\r");
    halter.written.wait_for_a_row("Set look to Always allow?");
    halter.press_until_a_row("y", "look is set to Always allow");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row(SECOND_STEP);
    say_yes_again(&mut halter, "tracker is approved.");
    go_back(&mut halter);
    halter.press("look at the tracker\r");
    halter.written.wait_until("the end of the prompt", || {
        scratch.record().contains("prompt_ended")
    });
    let shown = leave(halter, &scratch);

    let requests = model.requests();
    assert_eq!(offered(&requests[0].body).last(), Some(&"tracker__look"));
    let read = results(&requests[1].body);
    assert!(read[0].contains(&format!("the key is [{TOKEN_NAME}]")));
    for text in [shown, scratch.record(), policy(&scratch), pins(&scratch)] {
        assert!(!text.contains(TOKEN), "{text}");
    }
    let project = scratch.workspace().canonicalize().unwrap();
    let policy = policy(&scratch);
    assert!(policy.contains("look = \"read\""), "{policy}");
    assert!(
        policy.contains(&format!("path = {project:?}\nmcp = [\"tracker\"]")),
        "{policy}"
    );
}
