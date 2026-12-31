//! Halter's own web tools in a session, with a stand-in for the search service.

use halter_core::approval::{Decision, Finding, Question};
use halter_core::resume::{ResumeDecision, reopen};
use halter_core::reviewer::Fallback;
use halter_core::session::SessionError;
use halter_core::web_tools::WebTool;

use super::tool_questions::{carry_on_with, findings, question, reviewer, steps};
use super::*;

/// The web tool `web`, whose calls `runner` carries out.
fn web_tool(web: WebTool, runner: &Arc<StandIn>) -> AddedTool {
    AddedTool {
        spec: web.spec(),
        server: None,
        own: Some(OwnTool::Web(web)),
        ..issue_tool(runner)
    }
}

fn web_tools(runner: &Arc<StandIn>) -> Vec<AddedTool> {
    WebTool::ALL.map(|web| web_tool(web, runner)).to_vec()
}

/// The web tools of a session whose user has not said yet whether the search is on.
fn not_chosen(runner: &Arc<StandIn>) -> Vec<AddedTool> {
    let ask = |tool| AddedTool {
        word: ToolWord::Ask,
        ..tool
    };
    web_tools(runner).into_iter().map(ask).collect()
}

fn search(id: &str) -> Block {
    call(id, "web_search", json!({"query": "rust"}))
}

fn decide(call_id: &str, decision: Decision) -> Command {
    Command::Decide {
        call_id: call_id.to_owned(),
        decision,
    }
}

fn fetch(id: &str, address: &str) -> Block {
    call(id, "web_fetch", json!({ "address": address }))
}

#[tokio::test]
async fn a_page_opens_only_once_a_search_returned_its_address_also_after_a_resume() {
    let scratch = Scratch::new();
    let found = ToolAnswer {
        addresses: vec!["https://found.example/a".to_owned()],
        ..text("Found one page, which links to https://linked.example/")
    };
    let runner = StandIn::answering([found, text("The page")]);
    let script = vec![
        vec![
            fetch("call_1", "https://found.example/a"),
            call("call_2", "web_search", json!({"query": "rust"})),
        ],
        vec![
            fetch("call_3", "https://found.example/a"),
            fetch("call_4", "https://linked.example/"),
        ],
    ];

    let (lines, _) = run(scratch.setup(web_tools(&runner)), script).await;

    let statuses: Vec<ToolStatus> = results(&lines).iter().map(|(status, _)| *status).collect();
    let refused = ToolStatus::RefusedByBoundary;
    let done = ToolStatus::Completed;
    assert_eq!(statuses, [refused, done, done, refused]);
    let sent: Vec<String> = runner.calls().into_iter().map(|(name, ..)| name).collect();
    assert_eq!(sent, ["web_search", "web_fetch"]);

    let again = StandIn::answering([text("The page")]);
    let calls = vec![
        fetch("call_5", "https://found.example/a"),
        fetch("call_6", "https://linked.example/"),
    ];
    let setup = scratch.resume_setup(web_tools(&again));
    let prompt = Some("Read it again".to_owned());
    let handle = resume(scratch.stopped(), setup, prompt, model(vec![calls]), None).unwrap();
    let (_, lines) = end(handle).await;
    assert_eq!(results(&lines)[0].0, done);
    assert_eq!(results(&lines)[1].0, refused);
}

#[tokio::test]
async fn a_search_cut_off_by_a_kill_may_have_been_sent_and_is_not_sent_again() {
    let scratch = Scratch::new();
    let setup = scratch.setup(web_tools(&StandIn::answering([text("Found one page")])));
    run(setup, vec![vec![search("call_1")]]).await;
    scratch.cut_after("tool_call_started");
    let again = StandIn::answering([]);

    let setup = scratch.resume_setup(web_tools(&again));
    let handle = resume(scratch.stopped(), setup, None, model(Vec::new()), None).unwrap();
    let (ended, lines) = end(handle).await;

    assert_eq!(ended, EndReason::Completed);
    let told = format!("Halter stopped while this call ran. {MAY_HAVE_BEEN_DONE}");
    assert_eq!(results(&lines), [(ToolStatus::Unknown, told)]);
    assert_eq!(again.calls(), []);
}

