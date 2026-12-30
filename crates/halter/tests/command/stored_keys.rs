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

/// Changing only the account must rebuild the adapter, even when the environment has a key.
#[cfg(target_os = "linux")]
#[test]
fn the_model_picker_switches_the_next_request_to_the_chosen_named_key() {
    use std::fs;

    use crate::model_change::start;
    use crate::scratch::KEY;
    use crate::screen::{Last, wait_for_the_prompts_end};

    let work = "made-up-work-key";
    let personal = "made-up-personal-key";
    let server = ModelServer::start(vec![text("First reply."), text("Second reply.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    let store = KeyStore::in_a_file(&scratch.path().join("home/.halter"));
    let address = KeyAddress::of(&server.base_url).unwrap();
    store.add_named(&address, "work", work).unwrap();
    store.add_named(&address, "personal", personal).unwrap();
    let profile = scratch.path().join("profile.toml");
    let text = fs::read_to_string(&profile)
        .unwrap()
        .replace("api_key_env = \"EXAMPLE_API_KEY\"", "key = \"work\"");
    fs::write(&profile, text).unwrap();

    let mut halter = start(&scratch, &[], &[("EXAMPLE_API_KEY", KEY)]);
    halter.press("First prompt.\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.press("/model\r");
    halter
        .written
        .wait_for_a_row("This session: example-model-1 · work");
    halter.press("a");
    halter.written.wait_for_a_row("Choose an API key");
    halter.written.wait_for_a_row("work (model key)");
    halter.press("\u{1b}[As");
    halter
        .written
        .wait_until("the key change was recorded", || {
            scratch.record().contains("\"key\":\"personal\"")
        });
    halter.press("Second prompt.\r");
    halter.written.wait_for_a_row("Second reply.");
    halter.written.wait_until("the second prompt ended", || {
        scratch.record().matches("\"prompt_ended\"").count() == 2
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let sent = server.requests();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0].authorization.as_deref(),
        Some(format!("Bearer {work}").as_str())
    );
    assert_eq!(
        sent[1].authorization.as_deref(),
        Some(format!("Bearer {personal}").as_str())
    );
    let record = scratch.record();
    assert!(record.contains("\"key\":\"personal\""));
    for secret in [work, personal, KEY] {
        assert!(
            !record.contains(secret) && !written.contains(secret),
            "secret was exposed"
        );
    }
    let saved = fs::read_to_string(scratch.path().join("home/.halter/profile.toml")).unwrap();
    assert!(saved.contains("key = \"work\""));
}

#[cfg(target_os = "linux")]
#[test]
fn the_model_picker_goes_from_a_saved_key_back_to_the_environment_variable() {
    use crate::model_change::start;
    use crate::scratch::KEY;
    use crate::screen::{Last, wait_for_the_prompts_end};

    let work = "made-up-work-key";
    let server = ModelServer::start(vec![text("First reply."), text("Second reply.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    let store = KeyStore::in_a_file(&scratch.path().join("home/.halter"));
    let address = KeyAddress::of(&server.base_url).unwrap();
    store.add_named(&address, "work", work).unwrap();

    let mut halter = start(&scratch, &[], &[("EXAMPLE_API_KEY", KEY)]);
    halter.press("/model\r");
    halter.written.wait_for_a_row("This session:");
    halter.press("a");
    halter
        .written
        .wait_for_a_row("EXAMPLE_API_KEY (environment, model key)");
    halter.press("\u{1b}[As");
    halter
        .written
        .wait_for_a_row("This session uses the API key work now.");
    halter.press("First prompt.\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.press("/model\r");
    halter
        .written
        .wait_for_a_row("This session: example-model-1 · work");
    halter.press("a");
    halter
        .written
        .wait_for_a_row("EXAMPLE_API_KEY (environment)");
    halter.press("\u{1b}[Bs");
    halter
        .written
        .wait_for_a_row("This session uses the API key EXAMPLE_API_KEY now.");
    halter.press("Second prompt.\r");
    halter.written.wait_for_a_row("Second reply.");
    halter.written.wait_until("the second prompt ended", || {
        scratch.record().matches("\"prompt_ended\"").count() == 2
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let sent = server.requests();
    let keys: Vec<_> = sent
        .iter()
        .map(|request| request.authorization.clone().unwrap())
        .collect();
    assert_eq!(keys, [format!("Bearer {work}"), format!("Bearer {KEY}")]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_key_that_the_policys_reviewer_uses_is_not_removed() {
    use std::fs;

    use crate::screen::{Last, OnTerminal};

    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::on_disk(&server.base_url);
    let home = scratch.path().join("home/.halter");
    let store = KeyStore::in_a_file(&home);
    let address = KeyAddress::of(&server.base_url).unwrap();
    store
        .add_named(&address, "spare", "fake-spare-key")
        .unwrap();
    store.add_named(&address, "work", "fake-work-key").unwrap();
    let template = fs::read_to_string(scratch.path().join("profile.toml")).unwrap();
    let reviewer = home.join("reviewer.toml");
    fs::write(
        &reviewer,
        template.replace(r#"api_key_env = "EXAMPLE_API_KEY""#, r#"key = "work""#),
    )
    .unwrap();

    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("/settings\r");
    halter.written.wait_for_a_row("API keys");
    halter.press(&"\u{1b}[B".repeat(8));
    halter.press("\r");
    halter.written.wait_for_a_row("Saved keys");
    halter.press("\r\u{1b}[B");
    halter.written.wait_for_a_row("work is saved for");
    halter.press("x");
    halter.written.wait_for_a_row("Remove work?");
    // The page was drawn before the policy named the key, so the store is what is asked last.
    let policy = home.join("policy.toml");
    let kept = fs::read_to_string(&policy).unwrap_or_default();
    let review = format!("{kept}\n[review]\nprofile = \"{}\"\n", reviewer.display());
    fs::write(&policy, &review).unwrap();
    let whole = fs::read_to_string(&reviewer).unwrap();
    fs::write(&reviewer, format!("{whole}\n[unfinished")).unwrap();
    halter.press_until_a_row("y", "Cannot remove work: the reviewer's profile");
    assert!(store.key_named(&address, "work").unwrap().is_some());
    fs::write(&reviewer, whole).unwrap();
    let new_sessions = home.join("profile.toml");
    fs::write(&new_sessions, "[unfinished").unwrap();
    fs::write(&policy, "").unwrap();
    halter.press("x");
    halter.written.wait_for_a_row("Remove work?");
    halter.press_until_a_row("y", "Cannot remove work: the profile of new sessions");
    assert!(store.key_named(&address, "work").unwrap().is_some());
    fs::remove_file(&new_sessions).unwrap();
    fs::write(&policy, review).unwrap();
    halter.press("x");
    halter.written.wait_for_a_row("Remove work?");
    halter.press_until_a_row("y", "Cannot remove work: The reviewer uses this saved key.");
    halter.written.wait_for_a_row("choose a row");
    assert!(!halter.written.has_a_row("remove it"));
    halter.press("\u{1b}[Ax");
    halter.written.wait_for_a_row("Remove spare?");
    halter.press_until_a_row("y", "Removed spare.");
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{1b}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(store.key_named(&address, "work").unwrap().is_some());
    assert!(store.key_named(&address, "spare").unwrap().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn a_session_with_a_profile_flag_protects_the_key_used_by_the_default_profile() {
    use std::fs;

    use crate::screen::{Last, OnTerminal};

    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::on_disk(&server.base_url);
    let home = scratch.path().join("home/.halter");
    let store = KeyStore::in_a_file(&home);
    let address = KeyAddress::of(&server.base_url).unwrap();
    store
        .add_named(&address, "personal", "fake-personal-key")
        .unwrap();
    store.add_named(&address, "work", "fake-work-key").unwrap();
    let flagged = scratch.path().join("profile.toml");
    let template = fs::read_to_string(&flagged).unwrap();
    let selector = r#"api_key_env = "EXAMPLE_API_KEY""#;
    fs::write(&flagged, template.replace(selector, r#"key = "personal""#)).unwrap();
    fs::write(
        home.join("profile.toml"),
        template.replace(selector, r#"key = "work""#),
    )
    .unwrap();

    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("/settings\r");
    halter.written.wait_for_a_row("API keys");
    halter.press(&"\u{1b}[B".repeat(8));
    halter.press("\r");
    halter.written.wait_for_a_row("Saved keys");
    halter.press("\r\u{1b}[B");
    halter.written.wait_for_a_row("This saved key is in use.");
    halter.press("x");
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{1b}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!written.contains("Remove work?"));
    assert!(store.key_named(&address, "work").unwrap().is_some());
}
