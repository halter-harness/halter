//! Carries out Halter's web tools over a search service, which is an MCP server with two tools
//! of its own.

use std::collections::BTreeMap;
use std::fmt::{Debug, Display, Write as _};
use std::time::Duration;

use halter_core::added_tool::{CallEnding, EndingTool, RunTool, RunningCall, StopCall, ToolAnswer};
use halter_core::clock::Clock;
use halter_core::extensions::SearchService;
use halter_core::web_address::WebAddress;
use halter_core::web_tools::{FetchInput, SearchInput, WebTool};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::answer::{Answer, AnswerPart};
use crate::hosted_server::{HostedServer, HostedServerError};
use crate::server_life::ServerLife;

/// The most pages of one search that the model gets.
const MOST_PAGES: usize = 10;

/// The most characters of a page's extract in a search's result. With ten pages the whole result
/// still fits in what the model gets of an output.
const MOST_EXTRACT_CHARACTERS: usize = 1_000;

/// The most characters of a page's title.
const MOST_TITLE_CHARACTERS: usize = 200;

/// The server of `service`, reached with `key` when the user has one. It fails when the key can't
/// be sent or one of `refused_hosts` is the service.
pub fn search_server(
    service: SearchService,
    key: Option<&str>,
    refused_hosts: &[String],
) -> Result<HostedServer, HostedServerError> {
    let address = match service {
        SearchService::Parallel => "https://search.parallel.ai/mcp",
    };
    HostedServer::new(address, key, refused_hosts)
}

/// Runs `web_search` and `web_fetch` over a search service. It connects at the first call.
///
/// What the service sends is outside text. It can repeat the key, which the session hides.
#[derive(Debug)]
pub struct WebSearch<C> {
    service: ServerLife<C>,
}

impl<C: Clock> WebSearch<C> {
    /// The web tools over the server of `service`.
    pub fn new(service: SearchService, server: HostedServer, clock: C) -> Self {
        let name = match service {
            SearchService::Parallel => "Parallel",
        };
        // Its tools' texts reach no model, so there is nothing of them to approve or compare.
        let no_tools = BTreeMap::new();
        Self {
            service: ServerLife::new(name.to_owned(), no_tools, None, Box::new(server), clock),
        }
    }

    /// Searches, and returns the answer for the model, or how the call ended without pages.
    async fn search(
        &self,
        input: &Value,
        limit: Duration,
        stop: StopCall<'_>,
    ) -> Result<ToolAnswer, CallEnding> {
        let SearchInput { query } = read_input(input)?;
        // The service wants the aim in words, and the queries to try.
        let asked = json!({"objective": query, "search_queries": [query]});
        let found = self.ask("web_search", &asked, limit, stop).await?;
        let pages: Vec<(WebAddress, Page)> = found
            .results
            .into_iter()
            .filter_map(|page| Some((WebAddress::read(&page.url).ok()?, page)))
            .take(MOST_PAGES)
            .collect();
        let addresses = pages.iter().map(|(address, _)| address.as_str().to_owned());
        Ok(ToolAnswer {
            addresses: addresses.collect(),
            ..tool_answer(answered(search_text(&pages)))
        })
    }

    /// Reads one page, and returns the answer for the model, or how the call ended without it.
    async fn fetch(
        &self,
        input: &Value,
        limit: Duration,
        stop: StopCall<'_>,
    ) -> Result<ToolAnswer, CallEnding> {
        let FetchInput { address } = read_input(input)?;
        let address = WebAddress::read(&address).map_err(not_sent)?;
        let asked = json!({"urls": [address.as_str()], "full_content": true});
        let found = self.ask("web_fetch", &asked, limit, stop).await?;
        if let Some(page) = found.results.first() {
            return Ok(tool_answer(answered(page_text(&address, page))));
        }
        let why = found.errors.first().map_or_else(
            || "the search service sent no reason".to_owned(),
            Problem::in_words,
        );
        let address = address.as_str();
        Err(failed(format!("{address} could not be read: {why}.")))
    }

    /// Asks the service's own `tool`, and returns what it sent, or how the call ended when there
    /// is nothing to read.
    async fn ask(
        &self,
        tool: &str,
        asked: &Value,
        limit: Duration,
        stop: StopCall<'_>,
    ) -> Result<Found, CallEnding> {
        // The service runs on another machine, so there is no proxy that notes hosts.
        let (answer, _) = self.service.ask(tool, asked, limit, stop).await;
        let answer = answer?;
        if answer.is_error {
            let why: Vec<&str> = texts(&answer).collect();
            let why = format!("The search service failed: {}", why.join("\n"));
            return Err(failed(why));
        }
        let found = texts(&answer).find_map(|text| serde_json::from_str(text).ok());
        found.ok_or_else(|| {
            let why = "The search service answered in a form that Halter can't read.";
            failed(why.to_owned())
        })
    }
}

