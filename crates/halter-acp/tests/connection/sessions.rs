//! Earlier sessions: listed, opened again with or without their conversation, and closed.

use std::sync::atomic::AtomicBool;

use halter_core::approval::Decision;
use halter_core::resume::{ResumeSetup, StoppedSession, reopen};

use super::questions::{
    ask_before_deploys, asking, by_the_editor, decisions, deploying, put_in_words,
};
use super::*;

/// Opens the session an editor names again, on `model`, with a rule to ask before a deploy.
fn reopener(
    scratch: &Arc<Scratch>,
    model: impl ModelClient + Clone + Send + Sync + 'static,
) -> impl Fn(Opening) -> std::future::Ready<Result<OpenedSession, String>> + Send + Sync + 'static {
    let scratch = Arc::clone(scratch);
    move |opening| {
        let id = opening.again.expect("the editor names a session");
        std::future::ready(opened_again(&scratch, &id, opening.editor, model.clone()))
    }
}

fn opened_again(
    scratch: &Scratch,
    id: &str,
    editor: Option<String>,
    model: impl ModelClient + Send + Sync + 'static,
) -> Result<OpenedSession, String> {
    let stopped =
        StoppedSession::open(&scratch.0.join("sessions"), id).map_err(|error| error.to_string())?;
    let earlier = stopped.lines().to_vec();
    let SessionSetup {
        limits,
        halter,
        clock,
        checkpoints,
        ..
    } = setup(scratch, id, scratch.work());
    let setup = ResumeSetup {
        refuses_unreadable: false,
        limits,
        halter,
        clock,
        policy: Policy {
            rules: vec![ask_before_deploys()],
            ..Policy::default()
        },
        when_asked: WhenAsked::Ask,
        environment_names: Vec::new(),
        gate_environment: GateEnvironment::default(),
        os_sandbox: None,
        checkpoints,
        skills: None,
        person: PersonAt::PerhapsEditor(editor.unwrap()),
        decision: None,
        check: None,
        added_tools: Vec::new(),
        hooks: Vec::new(),
    };
    let handle = reopen(stopped, setup, model, None).map_err(|error| error.to_string())?;
    Ok(OpenedSession {
        earlier,
        questions: put_in_words(),
        ..new_session(id, handle)
    })
}

impl Editor {
    /// Asks for the session `s1` with `method`. Returns what is told before the answer, and the
    /// answer.
    async fn open_again(&mut self, scratch: &Scratch, method: &str) -> (Vec<Value>, Value) {
        let params = json!({"sessionId": "s1", "cwd": scratch.work(), "mcpServers": []});
        self.ask(method, params).await
    }
}

/// Cuts the record of `s1` after the first line that `wanted` picks, as a Halter killed right
/// there leaves it.
pub(super) fn cut_after(scratch: &Scratch, wanted: impl Fn(&Entry) -> bool) {
    let last = scratch.entries("s1").iter().position(wanted).unwrap();
    let record = scratch.0.join("sessions/s1/record.jsonl");
    let text = fs::read_to_string(&record).unwrap();
    let kept: String = text.split_inclusive('\n').take(last + 1).collect();
    fs::write(record, kept).unwrap();
}

fn user_words(seq: u64, words: &str) -> Value {
    json!({
        "sessionUpdate": "user_message_chunk", "messageId": format!("user.{seq}"),
        "content": {"type": "text", "text": words},
    })
}

#[tokio::test]
async fn an_editor_that_loads_a_session_gets_what_it_showed_and_one_that_resumes_gets_nothing() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(shell("echo listed")), Ok(done("Done."))]);
    let mut first = editor(&scratch, model);
    first.open(&scratch).await;
    let blocks = json!([
        {"type": "text", "text": "Read "},
        {"type": "resource", "resource": {"uri": "file:///a.md", "text": "made-up notes"}},
    ]);
    let params = json!({"sessionId": "s1", "prompt": blocks});
    let (shown, _) = first.ask("session/prompt", params).await;
    first.leave().await;

    for method in ["session/load", "session/resume"] {
        let model = ScriptedModel::new(vec![Ok(done("More."))]);
        let mut editor = Editor::new(reopener(&scratch, model.clone()), pending());
        editor.greet().await;
        let (told, answer) = editor.open_again(&scratch, method).await;
        assert_eq!(answer["result"], json!({}), "{answer}");
        if method == "session/load" {
            let seq = 1;
            let words = "Read [1]\n\n[1] \"a.md\" at \"file:///a.md\"";
            assert_eq!(told[0], user_words(seq, words));
            assert_eq!(told[1..], without_live_output(shown.clone()));
        } else {
            assert_eq!(told, Vec::<Value>::new());
        }

        // The conversation goes on, whatever the editor was told of it.
        let (told, answer) = editor.ask("session/prompt", prompt("s1", "And?")).await;
        assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
        assert_eq!(told.last().unwrap()["content"]["text"], "More.");
        let sent = format!("{:?}", model.requests()[0].messages);
        assert!(sent.contains("made-up notes"), "{sent}");
        editor.leave().await;
    }
}

