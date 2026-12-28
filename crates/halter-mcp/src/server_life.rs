//! One server's life in a session: started at the first call, compared with what the user
//! approved, started again once if it dies, and ended with the session.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use halter_core::added_tool::{
    AnsweredFile, CallEnding, EndingTool, RunTool, RunningCall, StopCall, ToolAnswer,
};
use halter_core::clock::Clock;
use halter_core::network_use::NetworkUse;
use halter_core::pins::{Changed, Opening, PinChange, PinnedPart, PinnedTool};
use halter_core::policy::offered_tool_name;
use serde_json::Value;

use crate::answer::{Answer, AnswerPart};
use crate::client::{CallEnd, Client, ServerTool};
use crate::fault::{Fault, ServerError};
use crate::hosted_server::HostedServer;
use crate::server_start::{NotStarted, ServerProgram, StartServer, StartedServer};

/// How long a server gets from its start until it has listed its tools.
pub(crate) const START_LIMIT: Duration = Duration::from_secs(30);

/// How long a server gets to answer a question after a call it did not finish in time.
const STILL_THERE_LIMIT: Duration = Duration::from_secs(5);

/// How often a server's program may fail in a session, by not starting or by dying. It gets one
/// more start after the first time and none after the second. A hosted server's failures are not
/// counted: one can come from the user's own network, and opening a connection starts nothing.
const MOST_FAILURES: u32 = 2;

/// Carries out the calls to one MCP server's tools, and owns the server's program or the
/// connection to a hosted server.
///
/// Either starts at the first call, not before, and stays until [`RunTool::rest`] or
/// [`RunTool::end`], or until this is dropped. No call goes to a server whose tools, when it started, were not those the user
/// approved, and no call is sent twice.
#[derive(Debug)]
pub struct ServerLife<C> {
    /// The server's name in the policy file.
    server: String,
    /// The tools the session offers, by the server's own names, as the user approved them.
    tools: BTreeMap<String, PinnedTool>,
    /// The opening that worked when the user approved the server, or none when nobody knows.
    opening: Option<Opening>,
    starter: Box<dyn StartServer>,
    clock: C,
    /// Taken out while a call runs, so a call that is dropped takes the program with it. The
    /// session makes one call at a time.
    state: Mutex<Option<State>>,
}

/// What a server is in between two calls.
#[derive(Debug, Default)]
struct State {
    running: Option<Running>,
    /// How often it did not start or died.
    failures: u32,
    /// Why no call goes to it for the rest of the session, once that is so.
    left_out: Option<String>,
    /// The hosts it asked for since the last call that told of them.
    network: NetworkUse,
}

/// A server that runs and offers the tools the user approved.
#[derive(Debug)]
struct Running {
    // The field order matters on a drop: the server's input closes before the program is killed.
    client: Client,
    secrets: Secrets,
}

/// What hides the secrets of a server in what it says.
#[derive(Debug)]
enum Secrets {
    /// The program, which knows those it was given.
    Program(Box<dyn ServerProgram>),
    /// The hosted server, which knows the key it is sent.
    Hosted(HostedServer),
}

impl Secrets {
    fn hidden_in(&self, text: &str) -> String {
        match self {
            Secrets::Program(program) => without_secrets(program.as_ref(), text),
            Secrets::Hosted(server) => server.without_key(text),
        }
    }

    fn hidden_in_bytes(&self, bytes: Vec<u8>) -> Vec<u8> {
        match (self, std::str::from_utf8(&bytes)) {
            (Secrets::Program(program), _) => program.hide_secrets(&bytes),
            (Secrets::Hosted(server), Ok(text)) => server.without_key(text).into_bytes(),
            // A key is text, and bytes that are no text have to stay as they are.
            (Secrets::Hosted(_), Err(_)) => bytes,
        }
    }
}

impl Running {
    /// The first path that may be open to the program and must not be.
    fn first_opened_path(&self) -> Option<&Path> {
        match &self.secrets {
            Secrets::Program(program) => program.first_opened_path(),
            Secrets::Hosted(_) => None,
        }
    }

