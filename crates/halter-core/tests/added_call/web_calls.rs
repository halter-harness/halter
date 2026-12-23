//! Halter's own web tools in a session, with a stand-in for the search service.

use halter_core::web_tools::WebTool;

use super::*;

/// The web tool `web`, whose calls `runner` carries out.
fn web_tool(web: WebTool, runner: &Arc<StandIn>) -> AddedTool {
    AddedTool {
        spec: web.spec(),
        server: None,
        web: Some(web),
        ..issue_tool(runner)
    }
}

fn web_tools(runner: &Arc<StandIn>) -> Vec<AddedTool> {
    WebTool::ALL.map(|web| web_tool(web, runner)).to_vec()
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
async fn a_web_tool_that_the_user_switched_off_makes_no_call_until_it_is_on_again() {
    let scratch = Scratch::new();
    let runner = StandIn::answering([text("Found one page")]);
    let search = |id: &str| call(id, "web_search", json!({"query": "rust"}));
    let switch = |word| {
        let tools = WebTool::ALL.map(|web| (web.name().to_owned(), word));
        Command::Change(SessionChange {
            tools: tools.into(),
            ..SessionChange::default()
        })
    };
    let script = model(vec![vec![search("call_1")], vec![], vec![search("call_2")]]);
    let setup = scratch.setup(web_tools(&runner));
    let handle = start(setup, "search".to_owned(), script, None).unwrap();
    handle.commands.send(switch(ToolWord::Off)).await.unwrap();
    let (_, lines) = end(handle).await;

    let (status, said) = &results(&lines)[0];
    assert_eq!(*status, ToolStatus::RefusedByBoundary);
    assert!(said.contains("the user switched the tool web_search off"), "{said}");
    assert_eq!(runner.calls(), []);
}