#[tokio::test]
async fn a_loaded_conversation_says_how_a_prompt_stopped_early() {
    let scratch = Arc::new(Scratch::new());
    let mut first = editor(
        &scratch,
        ScriptedModel::new(vec![
            Ok(reply(StopReason::OutputLimit, vec![text("It is a l")])),
            Ok(reply(StopReason::OutputLimit, vec![text("It is a l")])),
            Ok(reply(StopReason::OutputLimit, vec![text("It is a l")])),
            Err(ModelFailure::QuotaExhausted),
        ]),
    );
    first.open(&scratch).await;
    let (live, _) = first.ask("session/prompt", prompt("s1", "Tell me.")).await;
    let asked = said("The reply was cut off at the output limit. Asked the model to go on.");
    assert_eq!(live.iter().filter(|told| **told == asked).count(), 2);
    first.ask("session/prompt", prompt("s1", "Go on.")).await;
    first.leave().await;

    let model = ScriptedModel::new(Vec::new());
    let mut editor = Editor::new(reopener(&scratch, model), pending());
    editor.greet().await;
    let (told, _) = editor.open_again(&scratch, "session/load").await;

    assert_eq!(told[4], said("The reply was cut off at its length limit."));
    let failed = told.last().unwrap()["content"]["text"].as_str().unwrap();
    assert!(
        failed.contains("**Halter:** The prompt failed: the model call failed: "),
        "{failed}"
    );
    editor.leave().await;
}

/// Runs a prompt that asks before it deploys, says yes, and cuts the record at the line that
/// `wanted` picks.
async fn deploy_cut_after(scratch: &Arc<Scratch>, wanted: impl Fn(&Entry) -> bool) {
    let mut first = asking(scratch, deploying(1));
    first.open(scratch).await;
    let asked = first.send("session/prompt", prompt("s1", "Deploy.")).await;
    let question = first.question().await;
    first.choose(&question, "allow").await;
    first.answer(asked).await;
    first.leave().await;
    cut_after(scratch, wanted);
}

#[tokio::test]
async fn a_question_left_open_is_asked_again_once_the_prompt_is_carried_on() {
    let scratch = Arc::new(Scratch::new());
    deploy_cut_after(&scratch, |entry| {
        matches!(entry, Entry::ApprovalRequested { .. })
    })
    .await;

    let model = ScriptedModel::new(vec![Ok(done("Deployed."))]);
    let mut editor = Editor::new(reopener(&scratch, model), pending());
    editor.greet().await;
    editor.open_again(&scratch, "session/load").await;
    // No prompt of this editor runs yet, so there is nothing to cancel.
    let nothing_runs = json!({"sessionId": "s1"});
    editor
        .write(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": nothing_runs}))
        .await;
    let waits = editor.next().await["params"]["update"].clone();
    let asked = editor.send("session/prompt", prompt("s1", "Go on.")).await;
    let question = editor.question().await;
    editor.choose(&question, "allow").await;
    let (told, answer) = editor.answer(asked).await;

    assert_eq!(
        waits,
        said(
            "The last prompt was cut off before it was done. Your next message carries on from \
             there. It had a question for you, which Halter then asks again."
        )
    );
    assert_eq!(question["params"]["toolCall"]["toolCallId"], "1.1.call_1");
    assert_eq!(
        question["params"]["toolCall"]["content"][0]["content"]["text"],
        "**May it run, Outside?**\n\n```\necho deploy\n```"
    );
    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(told.last().unwrap()["content"]["text"], "Deployed.");
    editor.leave().await;
    assert_eq!(decisions(&scratch), [by_the_editor(Decision::Allowed)]);
}

#[tokio::test]
async fn a_prompt_is_not_answered_with_the_end_of_the_one_before_it() {
    let scratch = Arc::new(Scratch::new());
    // All of the first prompt is there but the line that says it ended.
    let mut replies = AtomicU32::new(0);
    deploy_cut_after(&scratch, |entry| match entry {
        Entry::AssistantMessage { .. } => replies.fetch_add(1, Ordering::Relaxed) == 1,
        _ => false,
    })
    .await;
    assert_eq!(*replies.get_mut(), 2);

    let model = ScriptedModel::new(vec![Ok(done("Checked."))]);
    let mut editor = Editor::new(reopener(&scratch, model), pending());
    editor.greet().await;
    editor.open_again(&scratch, "session/resume").await;
    let (told, answer) = editor
        .ask("session/prompt", prompt("s1", "Check it."))
        .await;

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(told.last().unwrap(), &message("2.1.1", "Checked."));
    editor.leave().await;
}

#[tokio::test]
async fn a_rewind_that_was_cut_off_is_finished_before_the_conversation_is_shown() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(done("One.")), Ok(done("Two."))]);
    let mut first = editor(&scratch, model);
    first.open(&scratch).await;
    first.ask("session/prompt", prompt("s1", "First.")).await;
    first.ask("session/prompt", prompt("s1", "Second.")).await;
    first.leave().await;
    let second = |entry: &Entry| matches!(entry, Entry::PromptStarted { prompt: 2, .. });
    let target = scratch.entries("s1").iter().position(second).unwrap() - 1;
    // The conversation alone goes back, so the session needs no snapshot.
    let last = scratch.entries("s1").len() - 1;
    let rewind = json!({
        "seq": last + 1, "parent": last, "ts": "2027-01-10T09:00:00.000Z",
        "type": "rewind_started", "target": target, "kind": "conversation",
        "include_interrupted": false, "workspace_before": null,
    });
    let record = scratch.0.join("sessions/s1/record.jsonl");
    let text = fs::read_to_string(&record).unwrap();
    fs::write(&record, format!("{text}{rewind}\n")).unwrap();

    let model = ScriptedModel::new(vec![Ok(done("Other."))]);
    let mut editor = Editor::new(reopener(&scratch, model), pending());
    editor.greet().await;
    let (told, answer) = editor.open_again(&scratch, "session/load").await;

    assert_eq!(answer["result"], json!({}), "{answer}");
    assert_eq!(told, [user_words(1, "First."), message("1.1.1", "One.")]);
    let (told, _) = editor.ask("session/prompt", prompt("s1", "Else.")).await;
    let finished = "A rewind of this session was cut off part way. Halter has now finished it.";
    assert_eq!(told[0], said(finished));
    assert_eq!(told[1]["content"]["text"], "Other.");
    editor.leave().await;
}