#[tokio::test]
async fn a_query_or_an_address_with_a_credential_is_never_sent() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([]);
    let calls = vec![
        call(
            "call_1",
            "web_search",
            json!({ "query": format!("who has {TOKEN}") }),
        ),
        fetch("call_2", &format!("https://found.example/?key={TOKEN}")),
    ];

    let (lines, _) = run(scratch.setup(web_tools(&runner)), vec![calls]).await;

    for (status, text) in results(&lines) {
        assert_eq!(status, ToolStatus::RefusedByBoundary);
        assert!(text.contains("the value of a credential"), "{text}");
    }
    assert_eq!(runner.calls(), []);
}

#[tokio::test]
async fn an_address_that_nobody_gave_opens_only_when_the_person_says_so() {
    let address = "https://linked.example/a?b=c";
    for (decision, sent) in [(Decision::Allowed, 1), (Decision::Refused, 0)] {
        let scratch = Scratch::new();
        let runner = StandIn::answering([text("The page")]);
        let setup = SessionSetup {
            when_asked: WhenAsked::Ask,
            ..scratch.setup(web_tools(&runner))
        };
        let model = model(vec![vec![fetch("call_1", address)]]);
        let mut handle = start(setup, "read it".to_owned(), model, None).unwrap();

        let Entry::ApprovalRequested {
            question: asked, ..
        } = question(&mut handle).await
        else {
            panic!("the line asks");
        };
        assert_eq!(runner.calls(), []);
        handle
            .commands
            .send(decide("call_1", decision))
            .await
            .unwrap();
        let (ended, _) = end(handle).await;

        assert_eq!(
            asked,
            Question::ToolCall {
                name: "web_fetch".to_owned(),
                server: None,
                findings: vec![Finding::AddressNotGiven],
            }
        );
        assert_eq!(ended, EndReason::Completed);
        assert_eq!(runner.calls().len(), sent);
    }
}

#[tokio::test]
async fn an_address_that_nobody_gave_is_refused_where_no_person_answers_at_once() {
    for (when_asked, reviewer) in [
        (WhenAsked::Allow, None),
        (WhenAsked::Refuse, None),
        (WhenAsked::Wait, None),
        (WhenAsked::Review, Some(reviewer(Fallback::Refuse))),
        (WhenAsked::Review, Some(reviewer(Fallback::Wait))),
    ] {
        let scratch = Scratch::new();
        let runner = StandIn::answering([]);
        let setup = SessionSetup {
            when_asked,
            ..scratch.setup(web_tools(&runner))
        };
        let model = model(vec![vec![fetch("call_1", "https://linked.example/")]]);
        let handle = start(setup, "read it".to_owned(), model, reviewer).unwrap();
        let (_, lines) = end(handle).await;

        assert_eq!(steps(&lines), ["RefusedByBoundary"], "{when_asked:?}");
        let text = &results(&lines)[0].1;
        assert!(text.contains("only when the user wrote it"), "{text}");
    }
}

