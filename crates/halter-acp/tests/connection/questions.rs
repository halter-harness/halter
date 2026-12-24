//! What a session asks, put to the editor's user, and what each kind of answer does.

use halter_acp::{AskedQuestion, CallableSkill, QuestionPart, QuestionWords};
use halter_core::approval::{DecidedBy, Decision};
use halter_core::policy::{PolicyRule, SourcedRule};

use super::*;

/// An editor whose sessions ask before `echo deploy`.
pub(crate) fn asking(scratch: &Arc<Scratch>, model: ScriptedModel) -> Editor {
    let scratch = Arc::clone(scratch);
    let open = move |opening: Opening| {
        let mut setup = setup(&scratch, "s1", opening.workspace);
        setup.when_asked = WhenAsked::Ask;
        setup.person = PersonAt::PerhapsEditor(opening.editor.unwrap());
        setup.policy.rules = vec![ask_before_deploys()];
        let handle = open(setup, model.clone(), None).unwrap();
        std::future::ready(Ok(OpenedSession {
            questions: put_in_words(),
            ..new_session("s1", handle)
        }))
    };
    Editor::new(open, pending())
}

/// A rule of the user's to ask before `echo deploy`.
pub(crate) fn ask_before_deploys() -> SourcedRule {
    SourcedRule {
        rule: PolicyRule::Ask(vec!["echo".to_owned(), "deploy".to_owned()]),
        from: PathBuf::from("/home/example/.halter/policy.toml"),
    }
}

/// Puts a question in short words, and says what answer was taken in.
pub(crate) fn put_in_words() -> Questions {
    Questions {
        when_asked: WhenAsked::Ask,
        certain_person: false,
        words: in_words,
        answered: Box::new(|_, decision| {
            let said = format!("Taken in: {decision:?}.");
            Box::pin(std::future::ready(Some(said)))
        }),
    }
}

fn in_words(asked: &AskedQuestion) -> QuestionWords {
    let boundary = asked.boundary.as_ref().unwrap();
    QuestionWords {
        first_line: format!("May it run, {:?}?", boundary.sandbox),
        parts: vec![QuestionPart::Lines(asked.called_with.clone())],
        allow: "Run it".to_owned(),
        refuse: "Don't".to_owned(),
    }
}

/// `deploys` calls to `echo deploy`, one in each reply, and then the last words.
pub(crate) fn deploying(deploys: usize) -> ScriptedModel {
    let deploys = (0..deploys).map(|_| Ok(shell("echo deploy")));
    ScriptedModel::new(deploys.chain([Ok(done("Done."))]).collect())
}

impl Editor {
    /// Reads up to the next request to ask the user, and returns it.
    pub(crate) async fn question(&mut self) -> Value {
        loop {
            let message = self.next().await;
            if message["method"] == "session/request_permission" {
                return message;
            }
            assert_eq!(message["method"], "session/update", "{message}");
        }
    }

    /// Answers `question` with `result`.
    async fn answer_question(&mut self, question: &Value, result: Value) {
        self.write(json!({"jsonrpc": "2.0", "id": question["id"], "result": result}))
            .await;
    }

    pub(crate) async fn choose(&mut self, question: &Value, option: &str) {
        let outcome = json!({"outcome": {"outcome": "selected", "optionId": option}});
        self.answer_question(question, outcome).await;
    }
}

/// Who decided what in the session, with the editor each answer came through.
pub(crate) fn decisions(scratch: &Scratch) -> Vec<(Decision, DecidedBy, Option<String>)> {
    let decided = |entry| match entry {
        Entry::ApprovalDecided {
            decision,
            decided_by,
            editor,
            ..
        } => Some((decision, decided_by, editor)),
        _ => None,
    };
    scratch
        .entries("s1")
        .into_iter()
        .filter_map(decided)
        .collect()
}

pub(crate) fn by_the_editor(decision: Decision) -> (Decision, DecidedBy, Option<String>) {
    let name = "Example Editor 1.2".to_owned();
    (decision, DecidedBy::Editor, Some(name))
}

#[tokio::test]
async fn the_editor_asks_its_user_and_the_record_names_it_with_each_answer() {
    let scratch = Arc::new(Scratch::new());
    let mut editor = asking(&scratch, deploying(2));
    editor.open(&scratch).await;
    let asked = editor.send("session/prompt", prompt("s1", "Deploy.")).await;

    let first = editor.question().await;
    assert_eq!(first["params"]["sessionId"], "s1");
    assert_eq!(first["params"]["toolCall"]["toolCallId"], "1.1.call_1");
    assert_eq!(
        first["params"]["toolCall"]["content"][0]["content"]["text"],
        "**May it run, Outside?**\n\n```\necho deploy\n```"
    );
    editor.choose(&first, "allow").await;
    // The second call has the first one's id, and its own question.
    let second = editor.question().await;
    assert_eq!(second["params"]["toolCall"]["toolCallId"], "1.2.call_1");
    editor.choose(&second, "refuse").await;
    let (updates, answer) = editor.answer(asked).await;

    assert_eq!(answer["result"]["stopReason"], "end_turn", "{answer}");
    assert_eq!(updates[0], said("Taken in: Refused."));
    editor.leave().await;
    assert_eq!(
        decisions(&scratch),
        [
            by_the_editor(Decision::Allowed),
            by_the_editor(Decision::Refused)
        ]
    );
}