#[tokio::test]
async fn a_closed_session_is_tidied_before_the_editor_hears_and_can_be_opened_again() {
    let scratch = Arc::new(Scratch::new());
    let ready = scratch.pipe("ready");
    let model = ScriptedModel::new(vec![Ok(shell(&sleeping_command("started", &ready)))]);
    let tidied = Arc::new(AtomicBool::new(false));
    let (open_new, open_again) = (opener(&scratch, model.clone()), reopener(&scratch, model));
    let told_to_tidy = Arc::clone(&tidied);
    let open = move |opening: Opening| {
        let opened = if opening.again.is_none() {
            open_new(opening)
        } else {
            open_again(opening)
        };
        let tidied = Arc::clone(&told_to_tidy);
        async move {
            let mut opened = opened.await?;
            opened.tidy = Box::pin(async move { tidied.store(true, Ordering::Relaxed) });
            Ok(opened)
        }
    };
    let mut editor = Editor::new(open, pending());
    editor.open(&scratch).await;

    let (_, refused) = editor.open_again(&scratch, "session/load").await;
    assert_eq!(
        refused["error"]["message"],
        "this session is open here already"
    );
    let asked = editor.send("session/prompt", prompt("s1", "Sleep.")).await;
    written(&ready).await;
    assert!(!tidied.load(Ordering::Relaxed));
    let closing = editor
        .send("session/close", json!({"sessionId": "s1"}))
        .await;
    let (_, answer) = editor.answer(asked).await;
    assert_eq!(answer["result"]["stopReason"], "cancelled", "{answer}");
    let (_, answer) = editor.answer(closing).await;
    assert_eq!(answer["result"], json!({}), "{answer}");
    assert!(tidied.load(Ordering::Relaxed));
    assert_eq!(scratch.last_end("s1"), Some(EndReason::Cancelled));

    for (method, params) in [
        ("session/prompt", prompt("s1", "Hello?")),
        ("session/close", json!({"sessionId": "s1"})),
    ] {
        let (_, refused) = editor.ask(method, params).await;
        assert_eq!(
            refused["error"]["message"],
            "this connection has no such session"
        );
    }
    let (told, answer) = editor.open_again(&scratch, "session/load").await;
    assert_eq!(answer["result"], json!({}), "{answer}");
    assert_eq!(told[0], user_words(1, "Sleep."));
    editor.leave().await;
}

#[tokio::test]
async fn the_users_sessions_are_listed_with_a_title_and_their_folder() {
    let list = |folder: Option<PathBuf>| {
        let session = EarlierSession {
            id: "s7".to_owned(),
            workspace: folder.unwrap_or_else(|| PathBuf::from("/work/any")),
            prompt: "fix the uploader\nand test it".to_owned(),
            last_used: "2027-01-10T09:00:00Z".parse().unwrap(),
        };
        std::future::ready(Ok(vec![session]))
    };
    let open = |_| std::future::ready(Err("nothing is opened here".to_owned()));
    let mut editor = Editor::connected(open, list, pending(), clock());
    editor.greet().await;

    for (params, folder) in [
        (json!({}), "/work/any"),
        (json!({"cwd": "/work/shop"}), "/work/shop"),
    ] {
        let (_, answer) = editor.ask("session/list", params).await;
        assert_eq!(
            answer["result"],
            json!({"sessions": [{
                "sessionId": "s7", "cwd": folder, "title": "fix the uploader",
                "updatedAt": "2027-01-10T09:00:00Z",
            }]})
        );
    }
    for (params, problem) in [
        (json!({"cwd": "shop"}), "cwd must be an absolute path"),
        (
            json!({"cursor": "2"}),
            "there is no further page: every session was in the first one",
        ),
    ] {
        let (_, answer) = editor.ask("session/list", params).await;
        assert_eq!(answer["error"]["message"], problem);
    }
    editor.leave().await;
}