#[tokio::test]
async fn an_editor_is_asked_about_an_address_only_when_a_person_answers_there() {
    let name = "Example Editor 1.2".to_owned();
    for (person, asks) in [
        (PersonAt::Editor(name.clone()), true),
        (PersonAt::PerhapsEditor(name), false),
    ] {
        let scratch = Scratch::new();
        let runner = StandIn::answering([]);
        let setup = SessionSetup {
            when_asked: WhenAsked::Ask,
            person: person.clone(),
            ..scratch.setup(web_tools(&runner))
        };
        let model = model(vec![vec![fetch("call_1", "https://linked.example/")]]);
        let mut handle = open(setup, model, None).unwrap();
        let message = Command::Message("read it".to_owned());
        handle.commands.send(message).await.unwrap();

        let asked = within_3_seconds(async {
            loop {
                match handle.events.recv().await {
                    Some(Event::Recorded(line)) => match line.entry {
                        Entry::ApprovalRequested { .. } => return true,
                        Entry::PromptEnded { .. } => return false,
                        _ => {}
                    },
                    Some(_) => {}
                    None => panic!("the session ended before its prompt"),
                }
            }
        })
        .await;
        handle.commands.send(Command::Close).await.unwrap();
        within_3_seconds(async { while handle.events.recv().await.is_some() {} }).await;
        handle.finish().await.unwrap();

        assert_eq!(asked, asks, "{person:?}");
        assert_eq!(runner.calls(), []);
    }
}

#[tokio::test]
async fn the_first_search_asks_whether_it_is_on_and_the_answer_holds_for_the_session() {
    for (decision, after, later) in [
        (
            Decision::Allowed,
            vec![
                "Allowed by Person",
                "started",
                "Completed",
                "started",
                "Completed",
            ],
            ToolStatus::Completed,
        ),
        (
            Decision::Refused,
            vec![
                "Refused by Person",
                "RefusedByBoundary",
                "RefusedByBoundary",
            ],
            ToolStatus::RefusedByBoundary,
        ),
    ] {
        let scratch = Scratch::new();
        let runner = StandIn::answering([text("Ten pages"), text("Ten pages")]);
        let setup = SessionSetup {
            when_asked: WhenAsked::Ask,
            ..scratch.setup(not_chosen(&runner))
        };
        let calls = model(vec![vec![search("call_1")], vec![search("call_2")]]);
        let mut handle = start(setup, "look".to_owned(), calls, None).unwrap();
        question(&mut handle).await;
        assert_eq!(runner.calls(), []);
        handle
            .commands
            .send(decide("call_1", decision))
            .await
            .unwrap();
        let (_, lines) = end(handle).await;
        assert_eq!(steps(&lines), after);

        // The same holds once the session is opened again.
        let runner = StandIn::answering([text("Ten pages")]);
        let setup = scratch.resume_setup(not_chosen(&runner));
        let prompt = Some("look again".to_owned());
        let calls = model(vec![vec![search("call_3")]]);
        let handle = resume(scratch.stopped(), setup, prompt, calls, None).unwrap();
        let (_, lines) = end(handle).await;
        assert_eq!(findings(&lines), Vec::<Vec<Finding>>::new());
        assert_eq!(results(&lines)[0].0, later);
    }
}

#[tokio::test]
async fn an_address_that_nobody_gave_never_shares_a_question_with_the_search() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([]);
    let setup = SessionSetup {
        when_asked: WhenAsked::Ask,
        ..scratch.setup(not_chosen(&runner))
    };
    let calls = vec![vec![fetch("call_1", "https://linked.example/")]];

    let (lines, _) = run(setup, calls).await;

    assert_eq!(steps(&lines), ["RefusedByBoundary"]);
}

#[tokio::test]
async fn in_bypass_an_address_that_nobody_gave_opens_with_the_search_not_chosen_too() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("The page")]);
    let setup = SessionSetup {
        when_asked: WhenAsked::Bypass,
        ..scratch.setup(not_chosen(&runner))
    };
    let calls = vec![vec![fetch("call_1", "https://linked.example/")]];

    let (lines, _) = run(setup, calls).await;

    let expected = ["asked", "Allowed by BypassSetting", "started", "Completed"];
    assert_eq!(steps(&lines), expected);
}

