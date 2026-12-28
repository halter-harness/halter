//! Starts a server once to ask what tools it has, so that the user can look at them before they
//! say yes.

use std::pin::Pin;

use halter_core::clock::Clock;
use halter_core::pins::Opening;

use crate::client::{Client, ServerTool};
use crate::fault::ServerError;
use crate::hosted_server::HostedServer;
use crate::server_life::{START_LIMIT, with_last_words, without_secrets};
use crate::server_start::{NotStarted, StartServer, StartedServer};

/// What a server said when it was started for the user to look at.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    /// How its connection opened.
    pub opening: Opening,
    /// Its tools, in its own order.
    pub tools: Vec<ServerTool>,
}

/// Why a server's tools are not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoOffer {
    /// Its files are not those the user looked at. The text names the change, as in "the file
    /// /opt/server/index.js has changed".
    Changed(String),
    /// Its program could not be started, for the reason in the text.
    NotStarted(String),
    /// It ran and gave no list that can be used, for the reason in the text, in whole sentences.
    /// The text can repeat what the server wrote, with its secrets hidden.
    Failed(String),
}

/// Starts the server, asks it for its tools and ends it. No tool is called. A server at an address
/// is only connected to, with its key, and told when the connection is over.
///
/// A server whose connection does not open is started a second time and opened in the older way,
/// since some old ones end at a question they do not know. Each start gets 30 seconds. Whatever
/// goes wrong, nothing is left running, and dropping the future kills what runs.
///
/// Fails too when a file that is hidden from the server was replaced meanwhile, since the server
/// can have read it, when the server lists two different tools by one name, since a call could go
/// to either, and when the text of a tool holds a secret that the server was given. A secret that
/// is too short to be hidden is not looked for.
pub async fn first_look(starter: &dyn StartServer, clock: &impl Clock) -> Result<Offer, NoOffer> {
    match started_once(starter, None, clock).await {
        Err(Problem::NotOpened(_)) => started_once(starter, Some(Opening::Initialize), clock).await,
        first => first,
    }
    .map_err(|problem| match problem {
        Problem::NotOpened(why) | Problem::Unusable(why) => NoOffer::Failed(why),
        Problem::NotRun(NotStarted::Changed(change)) => NoOffer::Changed(change),
        Problem::NotRun(NotStarted::Failed(why) | NotStarted::OutOfReach(why)) => {
            NoOffer::NotStarted(why)
        }
    })
}

/// What went wrong with one start.
enum Problem {
    /// The program never ran.
    NotRun(NotStarted),
    /// It ran, and its connection did not open.
    NotOpened(String),
    /// It gave no list that can be used.
    Unusable(String),
}

async fn started_once(
    starter: &dyn StartServer,
    known: Option<Opening>,
    clock: &impl Clock,
) -> Result<Offer, Problem> {
    let mut time_up = std::pin::pin!(clock.sleep(START_LIMIT));
    let server = tokio::select! {
        biased;
        server = starter.start() => server.map_err(Problem::NotRun)?,
        () = &mut time_up => return Err(too_slow()),
    };
    let (output, input, program) = match server {
        StartedServer::Hosted(server) => {
            return tokio::select! {
                biased;
                asked = ask_hosted(&server, known) => asked,
                () = &mut time_up => Err(too_slow()),
            };
        }
        StartedServer::Program {
            output,
            input,
            program,
        } => (output, input, program),
    };
    let without_secrets = |said: &str| without_secrets(program.as_ref(), said);
    // The client ends with this, which closes the server's input and so tells it to end.
    let asked = tokio::select! {
        biased;
        asked = async {
            let client = opened(Box::pin(Client::open(output, input, known))).await?;
            offer_of(&client, &without_secrets).await
        } => asked,
        () = &mut time_up => Err(too_slow()),
    };
    let asked = asked.and_then(|offer| match program.first_opened_path() {
        None => Ok(offer),
        Some(path) => Err(Problem::Unusable(format!(
            "{} was replaced while the server ran, which can open it to the server.",
            path.display()
        ))),
    });
    match asked {
        Ok(offer) => {
            program.end().await;
            Ok(offer)
        }
        Err(problem) => {
            let problem = problem.with(without_secrets);
            let last_words = program.end().await;
            Err(problem.with(|why| with_last_words(why, &last_words)))
        }
    }
}

impl Problem {
    /// The same problem with its reason rewritten.
    fn with(self, rewrite: impl Fn(&str) -> String) -> Problem {
        match self {
            Problem::NotOpened(why) => Problem::NotOpened(rewrite(&why)),
            Problem::Unusable(why) => Problem::Unusable(rewrite(&why)),
            Problem::NotRun(_) => self,
        }
    }
}

fn too_slow() -> Problem {
    Problem::Unusable(format!(
        "It did not list its tools within {} seconds.",
        START_LIMIT.as_secs()
    ))
}

/// Asks a server at an address, and tells it that the connection is over.
async fn ask_hosted(server: &HostedServer, known: Option<Opening>) -> Result<Offer, Problem> {
    let without_key = |said: &str| server.without_key(said);
    let opening = async move { Client::open_hosted(server, known).await };
    let asked = match opened(Box::pin(opening)).await {
        Ok(client) => {
            let asked = offer_of(&client, &without_key).await;
            client.close().await;
            asked
        }
        Err(problem) => Err(problem),
    };
    asked.map_err(|problem| problem.with(without_key))
}

/// Waits for a connection. It is boxed as a plain type, since the compiler cannot see through the
/// library's future that it is `Send`.
async fn opened(
    opening: Pin<Box<dyn Future<Output = Result<Client, ServerError>> + Send + '_>>,
) -> Result<Client, Problem> {
    let opened = opening.await;
    opened.map_err(|error| Problem::NotOpened(format!("It could not be opened: {error}.")))
}

/// Asks for the tools and checks that they can be shown and used. `without_secrets` hides what the
/// server was given in what it says.
async fn offer_of(
    client: &Client,
    without_secrets: &(dyn Fn(&str) -> String + Sync),
) -> Result<Offer, Problem> {
    let tools = client
        .tools()
        .await
        .map_err(|error| Problem::Unusable(format!("It did not list its tools: {error}.")))?;
    if let Some(name) = with_two_meanings(&tools) {
        return Err(Problem::Unusable(format!(
            "It lists two different tools by the name {name}, so nobody can say which one a \
             call would go to."
        )));
    }
    if let Some(tool) = tools
        .iter()
        .find(|tool| holds_a_secret(tool, without_secrets))
    {
        return Err(Problem::Unusable(format!(
            "What it says of its tool {} holds a credential that it was given. The model would \
             read it in every request.",
            tool.name
        )));
    }
    Ok(Offer {
        opening: client.opening(),
        tools,
    })
}

/// The name of two tools that differ.
fn with_two_meanings(tools: &[ServerTool]) -> Option<&str> {
    tools.iter().enumerate().find_map(|(index, tool)| {
        let mut before = tools[..index].iter();
        before
            .any(|other| other.name == tool.name && other.pinned() != tool.pinned())
            .then_some(tool.name.as_str())
    })
}

/// Whether the name or the text of a tool holds something that `without_secrets` hides.
fn holds_a_secret(tool: &ServerTool, without_secrets: &(dyn Fn(&str) -> String + Sync)) -> bool {
    let pinned = tool.pinned();
    let schema = pinned.input_schema.to_string();
    [&tool.name, &pinned.description, &schema]
        .into_iter()
        .any(|text| without_secrets(text) != *text)
}
