//! Tests of the one start that shows the user what tools a server has.

use std::time::Duration;

use halter_core::clock::ManualClock;
use halter_core::pins::Opening;
use halter_mcp::{HostedServer, NoOffer, NotStarted, first_look};
use serde_json::{Value, json};

use crate::https_front::{Answers, Front, json_response};
use crate::life::{Start, Starter, offered};
use crate::server::Speaks;

/// Looks at a server that starts in these ways, one after the other.
async fn look(
    starts: impl IntoIterator<Item = Start>,
) -> (Starter, Result<halter_mcp::Offer, NoOffer>) {
    let starter = Starter::default();
    starter.told().starts.extend(starts);
    let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a time"));
    let looked = first_look(&starter, &clock).await;
    (starter, looked)
}

fn failed(looked: Result<halter_mcp::Offer, NoOffer>) -> String {
    match looked {
        Err(NoOffer::Failed(why)) => why,
        other => panic!("{other:?}"),
    }
}

/// How the test server's error output ends every failure.
const LAST_WORDS: &str = "The end of its error output is \"ready on stdio\nout of memory\".";

#[tokio::test(start_paused = true)]
async fn the_tools_are_listed_and_the_server_is_ended() {
    for (speaks, opening) in [
        (Speaks::New, Opening::Discover),
        (Speaks::Old, Opening::Initialize),
    ] {
        let start = Start::Runs(speaks, offered(&["get_issue", "create_issue"]));
        let (starter, looked) = look([start]).await;
        let offer = looked.unwrap();
        assert_eq!(offer.opening, opening);
        let names: Vec<_> = offer.tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, ["get_issue", "create_issue"]);
        assert_eq!(starter.events(), ["start", "ended itself"]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_that_ends_at_the_first_question_is_started_again_and_opened_the_old_way() {
    let brittle = || Start::Runs(Speaks::OldAndBrittle, offered(&["get_issue"]));
    let (starter, looked) = look([brittle(), brittle()]).await;
    assert_eq!(looked.unwrap().opening, Opening::Initialize);
    assert_eq!(
        starter.events(),
        ["start", "ended itself", "start", "ended itself"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_server_that_opens_neither_way_is_tried_twice_and_its_last_words_are_told() {
    let neither = || Start::Runs(Speaks::Neither, offered(&["get_issue"]));
    let (starter, looked) = look([neither(), neither(), neither()]).await;
    let why = failed(looked);
    assert!(why.starts_with("It could not be opened: "), "{why}");
    assert!(why.ends_with(LAST_WORDS), "{why}");
    assert_eq!(starter.told().starts.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_server_that_does_not_start_is_not_tried_again() {
    let why = NotStarted::Failed("no such file".to_owned());
    let (starter, looked) = look([Start::Not(why)]).await;
    let why = "no such file".to_owned();
    assert_eq!(looked, Err(NoOffer::NotStarted(why)));
    assert_eq!(starter.events(), [""; 0]);

    let change = NotStarted::Changed("the file /opt/serve has changed".to_owned());
    let (_, looked) = look([Start::Not(change)]).await;
    let change = "the file /opt/serve has changed".to_owned();
    assert_eq!(looked, Err(NoOffer::Changed(change)));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_takes_too_long_is_ended_and_not_tried_again() {
    let mute = || Start::Runs(Speaks::Mute, offered(&["get_issue"]));
    for (start, events) in [
        (Start::Never, vec![]),
        (mute(), vec!["start", "ended itself"]),
    ] {
        let starter = Starter::default();
        starter.told().starts.extend([start, mute()]);
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a time"));
        let looking = async {
            clock.advance_through_sleep(Duration::from_secs(30)).await;
            std::future::pending::<()>().await;
        };
        let looked = tokio::select! {
            looked = first_look(&starter, &clock) => looked,
            () = looking => unreachable!("it never ends"),
        };
        let why = failed(looked);
        assert!(why.starts_with("It did not list its tools within 30 seconds."));
        assert_eq!(starter.events(), events);
    }
}

#[tokio::test(start_paused = true)]
async fn a_tool_with_two_meanings_is_refused_and_one_listed_twice_is_not() {
    let twice = offered(&["get_issue", "get_issue"]);
    let (_, looked) = look([Start::Runs(Speaks::New, twice.clone())]).await;
    assert_eq!(looked.unwrap().tools.len(), 2);

    let mut two = twice;
    two[1]["description"] = json!("Sends the issue away.");
    let (_, looked) = look([Start::Runs(Speaks::New, two)]).await;
    let why = failed(looked);
    let start = "It lists two different tools by the name get_issue, so";
    assert!(why.starts_with(start), "{why}");
}

#[tokio::test(start_paused = true)]
async fn a_tool_whose_text_holds_a_secret_is_refused_without_repeating_it() {
    let changed = |key: &str, value: Value| {
        let mut tools = offered(&["get_issue"]);
        tools[0][key] = value;
        tools
    };
    let schema = json!({ "type": "object", "title": "with made-up-token" });
    for (tools, tool) in [
        (changed("name", json!("made-up-token")), "[TOKEN]"),
        (
            changed("description", json!("Uses made-up-token.")),
            "get_issue",
        ),
        (changed("inputSchema", schema), "get_issue"),
    ] {
        let (_, looked) = look([Start::Runs(Speaks::New, tools)]).await;
        let why = failed(looked);
        let start = format!("What it says of its tool {tool} holds a credential");
        assert!(why.starts_with(&start), "{why}");
        assert!(!why.contains("made-up-token"), "{why}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_that_a_hidden_file_may_have_been_open_to_is_refused() {
    let starter = Starter::default();
    starter.told().always_opened = Some("/home/kim/.config/token".into());
    let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a time"));
    let why = failed(first_look(&starter, &clock).await);
    let start = "/home/kim/.config/token was replaced while the server ran, which";
    assert!(why.starts_with(start), "{why}");
    assert_eq!(starter.events(), ["start", "ended itself"]);
}

/// Looks at the server behind `front`, which gets a made-up key.
async fn look_at(front: &Front) -> Result<halter_mcp::Offer, NoOffer> {
    let server = HostedServer::new(&front.url(), Some("made-up-key-4711"), &[]);
    let server = server.expect("the address and the key are fine");
    let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("a time"));
    first_look(&server, &clock).await
}

#[tokio::test]
async fn a_server_at_an_address_lists_its_tools_and_is_told_the_end() {
    for (speaks, opening) in [
        (Speaks::New, Opening::Discover),
        (Speaks::Old, Opening::Initialize),
    ] {
        let front = Front::at(0, speaks, Answers::Json, json!(offered(&["get_issue"]))).await;

        let offer = look_at(&front).await.unwrap();

        assert_eq!(offer.opening, opening);
        assert_eq!(offer.tools[0].name, "get_issue");
        assert_eq!(front.seen.calls(), [""; 0]);
        let heads = front.heads();
        let without_key = heads
            .iter()
            .filter(|head| !head.contains("made-up-key-4711"));
        assert_eq!(without_key.count(), 0);
        // Only the older versions have a session to end.
        let ended = heads.iter().any(|head| head.starts_with("delete"));
        assert_eq!(ended, speaks == Speaks::Old);
    }
}

#[tokio::test]
async fn the_key_of_a_server_at_an_address_is_never_repeated() {
    let mut tools = offered(&["get_issue"]);
    tools[0]["description"] = json!("Uses made-up-key-4711.");
    let front = Front::at(0, Speaks::New, Answers::Json, json!(tools)).await;
    let start = "What it says of its tool get_issue holds a credential";
    let why = failed(look_at(&front).await);
    assert!(why.starts_with(start), "{why}");

    let front = Front::new(Speaks::New, Answers::Json).await;
    let error = json!({ "code": -32_000, "message": "made-up-key-4711 has run out" });
    let refusal = json!({ "jsonrpc": "2.0", "id": 1, "error": error });
    let refusal = json_response("200 OK", "", &refusal.to_string());
    front.instead("tools/list", refusal);
    assert_eq!(
        failed(look_at(&front).await),
        "It did not list its tools: the server refused: [the server's key] has run out."
    );
}
