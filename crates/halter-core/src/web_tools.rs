//! Halter's two web tools as the model knows them, and what a session holds their calls to.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::approval::{DecidedBy, Decision, Finding, Question};
use crate::event::{Entry, Line, ToolStatus};
use crate::tool::ToolSpec;
use crate::tool_word::ToolWord;
use crate::web_address::{WebAddress, may_open};

/// What the user is told the first time a session uses a web tool.
pub const WHAT_IS_SENT: &str = "Searches and page addresses go to Parallel, which may keep them \
    and train models on them.";

/// The most characters a search's query may have. A question fits, and a file does not.
pub const MOST_QUERY_CHARACTERS: usize = 200;

/// The most calls to both web tools together while one prompt runs.
const MOST_CALLS_IN_A_PROMPT: usize = 30;

/// The most calls to both web tools together in a session, on every branch of its record.
const MOST_CALLS_IN_A_SESSION: usize = 100;

/// The result of a fetch of an address that neither the user nor a search gave, where nobody is
/// there to be asked about it.
pub(crate) const REFUSED_ADDRESS: &str = "Halter refused this call: web_fetch opens an address \
    only when the user wrote it or web_search returned it, exactly as it was given. A link inside \
    a page doesn't count. Nothing was sent. Search for the page, or ask the user for its address.";

/// The result of a web call after the user said no to the web search in this session.
pub(crate) const REFUSED_SEARCH_KEPT_OFF: &str = "Halter refused this call: the user was asked \
    about the web search in this session and keeps it off. Nothing was sent. Go on without it, or \
    say what you would look for.";

/// The result of a web call past the most that one prompt may make.
pub(crate) const REFUSED_PROMPT_LIMIT: &str = "Halter refused this call: 30 web calls were made \
    for this prompt, which is the most. Nothing was sent. Go on with what you have, or say what \
    is missing.";

/// The result of a web call past the most that one session may make.
pub(crate) const REFUSED_SESSION_LIMIT: &str = "Halter refused this call: 100 web calls were made \
    in this session, which is the most. Nothing was sent. Go on with what you have, or say what \
    is missing.";

/// One of Halter's own tools for the web.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebTool {
    /// Finds pages for a query.
    Search,
    /// Reads one page.
    Fetch,
}

/// The input of a search.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchInput {
    /// What to look for.
    pub query: String,
}

/// The input of a fetch.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FetchInput {
    /// The address of the page.
    pub address: String,
}

impl WebTool {
    /// Both of them, in the order the model sees them.
    pub const ALL: [WebTool; 2] = [WebTool::Search, WebTool::Fetch];

