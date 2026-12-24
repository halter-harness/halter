//! Runs that find no key in the environment and use the one the user stored.

use halter_core::key_address::KeyAddress;
use halter_core::key_store::{KeyOwner, KeyStore};

use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, last_error_line, output};

const TASK: &str = "Say done.";
pub(crate) const STORED: &str = "stored-key-not-real";

pub(crate) fn store_a_key_for(url: &str, scratch: &Scratch) {
    let owner = KeyOwner::Address(KeyAddress::of(url).unwrap());
    KeyStore::in_a_file(&scratch.path().join("home/.halter"))
        .add(&owner, STORED)
        .unwrap();
}

/// The key that the one request of a run carried, when its variable is set to `variable`.
#[cfg(target_os = "linux")]
fn key_sent(variable: Option<&str>) -> Option<String> {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::new(&server.base_url);
    store_a_key_for(&server.base_url, &scratch);
    let mut command = scratch.run(TASK, &[]);
    match variable {
        Some(value) => command.env("EXAMPLE_API_KEY", value),
        None => command.env_remove("EXAMPLE_API_KEY"),
    };
    let output = output(command);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        last_error_line(&output)
    );
    assert!(!scratch.record().contains(STORED));
    server.finish().remove(0).authorization
}

#[cfg(target_os = "linux")]
#[test]
fn a_stored_key_is_used_only_when_the_variable_holds_none() {
    use crate::scratch::KEY;

    let stored = Some(format!("Bearer {STORED}"));
    assert_eq!(key_sent(None), stored);
    assert_eq!(key_sent(Some("")), stored);
    assert_eq!(key_sent(Some(KEY)), Some(format!("Bearer {KEY}")));
}

#[cfg(target_os = "linux")]
#[test]
fn a_server_gets_its_stored_credential_and_nothing_else_shows_it() {
    use serde_json::json;

    use crate::mcp_servers::{ALL_TOOLS, TOKEN, TOKEN_NAME, approve, results, set_up};
    use crate::model_server::tool_call;

    let command = format!("echo \"[${TOKEN_NAME}]\"; cat ~/.halter/keys.json");
    let model = ModelServer::start(vec![
        tool_call("c1", "shell", &json!({ "command": command })),
        tool_call("c2", "tracker__look", &json!({})),
        text("Done."),
    ]);
    let scratch = Scratch::on_disk(&model.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);
    let owner = KeyOwner::Name(TOKEN_NAME.to_owned());
    KeyStore::in_a_file(&scratch.path().join("home/.halter"))
        .add(&owner, TOKEN)
        .unwrap();

    let done = output(scratch.run("Look at the tracker.", &["--sandbox", "os"]));

    assert_eq!(done.status.code(), Some(0), "{}", last_error_line(&done));
    let requests = model.requests();
    let read = results(&requests[2].body);
    assert!(read[0].contains("[]\n"), "{}", read[0]);
    // It has the credential, whose value is hidden in what it answers.
    let looked = format!("The MCP server tracker answered:\nthe key is [{TOKEN_NAME}]");
    assert!(read[1].starts_with(&looked), "{}", read[1]);
    let all = [scratch.record().into_bytes(), done.stdout, done.stderr].concat();
    assert!(!String::from_utf8_lossy(&all).contains(TOKEN));
}

#[cfg(target_os = "linux")]
#[test]
fn a_profile_that_names_another_address_gets_no_stored_key() {
    let scratch = Scratch::new("http://127.0.0.1:9/v1");
    store_a_key_for("http://127.0.0.1:10/v1", &scratch);
    let mut command = scratch.run(TASK, &[]);
    command.env_remove("EXAMPLE_API_KEY");
    let output = output(command);

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        last_error_line(&output),
        "halter: the profile's key variable EXAMPLE_API_KEY is not set, and no key is stored for \
         http://127.0.0.1:9"
    );
    assert!(!scratch.sessions().exists());
}

#[test]
fn with_the_sandbox_outside_a_stored_key_is_warned_of_and_not_used() {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::new(&server.base_url);
    store_a_key_for(&server.base_url, &scratch);

    let mut without = scratch.run(TASK, &["--sandbox", "outside"]);
    without.env_remove("EXAMPLE_API_KEY");
    let without = output(without);
    assert_eq!(without.status.code(), Some(2));
    assert_eq!(
        last_error_line(&without),
        "halter: the profile's key variable EXAMPLE_API_KEY is not set"
    );

    let with = output(scratch.run(TASK, &["--sandbox", "outside"]));
    assert_eq!(with.status.code(), Some(0), "{}", last_error_line(&with));
    let said = String::from_utf8_lossy(&with.stderr);
    let file = scratch.path().join("home/.halter/keys.json");
    let warning = format!(
        "commands can read the API keys stored in {}",
        file.display()
    );
    assert!(said.contains(&warning), "{said}");
}

#[test]
fn a_session_carried_on_with_the_sandbox_outside_is_warned_of_stored_keys_too() {
    let server = ModelServer::start(vec![text("Done."), text("Done again.")]);
    let scratch = Scratch::new(&server.base_url);
    let first = output(scratch.run(TASK, &["--sandbox", "outside"]));
    assert_eq!(first.status.code(), Some(0), "{}", last_error_line(&first));
    store_a_key_for(&server.base_url, &scratch);

    let second = output(scratch.resume(&[TASK]));

    assert_eq!(
        second.status.code(),
        Some(0),
        "{}",
        last_error_line(&second)
    );
    let said = String::from_utf8_lossy(&second.stderr);
    assert!(said.contains("commands can read the API keys"), "{said}");
}