/// The bytes of a record that ends with an open question about `asked`, a call to one of `tools`.
async fn record_waiting_on(scratch: &Scratch, tools: Vec<AddedTool>, asked: Block) -> Vec<u8> {
    let setup = SessionSetup {
        when_asked: WhenAsked::Ask,
        ..scratch.setup(tools)
    };
    let model = model(vec![vec![asked]]);
    let mut handle = start(setup, "read it".to_owned(), model, None).unwrap();
    question(&mut handle).await;
    let record = std::fs::read(scratch.record()).unwrap();
    handle
        .commands
        .send(decide("call_1", Decision::Refused))
        .await
        .unwrap();
    end(handle).await;
    record
}

#[tokio::test]
async fn only_the_users_own_yes_on_a_resume_sends_what_was_asked_about() {
    let nobody = StandIn::answering([]);
    let address = fetch("call_1", "https://linked.example/");
    for (tools, asked) in [
        (web_tools as fn(&Arc<StandIn>) -> Vec<AddedTool>, address),
        (not_chosen, search("call_1")),
    ] {
        let scratch = Scratch::new();
        let waiting = record_waiting_on(&scratch, tools(&nobody), asked).await;

        let runner = StandIn::answering([text("The page")]);
        let setup = ResumeSetup {
            decision: Some(ResumeDecision {
                call_id: "call_1".to_owned(),
                decision: Decision::Allowed,
            }),
            ..scratch.resume_setup(tools(&runner))
        };
        std::fs::write(scratch.record(), &waiting).unwrap();
        end(resume(scratch.stopped(), setup, None, model(Vec::new()), None).unwrap()).await;
        assert_eq!(
            steps(scratch.stopped().lines()),
            ["asked", "Allowed by ResumeFlag", "started", "Completed"]
        );
    }

    let scratch = Scratch::new();
    let asked = fetch("call_1", "https://linked.example/");
    let waiting = record_waiting_on(&scratch, web_tools(&nobody), asked).await;
    let setup = ResumeSetup {
        when_asked: WhenAsked::Allow,
        ..scratch.resume_setup(web_tools(&nobody))
    };
    std::fs::write(scratch.record(), &waiting).unwrap();
    end(resume(scratch.stopped(), setup, None, model(Vec::new()), None).unwrap()).await;
    assert_eq!(
        steps(scratch.stopped().lines()),
        ["asked", "Allowed by AllowSetting", "RefusedByBoundary"]
    );
}

#[tokio::test]
async fn in_bypass_an_address_nobody_gave_and_a_search_nobody_chose_run_whoever_is_there() {
    let nobody = StandIn::answering([]);
    for person in [
        PersonAt::Terminal,
        PersonAt::PerhapsEditor("Example Editor".to_owned()),
    ] {
        for (tools, asked) in [
            (
                web_tools as fn(&Arc<StandIn>) -> Vec<AddedTool>,
                fetch("call_1", "https://linked.example/"),
            ),
            (not_chosen, search("call_1")),
        ] {
            let scratch = Scratch::new();
            let waiting = record_waiting_on(&scratch, tools(&nobody), asked).await;
            std::fs::write(scratch.record(), &waiting).unwrap();
            let runner = StandIn::answering([text("The page")]);
            let setup = ResumeSetup {
                when_asked: WhenAsked::Bypass,
                person: person.clone(),
                ..scratch.resume_setup(tools(&runner))
            };
            let handle = reopen(scratch.stopped(), setup, model(Vec::new()), None).unwrap();
            carry_on_with(handle, Decision::Refused).await;
            let steps = steps(scratch.stopped().lines());
            assert_eq!(steps[..2], ["asked", "Allowed by BypassSetting"]);
            assert_eq!(steps[steps.len() - 2..], ["started", "Completed"]);
        }
    }
}

