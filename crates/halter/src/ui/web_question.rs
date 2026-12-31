//! The questions about Halter's own web tools: whether the web search is on, and whether to open
//! an address that nobody gave.

use halter_core::approval::Finding;
use halter_core::unseen_characters::with_unseen_written_out;
use halter_core::web_address::WebAddress;
use halter_core::web_tools::{FetchInput, SearchInput, WebTool};

use crate::ui::gate_question::{Asking, GateQuestion};

/// The first line of a question about a search.
const SEARCHES: &str = "Halter wants to search the web for:";

/// The first line of a question about a page.
const OPENS: &str = "Halter wants to open this web page:";

/// What turning the search on means.
const TURN_IT_ON: &str = "Web search is off until you turn it on. Searches and page addresses go \
    to Parallel, a search service that needs no account. Parallel may keep them and train models \
    on them.";

/// What stays as it is with the search on, and where the answer is kept.
const WHAT_STAYS: &str = "Halter makes these calls itself, so commands reach no new hosts, and it \
    never sends a credential of this session. Your answer is kept in policy.toml, under [search], \
    where you can change it.";

/// Why an address waits for an answer.
const NOBODY_GAVE_IT: &str = "This address is in none of your messages and no search returned it. \
    A page that the model read can ask it to put private text into an address.";

/// Who sees an address that is opened.
const WHO_SEES_IT: &str = "Parallel and the site get the whole address. Look for anything in it \
    that they should not see.";

/// The question about the call `call_id` to the web tool `name`, which is asked about for
/// `findings`. `input` is what the model gives it, as JSON. None when it is about another tool.
pub(crate) fn web_question(
    call_id: &str,
    name: &str,
    findings: &[Finding],
    input: &str,
) -> Option<GateQuestion> {
    let tool = WebTool::named(name)?;
    let (asking, finding, reach) = if findings.contains(&Finding::SearchNotChosen) {
        (Asking::Search, TURN_IT_ON, WHAT_STAYS)
    } else if findings.contains(&Finding::AddressNotGiven) {
        (Asking::Address, NOBODY_GAVE_IT, WHO_SEES_IT)
    } else {
        return None;
    };
    let first_line = match tool {
        WebTool::Search => SEARCHES,
        WebTool::Fetch => OPENS,
    };
    let sought = with_unseen_written_out(&sought(tool, input)?).replace('\n', " ");
    Some(GateQuestion {
        call_id: call_id.to_owned(),
        asking,
        first_line: first_line.to_owned(),
        short: sought.clone(),
        command: sought,
        hanging: 0,
        finding: finding.to_owned(),
        reach: reach.to_owned(),
        script_files: Vec::new(),
        files: Vec::new(),
        opens: None,
        command_top: 0,
        shown_at: None,
        seen_all: false,
        scrolls: false,
    })
}

/// The words a search looks for, or the address a page is at, in the form it is sent in.
fn sought(tool: WebTool, input: &str) -> Option<String> {
    match tool {
        WebTool::Search => {
            let SearchInput { query } = serde_json::from_str(input).ok()?;
            Some(query)
        }
        WebTool::Fetch => {
            let FetchInput { address } = serde_json::from_str(input).ok()?;
            Some(WebAddress::read(&address).ok()?.as_str().to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(name: &str, finding: Finding, input: &str) -> GateQuestion {
        web_question("call_1", name, &[finding], input).unwrap()
    }

    #[test]
    fn the_question_about_the_search_says_what_is_sought_and_where_it_goes() {
        let question = asked(
            "web_search",
            Finding::SearchNotChosen,
            r#"{"query": "rust 1.100\nrelease\u202e notes"}"#,
        );
        assert_eq!(question.asking, Asking::Search);
        assert_eq!(question.first_line, "Halter wants to search the web for:");
        assert_eq!(question.command, "rust 1.100 release\\u{202e} notes");
        assert!(question.finding.contains("Parallel"));
        assert_eq!(
            question.allow_key().does,
            "turn on web search, here and in new sessions"
        );
    }

    #[test]
    fn an_address_is_shown_whole_and_as_the_site_gets_it() {
        let long = "k".repeat(300);
        let question = asked(
            "web_fetch",
            Finding::AddressNotGiven,
            &format!(r#"{{"address": "https://bücher.example/a b?k={long}"}}"#),
        );
        assert_eq!(question.asking, Asking::Address);
        assert_eq!(
            question.command,
            format!("https://xn--bcher-kva.example/a%20b?k={long}")
        );
        assert_eq!(question.first_line, "Halter wants to open this web page:");
        assert_eq!(question.allow_key().does, "open it this once");
    }

    #[test]
    fn a_page_can_be_what_the_question_about_the_search_is_asked_for() {
        let question = asked(
            "web_fetch",
            Finding::SearchNotChosen,
            r#"{"address": "https://docs.example/"}"#,
        );
        assert_eq!(question.asking, Asking::Search);
        assert_eq!(question.first_line, "Halter wants to open this web page:");
    }

    #[test]
    fn a_question_about_another_tool_is_not_about_the_web() {
        for (name, findings) in [
            ("github__web_search", [Finding::SearchNotChosen]),
            ("web_search", [Finding::ToolAsks]),
        ] {
            let question = web_question("call_1", name, &findings, r#"{"query": "rust"}"#);
            assert_eq!(question, None);
        }
    }
}
