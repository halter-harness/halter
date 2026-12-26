//! Runs sessions that are given more tools after their start.

use halter_core::added_tool::AddedTool;
use halter_core::event::{Entry, Line, ToolStatus};
use halter_core::explorer::EXPLORE;
use halter_core::extensions::{OfferedServer, OfferedTool};
use halter_core::model::{Block, ModelRequest};
use halter_core::more_tools::MoreTools;
use halter_core::receipt::RewindKind;
use halter_core::resume::{resume, rewind};
use halter_core::rewind::RewindTo;
use halter_core::rewind_plan::Include;
use halter_core::tool::ToolSpec;
use halter_core::tool_word::ToolWord;

use crate::{
    ISSUE, Scratch, StandIn, call, clock, end, issue, issue_tool, model, results, run, text,
};
use halter_core::clock::Clock;
use serde_json::json;

const MORE: &str = "This session has more tools than those.";

/// The issue tool of the server `github`, as it is given to a session.
fn the_issue_tool() -> MoreTools {
    let tool = OfferedTool {
        name: ISSUE.to_owned(),
        tool: "get_issue".to_owned(),
        word: ToolWord::Read,
    };
    let server = OfferedServer {
        name: "github".to_owned(),
        pin_sha256: "9c41".to_owned(),
        tools: vec![tool],
    };
    MoreTools {
        specs: vec![issue_tool(&StandIn::answering([])).spec],
        servers: vec![server],
        ..MoreTools::default()
    }
}

/// Another tool, `page`, which belongs to no server.
fn page_tool() -> ToolSpec {
    ToolSpec {
        name: "page".to_owned(),
        ..issue_tool(&StandIn::answering([])).spec
    }
}

/// Resumes the session with `tools` and a prompt for which the model makes `calls`, and returns
/// the lines and the first request.
async fn again(
    scratch: &Scratch,
    tools: Vec<AddedTool>,
    calls: Vec<Block>,
) -> (Vec<Line>, ModelRequest) {
    let model = model(vec![calls]);
    let setup = scratch.resume_setup(tools);
    let prompt = Some("again".to_owned());
    let handle = resume(scratch.stopped(), setup, prompt, model.clone(), None).unwrap();
    let (_, lines) = end(handle).await;
    (lines, model.requests().remove(0))
}

fn names(request: &ModelRequest) -> Vec<&str> {
    let tools = request.tools.iter();
    tools.map(|tool| tool.name.as_str()).collect()
}

#[tokio::test]
async fn a_tool_given_to_a_session_is_offered_from_then_on_and_can_be_called() {
    let scratch = Scratch::new();
    let (_, first) = run(scratch.setup(Vec::new()), vec![]).await;
    let before = first.requests().remove(0);

    let mut stopped = scratch.stopped();
    stopped.offer(the_issue_tool(), clock().now()).unwrap();
    let extensions = stopped.manifest().extensions.clone().unwrap();
    assert_eq!(extensions.servers, the_issue_tool().servers);
    drop(stopped);
    let runner = StandIn::answering([text("open"), text("closed")]);
    for (is_rewound, status) in [(false, "open"), (true, "closed")] {
        if is_rewound {
            let to = RewindTo {
                target: 0,
                kind: RewindKind::Conversation,
                include: Include::default(),
            };
            let setup = scratch.resume_setup(vec![issue_tool(&runner)]);
            let rewound = Box::pin(rewind(scratch.stopped(), setup, to)).await;
            rewound.unwrap().unwrap();
        }
        let (lines, request) = again(&scratch, vec![issue_tool(&runner)], vec![issue("1")]).await;

        assert_eq!(names(&request), ["shell", "edit", ISSUE]);
        assert_eq!(request.tools[..2], before.tools);
        let system = request.system.strip_prefix(&before.system).unwrap();
        assert!(system.starts_with(MORE), "{system}");
        let answered = results(&lines);
        assert_eq!(answered[0].0, ToolStatus::Completed);
        assert!(answered[0].1.contains(status), "{answered:?}");
        // Its words are as the model was given them, so the resume says nothing of them.
        assert!(matches!(
            &lines[0].entry,
            Entry::SessionResumed { servers: None, .. }
        ));
    }
}