impl<C: Clock + Debug> RunTool for WebSearch<C> {
    fn run<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let answer = match WebTool::named(name) {
                Some(WebTool::Search) => self.search(input, limit, stop).await,
                Some(WebTool::Fetch) => self.fetch(input, limit, stop).await,
                None => Err(not_sent(format!("there is no web tool named {name:?}"))),
            };
            answer.unwrap_or_else(tool_answer)
        })
    }

    fn end(&self) -> EndingTool<'_> {
        self.service.end()
    }
}

/// What the service sends for a search or for a page, as far as Halter reads it.
#[derive(Debug, Deserialize)]
struct Found {
    results: Vec<Page>,
    #[serde(default)]
    errors: Vec<Problem>,
}

/// A page in the service's words.
#[derive(Debug, Deserialize)]
struct Page {
    url: String,
    title: Option<String>,
    publish_date: Option<String>,
    #[serde(default)]
    excerpts: Vec<String>,
    full_content: Option<String>,
    /// Where the page's text came from, when that is not `url`.
    final_url: Option<String>,
}

/// Why the service could not read a page.
#[derive(Debug, Deserialize)]
struct Problem {
    error_type: String,
    http_status_code: Option<u16>,
}

impl Problem {
    fn in_words(&self) -> String {
        let kind = one_line(&self.error_type);
        self.http_status_code.map_or_else(
            || kind.clone(),
            |status| format!("{kind}, HTTP status {status}"),
        )
    }
}

/// What the model reads of the pages a search found.
fn search_text(pages: &[(WebAddress, Page)]) -> String {
    if pages.is_empty() {
        return "The web search found no page. Try other words.".to_owned();
    }
    let mut text = "Pages from the web, best match first:\n".to_owned();
    for (number, (address, page)) in (1..).zip(pages) {
        // Writing to a String never fails.
        let _ = write!(text, "\n{number}. {}", heading(address, page));
        let extract = page.excerpts.join("\n");
        let _ = writeln!(text, "{}", cut(extract.trim(), MOST_EXTRACT_CHARACTERS));
    }
    text
}

/// What the model reads of one page. Its first line says whose words these are.
fn page_text(address: &WebAddress, page: &Page) -> String {
    let content = match &page.full_content {
        Some(content) => content.clone(),
        None => page.excerpts.join("\n\n"),
    };
    let moved = match &page.final_url {
        Some(end) => format!("It led to {}\n", one_line(end)),
        None => String::new(),
    };
    let heading = heading(address, page);
    format!("The text of a page from the web:\n{heading}{moved}\n{content}")
}

/// A page's title, address and date, each on a line of its own.
fn heading(address: &WebAddress, page: &Page) -> String {
    let title = page.title.as_deref().map_or_else(String::new, one_line);
    let title = if title.is_empty() {
        "(no title)"
    } else {
        &title
    };
    let mut lines = format!("{title}\n{}\n", address.as_str());
    if let Some(date) = &page.publish_date {
        let _ = writeln!(lines, "Published {}", one_line(date));
    }
    lines
}

/// `text` on one line, and short, so that it can't pass for a line of Halter's own.
fn one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    cut(&words.join(" "), MOST_TITLE_CHARACTERS)
}

/// The first `most` characters of `text`, with a mark when there are more.
fn cut(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn texts(answer: &Answer) -> impl Iterator<Item = &str> {
    answer.parts.iter().filter_map(|part| match part {
        AnswerPart::Text(text) => Some(text.as_str()),
        AnswerPart::Binary { .. } => None,
    })
}

fn read_input<T: DeserializeOwned>(input: &Value) -> Result<T, CallEnding> {
    T::deserialize(input).map_err(not_sent)
}

fn not_sent(why: impl Display) -> CallEnding {
    CallEnding::NotSent {
        why: format!("Nothing was sent: {why}."),
    }
}

fn answered(text: String) -> CallEnding {
    CallEnding::Answered {
        text,
        is_error: false,
    }
}

fn failed(text: String) -> CallEnding {
    CallEnding::Answered {
        text,
        is_error: true,
    }
}

/// The answer with this ending. Whatever it says can come from outside, a failure's reason too.
fn tool_answer(ending: CallEnding) -> ToolAnswer {
    ToolAnswer {
        ending,
        files: Vec::new(),
        outside_text: true,
        addresses: Vec::new(),
        network: None,
    }
}