    fn take_network_use(&self) -> NetworkUse {
        match &self.secrets {
            Secrets::Program(program) => program.take_network_use(),
            Secrets::Hosted(_) => NetworkUse::default(),
        }
    }
}

/// What can cut a call short.
struct Patience<'a> {
    stop: StopCall<'a>,
    time: Pin<Box<dyn Future<Output = ()> + Send + 'a>>,
    limit: Duration,
}

/// Why a call was cut short.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// It was asked to stop.
    Stopped,
    /// This much time was up.
    TimeUp(Duration),
}

impl Patience<'_> {
    /// Resolves when the call is to be cut short. Nothing waits on this again afterwards.
    async fn run_out(&mut self) -> Cut {
        tokio::select! {
            () = &mut self.stop => Cut::Stopped,
            () = &mut self.time => Cut::TimeUp(self.limit),
        }
    }
}

/// The opening of a connection under way.
type Opened = Pin<Box<dyn Future<Output = Result<Client, ServerError>> + Send>>;

/// Why a server is not ready for a call.
enum NotReady {
    /// It could not be tried, as the sentence says. That says nothing about the server.
    NotTried(String),
    /// It is not what the user approved.
    Changed(String),
    /// It did not start, for the reason in the sentence.
    Failed(String),
}

impl<C: Clock> ServerLife<C> {
    /// The life of the server that the policy file names `server`, which `starter` starts.
    ///
    /// `tools` are those the session offers, by the server's own names and as the user approved
    /// them. `opening` is the one that worked at the approval, or none when nobody knows.
    pub fn new(
        server: String,
        tools: BTreeMap<String, PinnedTool>,
        opening: Option<Opening>,
        starter: Box<dyn StartServer>,
        clock: C,
    ) -> Self {
        Self {
            server,
            tools,
            opening,
            starter,
            clock,
            state: Mutex::new(Some(State::default())),
        }
    }

    fn take_state(&self) -> Option<State> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn put_back(&self, state: State) {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = Some(state);
    }

    /// Makes one call to the server's own `tool` and returns its answer, or how the call ended
    /// without one, and the hosts the server asked for.
    pub(crate) async fn ask(
        &self,
        tool: &str,
        input: &Value,
        limit: Duration,
        stop: StopCall<'_>,
    ) -> (Result<Answer, CallEnding>, Option<NetworkUse>) {
        let Some(mut state) = self.take_state() else {
            let why = format!("{} is not running any more.", self.server);
            return (Err(CallEnding::NotSent { why }), None);
        };
        let patience = Patience {
            stop,
            time: Box::pin(self.clock.sleep(limit)),
            limit,
        };
        let ended = self.call(&mut state, tool, input, patience).await;
        if let Some(running) = &state.running {
            state.network.add(running.take_network_use());
        }
        let used = std::mem::take(&mut state.network);
        self.put_back(state);
        (ended, (used != NetworkUse::default()).then_some(used))
    }

    /// Makes one call to the server's own `tool`, starting the server when it does not run.
    async fn call(
        &self,
        state: &mut State,
        tool: &str,
        input: &Value,
        mut patience: Patience<'_>,
    ) -> Result<Answer, CallEnding> {
        let mut opened_again = false;
        loop {
            let running = match self.ready(state, &mut patience).await {
                Ok(running) => running,
                Err(why) => return Err(CallEnding::NotSent { why }),
            };
            let arguments = input.as_object().cloned().unwrap_or_default();
            let sent = tokio::select! {
                biased;
                end = running.client.call(tool, arguments) => Ok(end),
                cut = patience.run_out() => Err(cut),
            };
            let why = match sent {
                Ok(CallEnd::Answered(answer)) => {
                    // Nobody else knows the secrets that only a program was given, or the key that
                    // was renewed since the session began.
                    return Ok(hide_secrets(&running.secrets, answer));
                }
                // It is gone since the last call, or has forgotten it.
                Ok(CallEnd::NeverSent(fault)) => {
                    let why = self.give_up(state, fault).await;
                    if opened_again {
                        let why = format!("{why} The call was never sent.");
                        return Err(CallEnding::NotSent { why });
                    }
                    opened_again = true;
                    continue;
                }
                Ok(CallEnd::Unanswered(fault)) => self.give_up(state, fault).await,
                Err(cut) => self.after_a_cut(state, cut).await,
            };
            return Err(CallEnding::NoAnswer { why });
        }
    }

