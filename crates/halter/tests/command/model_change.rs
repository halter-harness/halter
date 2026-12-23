//! A session on the screen that goes on with another model.

use std::fs;

use halter_core::event::Entry;
use serde_json::json;

use crate::mcp_servers::results;
use crate::model_server::{ModelServer, Reply, text, tool_call};
use crate::scratch::Scratch;
use crate::screen::{Last, OnTerminal, wait_for_the_prompts_end};

const OTHER_KEY: (&str, &str) = ("OTHER_API_KEY", "made-up-other-key");

/// Makes `example-model-2` the model of new sessions, with a key of its own and `prices`.
fn save_another_model(scratch: &Scratch, prices: bool) {
    let path = scratch.path().join("profile.toml");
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

fn start(scratch: &Scratch, flags: &[&str], env: &[(&str, &str)]) -> OnTerminal {
    let profile = scratch.path().join("profile.toml");
    let mut all = vec!["--profile", profile.to_str().unwrap()];
    all.extend_from_slice(flags);
    let mut halter = OnTerminal::start_with_env(scratch, &all, env);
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
    halter.written.wait_for_a_row("ANTHROPIC_API_KEY");
    halter.press("\u{1b}[B\r");
    halter
        .written
        .wait_for_a_row("You switched from example-model-1 to example-model-2.");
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
    let here = ModelServer::start(vec![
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
    halter.written.wait_for_a_row("Chosen with /model.");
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
