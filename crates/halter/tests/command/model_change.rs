//! A session on the screen that goes on with another model.

use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;

use halter_core::approval::DecidedBy;
use halter_core::event::Entry;
use serde_json::json;

use crate::checkpoints_on::store;
use crate::mcp_servers::results;
use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::{Scratch, last_error_line, output};
use crate::screen::{Last, OnTerminal, RETURN_PAUSE, wait_for_the_prompts_end};

pub(crate) const OTHER_KEY: (&str, &str) = ("OTHER_API_KEY", "made-up-other-key");

/// Makes `example-model-2` the model of new sessions, with a key of its own and `prices`.
pub(crate) fn save_another_model(scratch: &Scratch, prices: bool) {
    let path = own_profile(scratch);
    let profile = fs::read_to_string(&path).unwrap();
    let mut other = profile
        .replace("example-model-1", "example-model-2")
        .replace("EXAMPLE_API_KEY", OTHER_KEY.0);
    if !prices {
        let end = other.find("[price_usd").unwrap();
        other.truncate(end);
    }
    fs::write(path, other).unwrap();
}

/// The profile file in Halter's home folder.
fn own_profile(scratch: &Scratch) -> PathBuf {
    scratch.path().join("home/.halter/profile.toml")
}

/// Keeps a new price list with `claude-opus-5-5` in Halter's home folder, so picking that model
/// downloads none.
fn keep_a_price_list(scratch: &Scratch) {
    let folder = scratch.path().join("home/.halter/prices");
    fs::create_dir_all(&folder).unwrap();
    let list = json!({"id": "anthropic", "models": {"claude-opus-5-5": {
        "capabilities": {"tools": {"supported": true}, "reasoning": {"effort": ["high", "max"]}},
        "limit": {"context": 200_000, "output": 32_000},
        "cost": {"text": {"input": {"price": 3.0}, "output": {"price": 6.0}}},
    }}});
    fs::write(folder.join("anthropic.json"), list.to_string()).unwrap();
}

/// Keeps the conversation when the page asks, and waits for the change from one model to another.
pub(crate) fn keep_the_conversation(halter: &mut OnTerminal, before: &str, after: &str) {
    halter.written.wait_for_a_row("Keep the conversation");
    // An answer that comes too soon doesn't count, so it is pressed until it does.
    let changed = format!("You switched from {before} to {after}.");
    halter.press_until_a_row("\r", &changed);
}

/// Waits for the first start's page, whose words come once Halter has looked around.
pub(crate) fn start_without_a_profile(scratch: &Scratch, env: &[(&str, &str)]) -> OnTerminal {
    let mut halter = OnTerminal::start_with_env(scratch, &[], env);
    halter
        .written
        .wait_for_a_row("Choose a model to start with");
    halter
}

#[test]
fn the_first_start_asks_for_a_model_and_makes_the_profile_file_before_any_other_question() {
    let models = json!({"data": [
        {"id": "example-here", "owned_by": "vllm", "max_model_len": 65_536}
    ]});
    // It is asked whether it is Ollama, then for its models, and then to answer the prompt.
    let here = ModelServer::start_to_be_found(vec![
        Reply::Status(404, json!({})),
        Reply::Status(200, models),
        text("The dates are fixed."),
    ]);
    let port = here.base_url.trim_end_matches("/v1");
    let port = port.rsplit(':').next().unwrap();
    let scratch = Scratch::on_disk(&here.base_url);
    fs::write(scratch.workspace().join(".env"), "SHOP_KEY=made-up\n").unwrap();
    let mut halter = start_without_a_profile(&scratch, &[("HALTER_MODEL_PORTS", port)]);
    halter.written.wait_for_a_row("vLLM on");
    halter.press("\r");
    halter.written.wait_for_a_row("Models in vLLM");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("Send this session to vLLM on");
    let profile = own_profile(&scratch);
    // A yes that comes too soon doesn't count, so it is pressed until it does.
    halter.press_until("y", || profile.exists());
    // The next question before the session goes on from the same screen.
    halter
        .written
        .wait_for_a_row("Hide files with credentials from commands?");
    halter.press_once_in_sight("n", "Type what you want done");
    halter.press("\u{3}fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let saved = fs::read_to_string(profile).unwrap();
    assert!(saved.contains("example-here"), "{saved}");
    let agreed = scratch.path().join("home/.halter/models.toml");
    let agreed = fs::read_to_string(agreed).unwrap();
    assert!(
        agreed.contains(&format!("\"{}\"", here.base_url)),
        "{agreed}"
    );
    assert_eq!(here.requests()[2].body["model"], "example-here");
}

#[test]
fn leaving_the_first_start_makes_no_file_and_no_session() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::on_disk(&server.base_url);
    let halter = start_without_a_profile(&scratch, &[]);
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let ended = String::from_utf8_lossy(&ended.stderr).into_owned() + &written;
    assert!(ended.contains("no session opened"), "{ended:?}");
    assert!(!own_profile(&scratch).exists());
    assert!(!scratch.sessions().exists());
}

