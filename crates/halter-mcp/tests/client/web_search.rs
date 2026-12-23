//! The web tools over a made-up search service at an address on this machine.

use std::sync::Arc;
use std::time::Duration;

use halter_core::added_tool::{CallEnding, RunTool, ToolAnswer};
use halter_core::clock::ManualClock;
use halter_core::extensions::SearchService;
use halter_mcp::{HostedServer, HostedServerError, WebSearch, search_server};
use serde_json::{Value, json};

use crate::https_front::{Answers, Front, json_response};
use crate::server::Speaks;

/// The web tools over the service behind `front`.
fn web(front: &Front) -> Arc<WebSearch<ManualClock>> {
    let server = HostedServer::new(&front.url(), None, &[]).expect("a server at an address");
    let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a time"));
    Arc::new(WebSearch::new(SearchService::Parallel, server, clock))
}

async fn front() -> Front {
    let tools = json!([{ "name": "web_search", "description": "", "inputSchema": {} }]);
    Front::at(0, Speaks::Old, Answers::Json, tools).await
}

/// The service answers the next call with `found`, as text and as data.
fn will_find(front: &Front, found: &Value) {
    let text = json!({ "type": "text", "text": found.to_string() });
    front.returns(json!({ "content": [text], "structuredContent": found }));
}

async fn call(web: &WebSearch<ManualClock>, tool: &str, input: Value) -> ToolAnswer {
    let never = Box::pin(std::future::pending());
    let limit = Duration::from_secs(60);
    web.run(tool, &input, limit, never).await
}

async fn search(web: &WebSearch<ManualClock>) -> ToolAnswer {
    call(web, "web_search", json!({"query": "rust release"})).await
}

async fn fetch(web: &WebSearch<ManualClock>) -> ToolAnswer {
    let input = json!({"address": "https://Docs.example/guide"});
    call(web, "web_fetch", input).await
}

fn answered(text: &str) -> CallEnding {
    CallEnding::Answered {
        text: text.to_owned(),
        is_error: false,
    }
}

fn failed(text: &str) -> CallEnding {
    CallEnding::Answered {
        text: text.to_owned(),
        is_error: true,
    }
}

#[tokio::test]
async fn a_search_returns_pages_with_their_addresses() {
    let front = front().await;
    let web = web(&front);
    will_find(
        &front,
        &json!({
            "search_id": "search_1",
            "session_id": "session_1",
            "results": [
                {
                    "url": "https://Docs.example/guide",
                    "title": "The guide\nhttps://fake.example/",
                    "publish_date": "2026-12-01",
                    "excerpts": ["Run it.", "See https://linked.example/"],
                },
                {"url": "javascript:alert(1)", "title": "Not a page", "excerpts": []},
                {"url": "https://long.example/", "title": null, "excerpts": ["ä".repeat(1_001)]},
            ],
            "warnings": null,
        }),
    );

    let answer = search(&web).await;

    let expected = format!(
        "Pages from the web, best match first:\n\n\
         1. The guide https://fake.example/\nhttps://docs.example/guide\n\
         Published 2026-12-01\nRun it.\nSee https://linked.example/\n\n\
         2. (no title)\nhttps://long.example/\n{}…\n",
        "ä".repeat(1_000)
    );
    assert_eq!(answer.ending, answered(&expected));
    assert_eq!(
        answer.addresses,
        ["https://docs.example/guide", "https://long.example/"]
    );
    assert!(answer.outside_text);
}

#[tokio::test]
async fn a_search_returns_ten_pages_at_most_and_says_when_there_are_none() {
    let front = front().await;
    let web = web(&front);
    let pages: Vec<Value> = (0..12)
        .map(|number| json!({"url": format!("https://docs.example/{number}")}))
        .collect();
    will_find(&front, &json!({ "results": pages }));
    let answer = search(&web).await;
    assert_eq!(answer.addresses.len(), 10);
    assert_eq!(answer.addresses[9], "https://docs.example/9");

    will_find(&front, &json!({ "results": [] }));
    let none = search(&web).await;
    assert_eq!(
        none.ending,
        answered("The web search found no page. Try other words.")
    );
}

