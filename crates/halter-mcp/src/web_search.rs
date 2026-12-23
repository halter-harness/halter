//! Carries out Halter's web tools over a search service, which is an MCP server with two tools
//! of its own.

use std::collections::BTreeMap;
use std::fmt::{Debug, Display, Write as _};
use std::time::Duration;

use halter_core::added_tool::{CallEnding, EndingTool, RunTool, RunningCall, StopCall, ToolAnswer};
use halter_core::clock::Clock;
use halter_core::extensions::SearchService;
use halter_core::host_rule::HostRule;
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

/// The most bytes one page takes in a search's result. Ten of them fit in what the model gets of
/// an output, which would leave out the pages in the middle of a longer one.
const MOST_PAGE_BYTES: usize = 1_600;

/// The most bytes of a page's address in a search's result. One that is longer is left out, since
/// a cut address leads nowhere.
const MOST_ADDRESS_BYTES: usize = 800;

/// The most bytes of a page's title.
const MOST_TITLE_BYTES: usize = 300;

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
    /// The hosts whose pages the user refuses.
    refused_hosts: HostRule,
}

impl<C: Clock> WebSearch<C> {
    /// The web tools over the server of `service`, which is asked for no page on a host that
    /// `refused_hosts` refuses.
    pub fn new(
        service: SearchService,
        server: HostedServer,
        refused_hosts: HostRule,
        clock: C,
    ) -> Self {
        let name = match service {
            SearchService::Parallel => "Parallel",
        };
        // Its tools' texts reach no model, so there is nothing of them to approve or compare.
        let no_tools = BTreeMap::new();
        Self {
            service: ServerLife::new(name.to_owned(), no_tools, None, Box::new(server), clock),
            refused_hosts,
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
            .filter(|(address, _)| address.as_str().len() <= MOST_ADDRESS_BYTES)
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
        if address.is_refused_by(&self.refused_hosts) {
            let why = "the user's refused_hosts names the site, so go on without this page";
            return Err(not_sent(why));
        }
        let asked = json!({"urls": [address.as_str()], "full_content": true});
        let found = self.ask("web_fetch", &asked, limit, stop).await?;
        if let Some(page) = found.results.first() {
            let end = page.final_url.as_deref().map(WebAddress::read);
            if end.is_some_and(|end| end.is_ok_and(|end| end.is_refused_by(&self.refused_hosts))) {
                let address = address.as_str();
                return Err(failed(format!(
                    "{address} led to a site that the user's refused_hosts names, so its text is \
                     left out. Go on without this page."
                )));
            }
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
        let found = texts(&answer).find_map(Found::read);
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
#[derive(Debug)]
struct Found {
    results: Vec<Page>,
    errors: Vec<Problem>,
}

impl Found {
    /// Reads the service's JSON `text`. A page or an error that can't be read is left out, so it
    /// doesn't take the others with it.
    fn read(text: &str) -> Option<Found> {
        #[derive(Deserialize)]
        struct Lists {
            results: Vec<Value>,
            errors: Option<Vec<Value>>,
        }
        fn readable<T: DeserializeOwned>(list: Vec<Value>) -> Vec<T> {
            let read = list.into_iter().map(serde_json::from_value);
            read.filter_map(Result::ok).collect()
        }
        let lists: Lists = serde_json::from_str(text).ok()?;
        Some(Found {
            results: readable(lists.results),
            errors: readable(lists.errors.unwrap_or_default()),
        })
    }
}

/// A page in the service's words.
#[derive(Debug, Deserialize)]
struct Page {
    url: String,
    title: Option<String>,
    publish_date: Option<String>,
    excerpts: Option<Vec<String>>,
    full_content: Option<String>,
    /// Where the page's text came from, when that is not `url`.
    final_url: Option<String>,
}

impl Page {
    /// The parts of the page that fit the search, with `between` between them.
    fn extract(&self, between: &str) -> String {
        self.excerpts.as_deref().unwrap_or_default().join(between)
    }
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
        let heading = heading(address, page);
        let extract = page.extract("\n");
        let extract = cut(extract.trim(), MOST_PAGE_BYTES - heading.len());
        let _ = writeln!(text, "\n{number}. {heading}{extract}");
    }
    text
}

/// What the model reads of one page. Its first line says whose words these are.
fn page_text(address: &WebAddress, page: &Page) -> String {
    let content = match &page.full_content {
        Some(content) => content.clone(),
        None => page.extract("\n\n"),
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
    cut(&words.join(" "), MOST_TITLE_BYTES)
}

/// The start of `text` that fits in `most` bytes, with a mark when there is more.
fn cut(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_owned();
    }
    format!("{}…", &text[..text.floor_char_boundary(most)])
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