/// Starts Halter with the user's own profile file.
pub(crate) fn start(scratch: &Scratch, flags: &[&str], env: &[(&str, &str)]) -> OnTerminal {
    let own = own_profile(scratch);
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::copy(scratch.path().join("profile.toml"), own).unwrap();
    let mut halter = OnTerminal::start_with_env(scratch, flags, env);
    halter.written.wait_for("Type what you want done");
    halter
}

#[test]
fn a_session_goes_on_with_the_picked_model_and_its_key_stays_hidden() {
    let show_keys = "echo \"[${EXAMPLE_API_KEY-none}] [${OTHER_API_KEY-none}]\"";
    let server = ModelServer::start(vec![
        text("The dates are fixed."),
        tool_call("c1", "shell", &json!({"command": show_keys})),
        text("Nothing to see."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let provider_keys = [("ANTHROPIC_API_KEY", "made-up"), ("DEEPSEEK_API_KEY", "")];
    let env = [&[OTHER_KEY][..], &provider_keys].concat();
    let mut halter = start(&scratch, &[], &env);
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    save_another_model(&scratch, true);

    halter.press("/model\r");
    halter.written.wait_for_a_row("Choose a model");
    halter.written.wait_for_a_row("Anthropic");
    halter.press("\u{1b}[B\r");
    keep_the_conversation(&mut halter, "example-model-1", "example-model-2");
    halter.press("look at the keys\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!written.contains("DEEPSEEK"), "an empty variable is no key");
    let requests = server.requests();
    let asked: Vec<_> = requests
        .iter()
        .map(|request| request.body["model"].as_str().unwrap())
        .collect();
    assert_eq!(
        asked,
        ["example-model-1", "example-model-2", "example-model-2"]
    );
    let key = format!("Bearer {}", OTHER_KEY.1);
    assert_eq!(requests[1].authorization.as_deref(), Some(key.as_str()));
    let [before, after] = [0, 1].map(|request| &requests[request].body["messages"]);
    assert_eq!(after[1], before[1], "the conversation goes on");
    let read = results(&requests[2].body);
    assert!(read[0].contains("[none] [none]"), "{}", read[0]);
    assert!(!scratch.record().contains(OTHER_KEY.1));
    // Both are in the list of the models used, the last one first.
    let used = fs::read_to_string(scratch.path().join("home/.halter/models.toml")).unwrap();
    let place = |id: &str| used.find(id).unwrap();
    assert!(
        place("example-model-2") < place("example-model-1"),
        "{used}"
    );
}

#[test]
fn allow_mode_goes_on_with_another_model_which_the_user_hears_is_the_reviewer_too() {
    let destroy = json!({"command": "terraform destroy"});
    let server = ModelServer::start(vec![
        text("The dates are fixed."),
        tool_call("c1", "shell", &destroy),
        text("deny"),
        text("Done."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let own = scratch.path().join("profile.toml");
    let reviewer = scratch.path().join("reviewer.toml");
    let profile = fs::read_to_string(own).unwrap();
    let profile = profile.replace("example-model-1", "example-model-2");
    fs::write(&reviewer, profile).unwrap();
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let named = format!("[review]\nprofile = \"{}\"\n", reviewer.display());
    fs::write(policy, named).unwrap();
    let env = [OTHER_KEY, ("ANTHROPIC_API_KEY", "made-up")];
    let mut halter = start(&scratch, &[], &env);
    halter.press("\u{1b}[Z");
    halter.written.wait_for_a_row("Allow mode.");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    save_another_model(&scratch, true);

    halter.press("/model\r");
    halter.written.wait_for_a_row("Choose a model");
    halter.written.wait_for_a_row("Anthropic");
    halter.press("\u{1b}[B\r");
    keep_the_conversation(&mut halter, "example-model-1", "example-model-2");
    halter
        .written
        .wait_for_a_row("the reviewer is the model the session runs on");
    halter.press("take the test stack down\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    // The record tells of the end before the screen does, and the key that ends Halter is not taken
    // until then. The reviewer's question draws the first prompt's end a second time, so this waits
    // for the writing area instead. What was read of the screen may still end before the second
    // prompt, with the same words in the writing area, so the refused command has to show first.
    halter.written.wait_for_a_row("refused");
    halter
        .written
        .wait_for_a_row("Type what you want done next");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let decided = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::ApprovalDecided { decided_by, .. } => Some(decided_by),
            _ => None,
        });
    assert_eq!(decided, Some(DecidedBy::Reviewer));
}

#[test]
fn a_pasted_key_that_could_not_be_tested_is_not_saved_and_never_shown() {
    // A proxy that is gone, so that nothing reaches a provider.
    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    let env = [("HTTPS_PROXY", proxy.as_str()), ("NO_PROXY", "127.0.0.1")];
    let mut halter = start(&scratch, &[], &env);

    halter.press("/model\r");
    halter.written.wait_for_a_row("Or add another");
    halter.press("\u{1b}[B\u{1b}[B\u{1b}[B\r");
    halter.written.wait_for_a_row("Make a key at");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("Add an API key for Anthropic");
    halter.press("\u{1b}[200~made-up-pasted-key\u{1b}[201~\r");
    halter
        .written
        .wait_for_a_row("Anthropic could not be asked");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("API key for");
    halter.press("\u{3}\u{3}");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!written.contains("made-up-pasted"), "{written:?}");
    assert!(!scratch.record().contains("made-up-pasted"));
    assert!(!scratch.path().join("home/.halter/keys.json").exists());
}

#[test]
fn a_model_that_cannot_be_used_leaves_the_session_as_it_was() {
    for (flags, env, why) in [
        (&[][..], &[][..], "OTHER_API_KEY"),
        (&["--max-cost-usd", "1"][..], &[OTHER_KEY][..], "cost cap"),
    ] {
        let server = ModelServer::start(vec![text("The dates are fixed.")]);
        let scratch = Scratch::on_disk(&server.base_url);
        let mut halter = start(&scratch, flags, env);
        save_another_model(&scratch, false);

        halter.press("/model example-model-2\r");
        halter
            .written
            .wait_for_a_row("This session keeps its model");
        halter.written.wait_for_a_row(why);
        halter.press("fix the dates\r");
        wait_for_the_prompts_end(&mut halter, &scratch);
        let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

        assert_eq!(ended.status.code(), Some(0), "{written:?}");
        assert_eq!(server.requests()[0].body["model"], "example-model-1");
        let changes = scratch.lines();
        let changes = changes
            .iter()
            .filter(|line| matches!(line.entry, Entry::SessionChanged(_)));
        assert_eq!(changes.count(), 0);
    }
}

#[test]
fn a_model_server_on_this_machine_is_found_asked_about_and_remembered() {
    let hosted = ModelServer::start(Vec::new());
    let models = json!({"data": [
        {"id": "example-here", "owned_by": "vllm", "max_model_len": 65_536}
    ]});
    // It is asked whether it is Ollama, then for its models, and then to answer the prompt.
    let here = ModelServer::start_to_be_found(vec![
        Reply::Status(404, json!({})),
        Reply::Status(200, models),
        text("The dates are fixed."),
    ]);
    let scratch = Scratch::on_disk(&hosted.base_url);
    let home = scratch.path().join("home/.halter");
    fs::create_dir_all(&home).unwrap();
    let list = home.join("models.toml");
    // Another path on the same port makes Halter look there, and is no yes to this server.
    let added = here.base_url.replace("/v1", "/other");
    let servers = format!(
        "version = 1\n[[servers]]\nbase_url = \"{added}\"\nname = \"Made up\"\n\
         provider = \"openai-compatible\"\n"
    );
    fs::write(&list, servers).unwrap();
    let mut halter = start(&scratch, &[], &[]);

    halter.press("/model example-here\r");
    halter
        .written
        .wait_for_a_row("Send this session to vLLM on");
    // A yes that comes too soon doesn't count, so it is pressed until it does.
    let kept = format!("\"{}\"", here.base_url);
    halter.press_until("y", || fs::read_to_string(&list).unwrap().contains(&kept));
    halter.written.wait_for_a_row("│ example-here");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = here.requests();
    assert_eq!(requests[2].body["model"], "example-here");
    assert!(
        requests
            .iter()
            .all(|request| request.authorization.is_none())
    );
}

#[test]
fn the_picked_model_is_saved_for_new_sessions_unless_it_is_for_this_one_alone() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    let mut halter = start(&scratch, &[], &[OTHER_KEY]);
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    save_another_model(&scratch, true);
    let mut other = fs::read_to_string(own_profile(&scratch)).unwrap();
    other.push_str("# My own note.\n");
    fs::write(own_profile(&scratch), &other).unwrap();

    halter.press("/model\r");
    halter
        .written
        .wait_for_a_row("New sessions: example-model-2");
    halter.press("\u{1b}[Bs");
    keep_the_conversation(&mut halter, "example-model-1", "example-model-2");
    assert_eq!(fs::read_to_string(own_profile(&scratch)).unwrap(), other);

    halter.press("/model\r");
    halter
        .written
        .wait_for_a_row("New sessions: example-model-2");
    halter.press("\u{1b}[B\r");
    keep_the_conversation(&mut halter, "example-model-2", "example-model-1");
    let saved = fs::read_to_string(own_profile(&scratch)).unwrap();
    let wanted = other
        .replace("example-model-2", "example-model-1")
        .replace(OTHER_KEY.0, "EXAMPLE_API_KEY");
    assert_eq!(saved, wanted);

    // The model in use can be made the one of new sessions too.
    save_another_model(&scratch, true);
    halter.press("/model\r");
    halter
        .written
        .wait_for_a_row("New sessions: example-model-2");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("New sessions use example-model-1 too now.");
    let saved = fs::read_to_string(own_profile(&scratch)).unwrap();
    assert!(saved.contains("example-model-1"), "{saved}");
    halter.press("/model\r");
    halter
        .written
        .wait_for_a_row("New sessions: example-model-1");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("This session uses example-model-1 already, and so do new ones.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_session_started_with_a_profile_flag_saves_no_model() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    keep_a_price_list(&scratch);
    let profile = scratch.path().join("profile.toml");
    let before = fs::read_to_string(&profile).unwrap();
    let flags = ["--profile", profile.to_str().unwrap()];
    let keys = [("ANTHROPIC_API_KEY", "made-up")];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &keys);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    halter.press("/model claude-opus-5-5\r");
    keep_the_conversation(&mut halter, "example-model-1", "claude-opus-5-5");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(fs::read_to_string(&profile).unwrap(), before);
    let home = scratch.path().join("home/.halter");
    assert!(!home.join("profile.toml").exists());
    assert!(!home.join("models.toml").exists());
}

#[test]
fn the_last_prompt_is_taken_back_and_tried_again_on_the_picked_model() {
    let server = ModelServer::start(vec![
        tool_call("c1", "shell", &json!({"command": "echo new > made.txt"})),
        text("The file is made."),
        text("The file is made better."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let made = scratch.workspace().join("made.txt");
    let mut halter = start(&scratch, &[], &[OTHER_KEY]);
    halter.press("make a file\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    assert!(made.exists());
    save_another_model(&scratch, true);

    halter.press("/model example-model-2\r");
    halter
        .written
        .wait_for_a_row("Undoes its 2 turns and its changes to 1 file.");
    halter.press("\u{1b}[B");
    halter.press_until("\r", || scratch.record().contains("rewind_started"));
    halter
        .written
        .wait_for_a_row("You switched from example-model-1 to example-model-2.");
    assert!(!made.exists());
    // The prompt is back in the writing area, so the send key alone sends it. It counts once it
    // was let go for a moment.
    halter.press_every(RETURN_PAUSE, "\r", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = server.requests();
    let again = &requests[2].body;
    assert_eq!(again["model"], "example-model-2");
    let messages = again["messages"].to_string();
    assert!(messages.contains("make a file"), "{messages}");
    assert!(!messages.contains("The file is made"), "{messages}");
}

#[test]
fn a_changed_model_goes_on_with_the_copy_of_the_workspace_that_the_first_one_began() {
    let make = |name: &str| tool_call(name, "shell", &json!({"command": format!("echo > {name}")}));
    let server = ModelServer::start(vec![
        make("one"),
        text("The file is made."),
        make("two"),
        text("The file is made."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let mut halter = start(&scratch, &[], &[OTHER_KEY]);
    halter.press("make a file\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    save_another_model(&scratch, true);
    halter.press("/model example-model-2\r");
    keep_the_conversation(&mut halter, "example-model-1", "example-model-2");
    halter.press("make another file\r");
    let ended = || scratch.record().matches("prompt_ended").count();
    halter
        .written
        .wait_until("the second answer", || ended() == 2);

    // Each copy has a name of its own there.
    let copies = Command::new("git")
        .arg("--git-dir")
        .arg(store(&scratch))
        .args(["for-each-ref", "refs/programs"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output();
    let copies = String::from_utf8(copies.unwrap().stdout).unwrap();
    assert_eq!(copies.lines().count(), 1, "{copies}");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_new_session_that_changes_its_model_at_once_still_says_that_it_is_new() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    let mut halter = start(&scratch, &[], &[OTHER_KEY]);
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.press("/new\r");
    halter.written.wait_for_a_row("This is a new session.");
    save_another_model(&scratch, true);

    halter.press("/model example-model-2\r");

    halter.written.wait_for_a_row("│ example-model-2");
    halter.written.wait_for_a_row("This is a new session.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_session_started_with_a_model_flag_keeps_the_profile_file_as_it_is() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::on_disk(&server.base_url);
    keep_a_price_list(&scratch);
    let keys = [("ANTHROPIC_API_KEY", "made-up")];
    let mut halter = start(&scratch, &["--model", "example-model-3"], &keys);
    let before = fs::read_to_string(own_profile(&scratch)).unwrap();

    halter.press("/model\r");
    halter.written.wait_for_a_row("started with --model");
    halter.press("/claude-opus-5-5\r");
    halter.written.wait_for_a_row("│ claude-opus-5-5");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(fs::read_to_string(own_profile(&scratch)).unwrap(), before);
}

// On a Mac the key would go into the Keychain of whoever runs the tests.
#[cfg(target_os = "linux")]
#[test]
fn a_session_whose_key_is_gone_goes_on_once_the_key_is_stored() {
    use crate::stored_keys::{STORED, store_a_key_for};

    let replies = vec![text("The dates are fixed."), text("Nothing to see.")];
    let server = ModelServer::start(replies);
    let scratch = Scratch::on_disk(&server.base_url);
    let ran = output(scratch.run("fix the dates", &[]));
    assert_eq!(ran.status.code(), Some(0), "{}", last_error_line(&ran));

    let id = scratch.session_id();
    let env = [("EXAMPLE_API_KEY", "")];
    let mut halter = OnTerminal::start_with_env(&scratch, &["--resume", &id], &env);
    halter.written.wait_for_a_row("Nothing can be sent yet");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("The dates are fixed.");
    store_a_key_for(&server.base_url, &scratch);
    halter.press("look again\r");
    halter.written.wait_for_a_row("This session can go on now.");
    halter.press("\r");
    let ended = || scratch.record().matches("prompt_ended").count();
    halter
        .written
        .wait_until("the second answer", || ended() == 2);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].body["model"], "example-model-1");
    let key = requests[1].authorization.as_deref();
    assert_eq!(key, Some(format!("Bearer {STORED}").as_str()));
}

#[cfg(target_os = "linux")]
#[test]
fn a_new_session_without_a_key_goes_on_once_the_key_is_stored() {
    use crate::stored_keys::{STORED, store_a_key_for};

    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let env = [("EXAMPLE_API_KEY", "")];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &env);
    halter.written.wait_for_a_row("Nothing can be sent yet");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    store_a_key_for(&server.base_url, &scratch);
    halter.press("fix the dates\r");
    halter.written.wait_for_a_row("This session can go on now.");
    halter.press("\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = server.requests();
    let key = requests[0].authorization.as_deref();
    assert_eq!(key, Some(format!("Bearer {STORED}").as_str()));
}

#[test]
fn a_session_whose_key_is_gone_opens_with_the_models_and_goes_on_with_another() {
    let replies = vec![text("The dates are fixed."), text("Nothing to see.")];
    let server = ModelServer::start(replies);
    let scratch = Scratch::on_disk(&server.base_url);
    let ran = output(scratch.run("fix the dates", &[]));
    assert_eq!(ran.status.code(), Some(0), "{}", last_error_line(&ran));
    let own = own_profile(&scratch);
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::copy(scratch.path().join("profile.toml"), own).unwrap();
    save_another_model(&scratch, true);

    let env = [OTHER_KEY, ("EXAMPLE_API_KEY", "")];
    let id = scratch.session_id();
    let mut halter = OnTerminal::start_with_env(&scratch, &["--resume", &id], &env);
    halter.written.wait_for_a_row("Choose a model");
    halter.written.wait_for_a_row("Nothing can be sent yet");
    halter.press("/model-2\r");
    keep_the_conversation(&mut halter, "example-model-1", "example-model-2");
    halter.press("look again\r");
    let ended = || scratch.record().matches("prompt_ended").count();
    halter
        .written
        .wait_until("the second answer", || ended() == 2);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].body["model"], "example-model-2");
}