    /// The name the model calls it by.
    pub const fn name(self) -> &'static str {
        match self {
            WebTool::Search => "web_search",
            WebTool::Fetch => "web_fetch",
        }
    }

    /// The tool the model calls `name`, or none when it is no web tool.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    /// What the model is told about it.
    pub fn spec(self) -> ToolSpec {
        let (description, field, about) = match self {
            WebTool::Search => (
                "Search the web. Returns the title, the address and a short extract of up to 10 \
                 pages. The query goes to a search service, so put nothing private in it.",
                "query",
                json!({"type": "string", "maxLength": MOST_QUERY_CHARACTERS}),
            ),
            WebTool::Fetch => (
                "Read one web page as text. It opens only an address the user wrote or web_search \
                 returned, so search first. Long pages are shortened in the middle.",
                "address",
                json!({"type": "string"}),
            ),
        };
        let mut input_schema = json!({
            "type": "object",
            "properties": {(field): about},
            "required": [field],
            "additionalProperties": false
        });
        // A request's hash covers the bytes of the specs, so their fields have one order.
        input_schema.sort_all_objects();
        ToolSpec {
            name: self.name().to_owned(),
            description: description.to_owned(),
            input_schema,
        }
    }

    /// The status and the text of the result when a call with `input` can't run after what the
    /// record's `lines` hold, or none when it can. Some of those have to be asked about first.
    pub(crate) fn refusal(self, input: &Value, lines: &[Line]) -> Option<(ToolStatus, String)> {
        let (in_the_prompt, in_the_session) = calls_made(lines);
        let refused = |text: &str| Some((ToolStatus::RefusedByBoundary, text.to_owned()));
        if search_choice(lines) == Some(Decision::Refused) {
            return refused(REFUSED_SEARCH_KEPT_OFF);
        }
        match self.address_to_open(input) {
            Err(problem) => {
                let text = format!("the input does not fit the {} tool: {problem}", self.name());
                Some((ToolStatus::Rejected, text))
            }
            Ok(_) if in_the_session >= MOST_CALLS_IN_A_SESSION => refused(REFUSED_SESSION_LIMIT),
            Ok(_) if in_the_prompt >= MOST_CALLS_IN_A_PROMPT => refused(REFUSED_PROMPT_LIMIT),
            Ok(Some(_) | None) => None,
        }
    }

    /// Why a call with `input` that can run needs an answer after what the record's `lines` hold,
    /// where the user's word on the web search is `word`. Empty when it needs none.
    pub(crate) fn findings(self, word: ToolWord, input: &Value, lines: &[Line]) -> Vec<Finding> {
        let not_chosen = word == ToolWord::Ask && search_choice(lines).is_none();
        let address = self.address_to_open(input).ok().flatten();
        let not_given = address.is_some_and(|address| !may_open(&address, lines));
        let search = not_chosen.then_some(Finding::SearchNotChosen);
        let address = not_given.then_some(Finding::AddressNotGiven);
        search.into_iter().chain(address).collect()
    }

    /// The address that `input` asks to open, or none for a search. Fails with what is wrong
    /// with the input.
    fn address_to_open(self, input: &Value) -> Result<Option<WebAddress>, String> {
        match self {
            WebTool::Search => {
                let SearchInput { query } = read(input)?;
                let characters = query.chars().count();
                if query.trim().is_empty() {
                    Err("the query is empty".to_owned())
                } else if characters > MOST_QUERY_CHARACTERS {
                    Err(format!(
                        "the query has {characters} characters, and {MOST_QUERY_CHARACTERS} is \
                         the most"
                    ))
                } else {
                    Ok(None)
                }
            }
            WebTool::Fetch => {
                let FetchInput { address } = read(input)?;
                let address = WebAddress::read(&address);
                Ok(Some(
                    address.map_err(|error| format!("the address: {error}"))?,
                ))
            }
        }
    }
}

fn read<T: DeserializeOwned>(input: &Value) -> Result<T, String> {
    T::deserialize(input).map_err(|error| error.to_string())
}

/// How many web calls were started since the last prompt began, and how many in all of `lines`.
/// One on a branch that a rewind left counts too, because it was sent.
fn calls_made(lines: &[Line]) -> (usize, usize) {
    let is_web_call = |line: &&Line| {
        matches!(&line.entry, Entry::ToolCallStarted { name, server: None, .. }
            if WebTool::named(name).is_some())
    };
    let began = lines
        .iter()
        .rposition(|line| matches!(line.entry, Entry::PromptStarted { .. }));
    let (earlier, in_the_prompt) = lines.split_at(began.unwrap_or(0));
    let in_the_prompt = in_the_prompt.iter().filter(is_web_call).count();
    let in_all = in_the_prompt + earlier.iter().filter(is_web_call).count();
    (in_the_prompt, in_all)
}

/// What the user said when they were asked whether the web search is on, or none when they were
/// not asked or gave no answer. The answer holds for the session, whatever is rewound after it.
fn search_choice(lines: &[Line]) -> Option<Decision> {
    let mut asked = None;
    let mut choice = None;
    for line in lines {
        match &line.entry {
            Entry::ApprovalRequested {
                call_id,
                question: Question::ToolCall { findings, .. },
                ..
            } if findings.contains(&Finding::SearchNotChosen) => asked = Some(call_id),
            Entry::ApprovalDecided {
                call_id,
                decision,
                decided_by: DecidedBy::Person | DecidedBy::ResumeFlag,
                ..
            } if asked == Some(call_id) => choice = Some(*decision),
            _ => {}
        }
    }
    choice
}