/// Writes down when it begins and, once it is dropped, when it ends.
struct Noted(Arc<Mutex<Vec<&'static str>>>);

impl Drop for Noted {
    fn drop(&mut self) {
        self.0.lock().unwrap().push("ends");
    }
}

#[tokio::test]
async fn a_session_is_at_work_but_for_the_time_a_question_waits() {
    let scratch = Arc::new(Scratch::new());
    let noted = Arc::new(Mutex::new(Vec::new()));
    let folder = Arc::clone(&scratch);
    let kept = Arc::clone(&noted);
    let open = move |opening: Opening| {
        let mut setup = setup(&folder, "s1", opening.workspace);
        setup.when_asked = WhenAsked::Ask;
        setup.person = PersonAt::PerhapsEditor(opening.editor.unwrap());
        setup.policy.rules = vec![ask_before_deploys()];
        let handle = open(setup, deploying(1), None).unwrap();
        let log = Arc::clone(&kept);
        std::future::ready(Ok(OpenedSession {
            questions: put_in_words(),
            at_work: Box::new(move || {
                log.lock().unwrap().push("begins");
                Box::new(Noted(Arc::clone(&log)))
            }),
            ..new_session("s1", handle)
        }))
    };
    let mut editor = Editor::new(open, pending());
    editor.open(&scratch).await;
    assert!(noted.lock().unwrap().is_empty());
    let asked = editor.send("session/prompt", prompt("s1", "Deploy.")).await;
    let question = editor.question().await;
    editor.choose(&question, "allow").await;
    editor.answer(asked).await;
    let expected = ["begins", "ends", "begins", "ends"];
    assert_eq!(*noted.lock().unwrap(), expected);
    editor.leave().await;
}

#[tokio::test]
async fn anything_but_the_answer_that_allows_is_a_no() {
    let scratch = Arc::new(Scratch::new());
    let mut editor = asking(&scratch, deploying(3));
    editor.open(&scratch).await;
    let asked = editor.send("session/prompt", prompt("s1", "Deploy.")).await;

    let question = editor.question().await;
    editor.choose(&question, "allow_always").await;
    let question = editor.question().await;
    let closed = json!({"outcome": {"outcome": "cancelled"}});
    editor.answer_question(&question, closed).await;
    let question = editor.question().await;
    let error = json!({"code": -32601, "message": "Method not found"});
    editor
        .write(json!({"jsonrpc": "2.0", "id": question["id"], "error": error}))
        .await;
    let (updates, _) = editor.answer(asked).await;

    // The user picked neither answer, so none is taken in.
    let taken_in = |update: &&Value| update.to_string().contains("Taken in");
    assert_eq!(updates.iter().find(taken_in), None);
    let told = updates[0]["content"]["text"].as_str().unwrap();
    assert!(
        told.contains("could not ask you about this, so the answer is no: Method not found"),
        "{told}"
    );
    editor.leave().await;
    assert_eq!(
        decisions(&scratch),
        [Decision::Refused; 3].map(by_the_editor)
    );
}

#[tokio::test]
async fn an_editor_that_never_answers_can_still_cancel_or_leave() {
    for leaves in [false, true] {
        let scratch = Arc::new(Scratch::new());
        let mut editor = asking(&scratch, deploying(1));
        editor.open(&scratch).await;
        let asked = editor.send("session/prompt", prompt("s1", "Deploy.")).await;
        let question = editor.question().await;

        if !leaves {
            editor
                .write(json!({
                    "jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"},
                }))
                .await;
            // The question is taken back before the prompt ends.
            let taken_back = editor.next().await;
            assert_eq!(taken_back["method"], "$/cancel_request", "{taken_back}");
            assert_eq!(taken_back["params"]["requestId"], question["id"]);
            let (_, answer) = editor.answer(asked).await;
            assert_eq!(answer["result"]["stopReason"], "cancelled", "{answer}");
            // An answer that comes too late changes nothing.
            editor.choose(&question, "allow").await;
        }
        editor.leave().await;

        assert_eq!(
            decisions(&scratch),
            [(Decision::Refused, DecidedBy::Cancel, None)]
        );
        assert_eq!(scratch.last_end("s1"), Some(EndReason::Cancelled));
    }
}

#[tokio::test]
async fn the_editor_lists_the_skills_and_a_prompt_that_names_one_calls_it() {
    let scratch = Arc::new(Scratch::new());
    let model = ScriptedModel::new(vec![Ok(done("Done."))]);
    let open = opener(&scratch, model.clone());
    let with_a_skill = move |opening| {
        let opened = open(opening);
        async move {
            let mut session = opened.await?;
            session.skills.push(CallableSkill {
                name: "pdf".to_owned(),
                description: "Fills in forms.".to_owned(),
                instructions: "Run fill.py.".to_owned(),
            });
            Ok(session)
        }
    };
    let mut editor = Editor::new(with_a_skill, pending());
    editor.open(&scratch).await;

    let (updates, _) = editor
        .ask("session/prompt", prompt("s1", "/pdf fill in a.pdf"))
        .await;

    assert_eq!(
        updates[0],
        json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": [{
                "name": "pdf", "description": "Fills in forms.",
                "input": {"hint": "what to use it for"},
            }],
        })
    );
    let sent = format!("{:?}", model.requests()[0].messages);
    assert!(sent.contains("/pdf fill in a.pdf"), "{sent}");
    assert!(sent.contains("Run fill.py."), "{sent}");
    editor.leave().await;
}