#[tokio::test]
async fn an_editor_that_may_say_yes_by_itself_cannot_answer_a_question_that_was_left_for_a_person()
{
    let nobody = StandIn::answering([]);
    let editor = || "Example Editor".to_owned();
    for (tools, asked) in [
        (
            web_tools as fn(&Arc<StandIn>) -> Vec<AddedTool>,
            fetch("call_1", "https://linked.example/"),
        ),
        (not_chosen, search("call_1")),
    ] {
        let scratch = Scratch::new();
        let waiting = record_waiting_on(&scratch, tools(&nobody), asked).await;
        for (person, expected) in [
            (
                PersonAt::PerhapsEditor(editor()),
                &["asked", "Refused by RefuseSetting", "RefusedByBoundary"][..],
            ),
            (
                PersonAt::Editor(editor()),
                &["asked", "Allowed by Editor", "started", "Completed"],
            ),
        ] {
            std::fs::write(scratch.record(), &waiting).unwrap();
            let runner = StandIn::answering([text("The page")]);
            let setup = ResumeSetup {
                when_asked: WhenAsked::Ask,
                person,
                ..scratch.resume_setup(tools(&runner))
            };
            let handle = reopen(scratch.stopped(), setup, model(Vec::new()), None).unwrap();
            carry_on_with(handle, Decision::Allowed).await;
            assert_eq!(steps(scratch.stopped().lines()), expected);
        }
    }
}

#[tokio::test]
async fn a_search_a_setting_allowed_before_a_kill_asks_the_person_after_it() {
    let scratch = Scratch::new();
    let nobody = StandIn::answering([]);
    let mut waiting = record_waiting_on(&scratch, not_chosen(&nobody), search("call_1")).await;
    let whole = std::fs::read_to_string(scratch.record()).unwrap();
    let decision = whole
        .lines()
        .find(|line| line.contains("approval_decided"))
        .unwrap()
        .replace("\"refused\"", "\"allowed\"")
        .replace("\"person\"", "\"allow_setting\"");
    waiting.extend_from_slice(format!("{decision}\n").as_bytes());
    std::fs::write(scratch.record(), &waiting).unwrap();

    let setup = ResumeSetup {
        when_asked: WhenAsked::Wait,
        ..scratch.resume_setup(not_chosen(&nobody))
    };
    let resumed = resume(scratch.stopped(), setup, None, model(Vec::new()), None);
    let ended = within_3_seconds(resumed.unwrap().finish()).await;

    assert!(matches!(
        ended,
        Err(SessionError::WaitingForDecision { .. })
    ));
    assert_eq!(
        steps(scratch.stopped().lines()),
        ["asked", "Allowed by AllowSetting", "asked"]
    );
}

#[tokio::test]
async fn the_search_switched_in_the_open_session_is_on_or_off_from_the_next_call_and_not_asked_about()
 {
    for (word, expected) in [
        (ToolWord::Read, &["started", "Completed"][..]),
        (ToolWord::Off, &["RefusedByBoundary"]),
    ] {
        for tools in [web_tools, not_chosen] {
            let scratch = Scratch::new();
            let runner = StandIn::answering([text("Ten pages")]);
            let setup = SessionSetup {
                when_asked: WhenAsked::Ask,
                ..scratch.setup(tools(&runner))
            };
            let calls = model(vec![vec![search("call_1")]]);
            let handle = start(setup, "look".to_owned(), calls, None).unwrap();
            let words = WebTool::ALL.map(|web| (web.name().to_owned(), word));
            let switch = Command::Change(SessionChange {
                tools: words.into(),
                ..SessionChange::default()
            });
            handle.commands.send(switch).await.unwrap();
            let (_, lines) = end(handle).await;

            assert_eq!(steps(&lines), expected, "{word:?}");

            // The same holds once the session is opened again without a word of the policy file.
            let runner = StandIn::answering([text("Ten pages")]);
            let setup = scratch.resume_setup(not_chosen(&runner));
            let calls = model(vec![vec![search("call_2")]]);
            let prompt = Some("look again".to_owned());
            let handle = resume(scratch.stopped(), setup, prompt, calls, None).unwrap();
            let (_, lines) = end(handle).await;
            assert_eq!(steps(&lines), expected, "{word:?}");
        }
    }
}