/// Whether `line` is the first call to a web tool in the session `record`, which can hold later
/// lines too, and the user was not told in a question where it goes.
pub fn is_first_web_call(record: &[Line], line: &Line) -> bool {
    let is_web_call = |line: &Line| match &line.entry {
        Entry::ToolCallStarted { name, .. } => WebTool::named(name).is_some(),
        _ => false,
    };
    let mut earlier = record.iter().filter(|other| other.seq < line.seq);
    is_web_call(line) && !earlier.any(is_web_call) && search_choice(record).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attached_files::{Attached, with_attached};
    use crate::session::finished;

    /// The record of these entries, each after the one before it.
    fn record(entries: impl IntoIterator<Item = Entry>) -> Vec<Line> {
        let mut lines = Vec::new();
        for (seq, entry) in (0..).zip(entries) {
            lines.push(line(seq, seq.checked_sub(1), entry));
        }
        lines
    }

    fn line(seq: u64, parent: Option<u64>, entry: Entry) -> Line {
        Line {
            seq,
            parent,
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry,
        }
    }

    fn prompt(text: &str) -> Entry {
        Entry::PromptStarted {
            prompt: 1,
            text: text.to_owned(),
        }
    }

    fn started(name: &str) -> Entry {
        Entry::ToolCallStarted {
            call_id: "call_1".to_owned(),
            name: name.to_owned(),
            input: Box::new(json!({})),
            before_sha256: None,
            after_sha256: None,
            workspace_before: None,
            server: None,
            cannot_write_workspace: true,
        }
    }

    /// The result of a search that returned `address`, with `text` for the model.
    fn found(address: &str, text: &str) -> Entry {
        let mut line = finished("call_1".to_owned(), ToolStatus::Completed, text.to_owned());
        if let Entry::ToolCallFinished { addresses, .. } = &mut line {
            addresses.push(address.to_owned());
        }
        line
    }

    /// What has to be asked before a fetch of `address` after `lines`.
    fn asked(address: &str, lines: &[Line]) -> Vec<Finding> {
        WebTool::Fetch.findings(ToolWord::Read, &json!({ "address": address }), lines)
    }

    /// What a fetch of `address` is answered after `lines`, or none when it may run.
    fn fetch(address: &str, lines: &[Line]) -> Option<(ToolStatus, String)> {
        WebTool::Fetch.refusal(&json!({ "address": address }), lines)
    }

    fn search(query: &str, lines: &[Line]) -> Option<(ToolStatus, String)> {
        WebTool::Search.refusal(&json!({ "query": query }), lines)
    }

    fn refused(text: &str) -> (ToolStatus, String) {
        (ToolStatus::RefusedByBoundary, text.to_owned())
    }

    #[test]
    fn only_the_user_and_a_search_give_addresses_to_open() {
        let attached = Attached {
            name: "https://name.example/".to_owned(),
            uri: "https://uri.example/".to_owned(),
            text: Some("https://file.example/".to_owned()),
        };
        let lines = record([
            prompt(&with_attached(
                "Read https://asked.example/ [1]",
                &[attached],
            )),
            Entry::UserMessage {
                prompt: 1,
                text: "and later.example/notes".to_owned(),
            },
            found(
                "https://found.example/a",
                "It links to https://linked.example/",
            ),
        ]);

        for address in [
            "https://asked.example/",
            "https://later.example/notes",
            "https://found.example/a",
        ] {
            assert_eq!(asked(address, &lines), [], "{address}");
        }
        for address in [
            "https://name.example/",
            "https://uri.example/",
            "https://file.example/",
            "https://linked.example/",
            "https://found.example/a?key=abc",
        ] {
            assert_eq!(
                asked(address, &lines),
                [Finding::AddressNotGiven],
                "{address}"
            );
        }
    }

    #[test]
    fn only_the_sessions_first_web_call_is_the_first() {
        let lines = record(["shell", WebTool::Search.name(), WebTool::Fetch.name()].map(started));
        let firsts = lines.iter().map(|line| is_first_web_call(&lines, line));
        assert_eq!(firsts.collect::<Vec<_>>(), [false, true, false]);
    }

    /// The question whether the search is on, about the call `call_id`.
    fn asks_about_the_search(call_id: &str) -> Entry {
        Entry::ApprovalRequested {
            call_id: call_id.to_owned(),
            input_sha256: "a".repeat(64),
            question: Question::ToolCall {
                name: WebTool::Search.name().to_owned(),
                server: None,
                findings: vec![Finding::SearchNotChosen],
            },
        }
    }

    fn decided(call_id: &str, decision: Decision, decided_by: DecidedBy) -> Entry {
        Entry::ApprovalDecided {
            call_id: call_id.to_owned(),
            decision,
            decided_by,
            waited_ms: 0,
        }
    }

    #[test]
    fn only_a_persons_answer_to_the_question_about_the_search_is_their_choice() {
        let yes = |call_id, by| decided(call_id, Decision::Allowed, by);
        let no = |by| decided("call_1", Decision::Refused, by);
        for (answer, choice) in [
            (yes("call_1", DecidedBy::Person), Some(Decision::Allowed)),
            (no(DecidedBy::Person), Some(Decision::Refused)),
            (no(DecidedBy::ResumeFlag), Some(Decision::Refused)),
            // A prompt that was stopped, and an answer about another call.
            (no(DecidedBy::Cancel), None),
            (yes("call_2", DecidedBy::Person), None),
        ] {
            let lines = record([asks_about_the_search("call_1"), answer]);
            assert_eq!(search_choice(&lines), choice, "{lines:?}");
        }
        assert_eq!(
            search_choice(&record([yes("call_1", DecidedBy::Person)])),
            None
        );
    }

    #[test]
    fn a_call_after_the_question_about_the_search_is_not_told_again_where_it_goes() {
        let lines = record([
            asks_about_the_search("call_1"),
            decided("call_1", Decision::Allowed, DecidedBy::Person),
            started(WebTool::Search.name()),
        ]);
        assert!(!is_first_web_call(&lines, &lines[2]));
    }

    #[test]
    fn what_a_rewind_left_behind_gives_no_address_and_its_calls_still_count() {
        let mut lines = record([
            prompt("Look for the docs"),
            started("web_search"),
            found("https://found.example/a", ""),
        ]);
        lines.push(line(3, Some(0), prompt("Go on")));

        assert_eq!(
            asked("https://found.example/a", &lines),
            [Finding::AddressNotGiven]
        );
        assert_eq!(calls_made(&lines), (0, 1));
    }

    #[test]
    fn a_prompt_gets_thirty_web_calls_and_a_session_a_hundred() {
        let web = |count| (0..count).map(|_| started("web_search"));
        let others = [started("shell"), started("web_sort")];
        let one_prompt = |count| {
            record(
                web(40)
                    .chain([prompt("Go on")])
                    .chain(others.clone())
                    .chain(web(count)),
            )
        };
        assert_eq!(search("rust", &one_prompt(29)), None);
        assert_eq!(
            search("rust", &one_prompt(30)),
            Some(refused(REFUSED_PROMPT_LIMIT))
        );

        let session = |count| record(web(count).chain([prompt("https://a.example")]));
        assert_eq!(fetch("https://a.example", &session(99)), None);
        assert_eq!(
            fetch("https://a.example", &session(100)),
            Some(refused(REFUSED_SESSION_LIMIT))
        );
    }

    #[test]
    fn an_input_that_does_not_fit_is_rejected_with_the_reason() {
        let long = "ä".repeat(201);
        for (tool, input, why) in [
            (WebTool::Search, json!({}), "missing field `query`"),
            (WebTool::Search, json!({"query": " "}), "the query is empty"),
            (
                WebTool::Search,
                json!({ "query": long }),
                "the query has 201 characters, and 200 is the most",
            ),
            (
                WebTool::Fetch,
                json!({"address": "https://a.example", "full": true}),
                "unknown field `full`",
            ),
            (
                WebTool::Fetch,
                json!({"address": "http://localhost:3000"}),
                "the address: it is not on the public web",
            ),
        ] {
            let (status, text) = tool.refusal(&input, &[]).unwrap();
            assert_eq!(status, ToolStatus::Rejected);
            assert!(text.contains(tool.name()) && text.contains(why), "{text}");
        }
        assert_eq!(search(&"ä".repeat(200), &[]), None);
    }
}