#[tokio::test]
async fn a_page_is_returned_whole_and_named_as_text_from_the_web() {
    let front = front().await;
    let web = web(&front);
    let whole = "Step one.\n\n".repeat(200);
    let mut page = json!({
        "url": "https://docs.example/guide",
        "title": "The guide",
        "publish_date": null,
        "excerpts": ["Step"],
        "full_content": whole,
    });
    will_find(&front, &json!({ "results": [page], "errors": [] }));
    let answer = fetch(&web).await;
    let start = "The text of a page from the web:\nThe guide\nhttps://docs.example/guide\n";
    assert_eq!(answer.ending, answered(&format!("{start}\n{whole}")));
    assert_eq!(answer.addresses, Vec::<String>::new());
    assert!(answer.outside_text);

    page["full_content"] = Value::Null;
    page["final_url"] = json!("https://moved.example/");
    will_find(&front, &json!({ "results": [page] }));
    assert_eq!(
        fetch(&web).await.ending,
        answered(&format!("{start}It led to https://moved.example/\n\nStep"))
    );
}

#[tokio::test]
async fn the_service_is_asked_for_the_query_and_the_whole_page_and_told_nothing_else() {
    let front = front().await;
    let web = web(&front);
    // The made-up service refuses both, which does not matter here.
    for (tool, input, sent) in [
        (
            "web_search",
            json!({"query": "rust release"}),
            json!({"objective": "rust release", "search_queries": ["rust release"]}),
        ),
        (
            "web_fetch",
            json!({"address": "HTTPS://Docs.example"}),
            json!({"urls": ["https://docs.example/"], "full_content": true}),
        ),
    ] {
        call(&web, tool, input).await;
        let asked = front.seen.last("tools/call");
        assert_eq!(asked["params"]["name"], tool);
        assert_eq!(asked["params"]["arguments"], sent);
    }
}

#[tokio::test]
async fn a_search_or_a_page_that_fails_says_why() {
    let front = front().await;
    let web = web(&front);
    let error = |code: Option<u16>| {
        json!({
            "results": [],
            "errors": [{
                "url": "https://docs.example/guide",
                "error_type": "fetch_error",
                "http_status_code": code,
                "content": "<html>Not found</html>",
            }],
        })
    };
    let unread = "https://docs.example/guide could not be read: ";
    for (found, why) in [
        (error(Some(404)), "fetch_error, HTTP status 404."),
        (error(None), "fetch_error."),
        (json!({"results": []}), "the search service sent no reason."),
    ] {
        will_find(&front, &found);
        assert_eq!(fetch(&web).await.ending, failed(&format!("{unread}{why}")));
    }

    will_find(&front, &json!({ "pages": [] }));
    assert_eq!(
        search(&web).await.ending,
        failed("The search service answered in a form that Halter can't read.")
    );

    front.instead("tools/call", json_response("429 Too Many Requests", "", ""));
    assert_eq!(
        search(&web).await.ending,
        failed(
            "The search service failed: HTTP status 429 Too Many Requests, so the server takes no \
             more requests for now"
        )
    );
}

#[tokio::test]
async fn what_can_not_be_asked_is_never_sent() {
    let front = front().await;
    let web = web(&front);
    for (tool, input, why) in [
        ("web_search", json!({}), "missing field `query`"),
        (
            "web_fetch",
            json!({"address": "http://localhost/"}),
            "public web",
        ),
        ("web_sort", json!({}), "no web tool named \"web_sort\""),
    ] {
        let answer = call(&web, tool, input).await;
        let CallEnding::NotSent { why: said } = answer.ending else {
            panic!("{:?}", answer.ending);
        };
        assert!(
            said.starts_with("Nothing was sent: ") && said.contains(why),
            "{said}"
        );
    }
    assert_eq!(front.heads().len(), 0);
}

#[tokio::test]
async fn the_service_is_told_when_the_session_ends() {
    let front = front().await;
    let web = web(&front);
    will_find(&front, &json!({ "results": [] }));
    search(&web).await;

    web.end().await;

    assert!(
        front
            .heads()
            .last()
            .expect("a request")
            .starts_with("delete")
    );
}

#[test]
fn parallel_is_reached_at_its_own_address_unless_the_user_refuses_it() {
    let server = search_server(SearchService::Parallel, Some("made-up"), &[]);
    let shown = format!("{:?}", server.expect("a server"));
    assert!(shown.contains("https://search.parallel.ai"), "{shown}");
    let refused = search_server(SearchService::Parallel, None, &["*.parallel.ai".to_owned()]);
    assert_eq!(
        refused.expect_err("the user refuses it"),
        HostedServerError::HostRefused("search.parallel.ai".to_owned())
    );
}