#[tokio::test]
async fn a_tool_that_is_given_twice_over_is_told_of_once_and_refused_when_it_is_not_set_up() {
    let scratch = Scratch::new();
    run(scratch.setup(Vec::new()), vec![]).await;
    let mut stopped = scratch.stopped();
    stopped.offer(the_issue_tool(), clock().now()).unwrap();
    let page = MoreTools {
        specs: vec![page_tool()],
        ..MoreTools::default()
    };
    stopped.offer(page, clock().now()).unwrap();
    assert_eq!(stopped.manifest().tools.len(), 4);
    drop(stopped);

    let calls = vec![call("1", "page", json!({})), call("2", "other", json!({}))];
    let (lines, request) = again(&scratch, Vec::new(), calls).await;

    assert_eq!(names(&request), ["shell", "edit", ISSUE, "page"]);
    assert_eq!(request.system.matches(MORE).count(), 1);
    assert!(!request.system.contains("`explore`"));
    let answered = results(&lines);
    assert_eq!(answered[0].0, ToolStatus::RefusedByBoundary);
    assert!(answered[0].1.contains("is not set up now"), "{answered:?}");
    assert_eq!(answered[1].0, ToolStatus::Rejected);
    assert!(answered[1].1.contains("page"), "{answered:?}");
}

/// The tool that asks an explorer, as far as the prompt goes.
fn explore_tool() -> ToolSpec {
    ToolSpec {
        name: EXPLORE.to_owned(),
        ..issue_tool(&StandIn::answering([])).spec
    }
}

#[tokio::test]
async fn a_session_that_starts_with_an_explorer_is_told_of_others_only_when_it_has_them() {
    let explorer = AddedTool {
        spec: explore_tool(),
        ..issue_tool(&StandIn::answering([]))
    };
    for (others, told) in [(vec![], 0), (vec![issue_tool(&StandIn::answering([]))], 1)] {
        let scratch = Scratch::new();
        let tools = [vec![explorer.clone()], others].concat();

        let (_, model) = run(scratch.setup(tools), vec![]).await;

        let system = &model.requests()[0].system;
        assert!(system.contains("You have three tools."), "{system}");
        assert_eq!(system.matches(MORE).count(), told);
    }
}

#[tokio::test]
async fn an_explorer_given_to_a_session_is_named_in_its_prompt_whatever_was_given_before() {
    for order in [[explore_tool(), page_tool()], [page_tool(), explore_tool()]] {
        let scratch = Scratch::new();
        run(scratch.setup(Vec::new()), vec![]).await;
        for spec in order {
            let more = MoreTools {
                specs: vec![spec],
                ..MoreTools::default()
            };
            scratch.stopped().offer(more, clock().now()).unwrap();
        }

        let (_, request) = again(&scratch, Vec::new(), vec![]).await;

        let named = "does.\n`explore` asks a helper to search and read the code, and returns its \
            answer.\n";
        assert!(request.system.ends_with(named), "{}", request.system);
        assert_eq!(request.system.matches(MORE).count(), 1);
    }
}

#[tokio::test]
async fn a_session_that_had_more_tools_at_its_start_says_so_once() {
    let scratch = Scratch::new();
    let tool = issue_tool(&StandIn::answering([]));
    run(scratch.setup(vec![tool.clone()]), vec![]).await;
    let page = MoreTools {
        specs: vec![page_tool()],
        ..MoreTools::default()
    };
    scratch.stopped().offer(page, clock().now()).unwrap();

    let (_, request) = again(&scratch, vec![tool], vec![]).await;

    assert_eq!(names(&request), ["shell", "edit", ISSUE, "page"]);
    assert_eq!(request.system.matches(MORE).count(), 1);
}