    /// The server, running and offering what the user approved, or a sentence that says why it
    /// is not there.
    async fn ready<'a>(
        &self,
        state: &'a mut State,
        patience: &mut Patience<'_>,
    ) -> Result<&'a Running, String> {
        let server = &self.server;
        if let Some(why) = &state.left_out {
            return Err(why.clone());
        }
        if state.running.is_some()
            && let Some(reuse) = self.starter.can_reuse()
        {
            let can_reuse = tokio::select! {
                biased;
                reuse = reuse => reuse,
                _ = patience.run_out() => return Err(format!(
                    "The call stopped before Halter could check {server}. The call was never sent."
                )),
            };
            if !can_reuse && let Some(running) = state.running.take() {
                end(running, &mut state.network).await;
            }
        }
        // Reopen to hide a file that has become visible.
        let opened = state
            .running
            .take_if(|running| running.first_opened_path().is_some());
        if let Some(running) = opened {
            end(running, &mut state.network).await;
        }
        let running = match state.running.take() {
            Some(running) => running,
            None => match self.start(&mut state.network, patience).await {
                Ok(running) => running,
                Err(NotReady::NotTried(why)) => {
                    return Err(format!("{why} The call was never sent."));
                }
                Err(NotReady::Changed(change)) => {
                    let why = format!(
                        "Halter left {server} out of this session, so the call was never sent: \
                         {change} since the user approved it. The user can look at the change \
                         with `halter mcp review {server}`."
                    );
                    state.left_out = Some(why.clone());
                    return Err(why);
                }
                Err(NotReady::Failed(why)) => {
                    self.count_a_failure(state);
                    return Err(format!("{why} The call was never sent."));
                }
            },
        };
        Ok(state.running.insert(running))
    }

    /// Starts the server and compares its tools with those the user approved. Whatever goes
    /// wrong, nothing is left running.
    async fn start(
        &self,
        network: &mut NetworkUse,
        patience: &mut Patience<'_>,
    ) -> Result<Running, NotReady> {
        let server = &self.server;
        let mut too_slow = std::pin::pin!(self.clock.sleep(START_LIMIT));
        let started = tokio::select! {
            biased;
            started = self.starter.start() => started,
            cut = patience.run_out() => return Err(self.cut_short(cut)),
            () = &mut too_slow => return Err(NotReady::Failed(self.not_started_in(START_LIMIT))),
        };
        let started = started.map_err(|problem| match problem {
            NotStarted::Changed(change) => NotReady::Changed(change),
            NotStarted::Failed(why) => {
                NotReady::Failed(format!("{server} could not be started: {why}."))
            }
            NotStarted::OutOfReach(why) => {
                NotReady::NotTried(format!("{server} can't be used now. {why}"))
            }
        })?;
        let known = self.opening;
        // Each is boxed as a plain type, since the compiler cannot see through the library's
        // future that it is `Send`.
        let (opening, secrets): (Opened, _) = match started {
            StartedServer::Program {
                output,
                input,
                program,
            } => (
                Box::pin(Client::open(output, input, known)),
                Secrets::Program(program),
            ),
            StartedServer::Hosted(server) => {
                let hosted = server.clone();
                let opening = async move { Client::open_hosted(&hosted, known).await };
                (Box::pin(opening), Secrets::Hosted(server))
            }
        };
        let opened = tokio::select! {
            biased;
            opened = self.open(opening) => opened,
            cut = patience.run_out() => Err(self.cut_short(cut)),
            () = &mut too_slow => Err(NotReady::Failed(self.not_started_in(START_LIMIT))),
        };
        let Secrets::Program(program) = secrets else {
            return match opened {
                Ok(client) => Ok(Running { client, secrets }),
                Err(NotReady::Failed(why)) => Err(NotReady::NotTried(secrets.hidden_in(&why))),
                Err(problem) => Err(problem),
            };
        };
        // A file can have been replaced while it started.
        let opened = opened.and_then(|client| match program.first_opened_path() {
            None => Ok(client),
            Some(path) => Err(NotReady::Failed(format!(
                "{} was replaced while {server} started, which can open it to the server.",
                path.display()
            ))),
        });
        match opened {
            Ok(client) => Ok(Running {
                client,
                secrets: Secrets::Program(program),
            }),
            Err(problem) => {
                // It can repeat what the server said.
                let problem = match problem {
                    NotReady::Failed(why) => {
                        NotReady::Failed(without_secrets(program.as_ref(), &why))
                    }
                    NotReady::NotTried(_) | NotReady::Changed(_) => problem,
                };
                network.add(program.take_network_use());
                let words = program.end().await;
                Err(match problem {
                    NotReady::Failed(why) => NotReady::Failed(with_last_words(&why, &words)),
                    NotReady::NotTried(_) | NotReady::Changed(_) => problem,
                })
            }
        }
    }

    fn cut_short(&self, cut: Cut) -> NotReady {
        NotReady::NotTried(match cut {
            Cut::Stopped => format!("The call was stopped before {} was ready.", self.server),
            Cut::TimeUp(limit) => self.not_started_in(limit),
        })
    }

    fn not_started_in(&self, limit: Duration) -> String {
        format!(
            "{} did not start within {} seconds.",
            self.server,
            limit.as_secs()
        )
    }

    /// Waits for the connection and compares the server's tools with those the user approved.
    async fn open(&self, opening: Opened) -> Result<Client, NotReady> {
        let failed =
            |error| NotReady::Failed(format!("{} could not be opened: {error}.", self.server));
        let client = opening.await.map_err(failed)?;
        let offered = client.tools().await.map_err(failed)?;
        match self.first_change(&offered) {
            None => Ok(client),
            Some(change) => Err(NotReady::Changed(change.to_string())),
        }
    }

    /// The first tool of the session that the server does not offer as the user approved it. A
    /// tool the session does not have is no matter, since no call goes to it.
    fn first_change(&self, offered: &[ServerTool]) -> Option<PinChange> {
        self.tools.iter().find_map(|(name, approved)| {
            let mut same_name = offered.iter().filter(|tool| tool.name == *name).peekable();
            let how = if same_name.peek().is_none() {
                Changed::Removed
            } else if same_name.any(|tool| tool.pinned() != *approved) {
                Changed::Altered
            } else {
                return None;
            };
            Some(PinChange {
                part: PinnedPart::Tool,
                name: name.clone(),
                how,
            })
        })
    }

    /// Ends a server whose connection broke, and says so with its last words.
    async fn give_up(&self, state: &mut State, fault: Fault) -> String {
        let mut words = String::new();
        if let Some(running) = state.running.take() {
            if matches!(running.secrets, Secrets::Program(_)) {
                self.count_a_failure(state);
            }
            words = end(running, &mut state.network).await;
        }
        with_last_words(&format!("{} did not answer: {fault}.", self.server), &words)
    }

    /// Ends a server that is stuck after a call was cut short, and leaves one that still answers
    /// running. The server was told that the call is cancelled.
    async fn after_a_cut(&self, state: &mut State, cut: Cut) -> String {
        let server = &self.server;
        let why = match cut {
            Cut::Stopped => format!("The call was stopped before {server} answered."),
            Cut::TimeUp(limit) => {
                format!(
                    "{server} did not answer within {} seconds.",
                    limit.as_secs()
                )
            }
        };
        let Some(running) = state.running.take() else {
            return why;
        };
        let still_there = tokio::select! {
            biased;
            answers = running.client.answers() => answers,
            () = self.clock.sleep(STILL_THERE_LIMIT) => false,
        };
        if still_there {
            state.running = Some(running);
            return why;
        }
        if matches!(running.secrets, Secrets::Hosted(_)) {
            end(running, &mut state.network).await;
            return format!("{why} Halter closed the connection, and opens a new one next time.");
        }
        let words = end(running, &mut state.network).await;
        // A server that does one thing at a time is no failure when the user stops a slow call.
        if cut != Cut::Stopped {
            self.count_a_failure(state);
        }
        with_last_words(&format!("{why} It was stuck, so Halter ended it."), &words)
    }

    fn count_a_failure(&self, state: &mut State) {
        state.failures += 1;
        if state.failures >= MOST_FAILURES {
            let server = &self.server;
            state.left_out = Some(format!(
                "{server} failed {MOST_FAILURES} times in this session, so Halter does not use it \
                 again. The call was never sent."
            ));
        }
    }

    /// The server's answer as the model reads it, under a line that names the server, and the
    /// files that came with it.
    fn read(&self, answer: Answer) -> (CallEnding, Vec<AnsweredFile>) {
        let mut texts = Vec::new();
        let mut files = Vec::new();
        for part in answer.parts {
            match part {
                AnswerPart::Text(said) => texts.push(said),
                AnswerPart::Binary { mime_type, bytes } => {
                    files.push(AnsweredFile { mime_type, bytes });
                }
            }
        }
        let server = &self.server;
        let text = if texts.iter().all(|text| text.trim().is_empty()) {
            format!("The MCP server {server} answered with no text.")
        } else {
            format!("The MCP server {server} answered:\n{}", texts.join("\n"))
        };
        let is_error = answer.is_error;
        (CallEnding::Answered { text, is_error }, files)
    }
}

/// `answer` from a server, with its secrets hidden.
fn hide_secrets(secrets: &Secrets, answer: Answer) -> Answer {
    let hidden = |part| match part {
        AnswerPart::Text(said) => AnswerPart::Text(secrets.hidden_in(&said)),
        AnswerPart::Binary { mime_type, bytes } => AnswerPart::Binary {
            mime_type: secrets.hidden_in(&mime_type),
            bytes: secrets.hidden_in_bytes(bytes),
        },
    };
    Answer {
        parts: answer.parts.into_iter().map(hidden).collect(),
        ..answer
    }
}

/// `text` from `program`, with the secrets that it was given hidden.
pub(crate) fn without_secrets(program: &dyn ServerProgram, text: &str) -> String {
    String::from_utf8_lossy(&program.hide_secrets(text.as_bytes())).into_owned()
}

/// Ends a server and returns its last words. The hosts it asked for go to `network`.
async fn end(running: Running, network: &mut NetworkUse) -> String {
    network.add(running.take_network_use());
    let Secrets::Program(program) = running.secrets else {
        running.client.close().await;
        return String::new();
    };
    // Closes the server's input, which tells it to end.
    drop(running.client);
    program.end().await
}

/// `why` with the last a server wrote to its error output, when it wrote anything.
pub(crate) fn with_last_words(why: &str, words: &str) -> String {
    match words.trim() {
        "" => why.to_owned(),
        words => format!("{why} The end of its error output is \"{words}\"."),
    }
}

impl<C: Clock + Debug> RunTool for ServerLife<C> {
    fn run<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        limit: Duration,
        stop: StopCall<'a>,
    ) -> RunningCall<'a> {
        Box::pin(async move {
            let own_name = self
                .tools
                .keys()
                .find(|tool| offered_tool_name(&self.server, tool) == name);
            let (ended, network) = if let Some(tool) = own_name {
                self.ask(tool, input, limit, stop).await
            } else {
                let why = format!("{} has no tool {name:?}.", self.server);
                (Err(CallEnding::NotSent { why }), None)
            };
            let (ending, files) = match ended {
                Ok(answer) => self.read(answer),
                Err(ending) => (ending, Vec::new()),
            };
            ToolAnswer {
                ending,
                files,
                outside_text: true,
                addresses: Vec::new(),
                network,
            }
        })
    }

    fn rest(&self) -> EndingTool<'_> {
        Box::pin(async move {
            let Some(mut state) = self.take_state() else {
                return;
            };
            if let Some(running) = state.running.take() {
                end(running, &mut state.network).await;
            }
            self.put_back(state);
        })
    }

    fn end(&self) -> EndingTool<'_> {
        Box::pin(async move {
            let state = self.take_state();
            if let Some(running) = state.and_then(|state| state.running) {
                end(running, &mut NetworkUse::default()).await;
            }
        })
    }
}
