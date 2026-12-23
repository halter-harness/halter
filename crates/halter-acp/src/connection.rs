//! One editor's connection: what it asks, the sessions it opened and what each one answers.

use std::collections::HashMap;
use std::future::{Future, pending, poll_fn};
use std::panic::{AssertUnwindSafe, resume_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    AgentCapabilities, AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate,
    CancelNotification, ContentChunk, Implementation, InitializeRequest, InitializeResponse,
    NewSessionRequest, NewSessionResponse, Notice, NoticeSeverity, PromptCapabilities,
    PromptRequest, PromptResponse, RequestPermissionResponse, SessionId, SessionNotification,
    SessionUpdate, UnstructuredCommandInput,
};
use agent_client_protocol::v1::{ConnectionTo, Responder};
use agent_client_protocol::{
    Agent, Client, Error, ErrorCode, on_receive_notification, on_receive_request,
};
use futures_util::FutureExt as _;
use futures_util::future::{BoxFuture, join_all};
use halter_core::approval::{Decision, Question};
use halter_core::clock::Clock;
use halter_core::event::{EndReason, Entry};
use halter_core::session::{Command, Event, OpenSessionHandle};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Notify;
use tokio::sync::mpsc::Sender;
use tokio::sync::mpsc::error::TrySendError;
use tokio::task::JoinSet;

use crate::editor_lines::{Room, editor_lines};
use crate::event_updates::{EventUpdates, Told, prompt_end};
use crate::offered_servers::server_notices;
use crate::prompt_words::{prompt_words, with_called_skill};
use crate::question::{AskedQuestion, QuestionWords, permission_request, picked};

/// How long an editor that stops Halter, or closes its end, may leave a line unread. One that
/// has gone without closing the connection must not keep Halter alive.
const LONGEST_UNREAD: Duration = Duration::from_secs(5);

/// What an editor asks for when it opens a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    /// The folder the session works in, by an absolute path.
    pub workspace: PathBuf,
    /// What the editor calls itself, with its version, or none when it doesn't say.
    pub editor: Option<String>,
}

/// A session opened for the editor.
pub struct NewSession {
    /// The session's id.
    pub id: String,
    /// The running session.
    pub handle: OpenSessionHandle,
    /// What the user should know before the first prompt, one sentence or two each.
    pub notices: Vec<String>,
    /// The skills the user can call with a slash and their names.
    pub skills: Vec<CallableSkill>,
    /// How its questions are put and what an answer changes beyond the session.
    pub questions: Questions,
}

/// A skill that the user calls by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallableSkill {
    /// Its name, without the slash.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// Its whole `SKILL.md`, which is sent with the words of a prompt that calls it.
    pub instructions: String,
}

/// What a session's questions need from the program that opened it.
pub struct Questions {
    /// Puts a question into the words the user reads.
    pub words: fn(&AskedQuestion) -> QuestionWords,
    /// Takes in the answer the user gave to a question, once it is on the record.
    pub answered: TakesAnAnswer,
}

/// Takes in an answer. The text its future gives is told to the user.
pub type TakesAnAnswer =
    Box<dyn Fn(&Question, Decision) -> BoxFuture<'static, Option<String>> + Send + Sync>;

/// The connection to the editor failed. An editor that closes it is no failure.
#[derive(Debug, thiserror::Error)]
#[error("the connection to the editor failed: {0}")]
pub struct ConnectionError(String);

/// Serves the editor at the other end of `input` and `output` until it closes the connection or
/// `stop` resolves.
///
/// `open` opens a session as the editor asks, or says why it can't. `version` is Halter's own.
///
/// A caller can rely on this:
/// - Each prompt gets one answer, sent after everything the session did for it.
/// - Each question a session waits on is put to the editor once. Only the answer that allows is a
///   yes. A refusal, a failure, an answer Halter did not offer and an editor that goes away are
///   all a no. An editor that never answers holds up its own prompt until that is cancelled.
/// - Updates wait for an editor that reads slowly, and then the session waits too.
/// - A prompt that runs when the editor closes its end, or when `stop` resolves, is cancelled
///   and still answered, unless the editor leaves a line unread for 5 seconds of `clock`.
/// - Before this returns, on every path, each prompt that runs is cancelled and each session is
///   closed with a complete record. Dropping the future stops the sessions at once instead, as
///   dropping their handles does.
/// - MCP servers the editor passes along are never started. The user is told of each.
///
/// # Panics
///
/// When a session's task panicked, which is a bug in Halter, the panic carries on here.
pub async fn serve<O, F>(
    input: impl AsyncRead + Unpin + Send + 'static,
    output: impl AsyncWrite + Unpin + Send + 'static,
    version: &str,
    clock: impl Clock,
    open: O,
    stop: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ConnectionError>
where
    O: Fn(Opening) -> F + Send + Sync + 'static,
    F: Future<Output = Result<NewSession, String>> + Send + 'static,
{
    let room = Room::new();
    let sessions = Arc::new(Sessions::new(room.clone()));
    let ended = {
        let served = connect(
            editor_lines(input, output, room.clone(), stop),
            version.to_owned(),
            Arc::clone(&sessions),
            open,
        );
        tokio::select! {
            ended = served => ended,
            () = async {
                sessions.leaving.notified().await;
                while room.moves_within(LONGEST_UNREAD, &clock).await {}
            } => Ok(()),
        }
    };
    room.close();
    sessions.close_all().await;
    ended.map_err(|error| ConnectionError(error.to_string()))
}

/// Answers the editor's messages until it closes the connection.
async fn connect<O, F>(
    lines: impl agent_client_protocol::ConnectTo<Agent>,
    version: String,
    sessions: Arc<Sessions>,
    open: O,
) -> Result<(), Error>
where
    O: Fn(Opening) -> F + Send + Sync + 'static,
    F: Future<Output = Result<NewSession, String>> + Send + 'static,
{
    let greeted = Arc::clone(&sessions);
    let opening = Arc::clone(&sessions);
    let prompted = Arc::clone(&sessions);
    let cancelled = Arc::clone(&sessions);
    Agent
        .v1()
        .name("halter")
        .on_receive_request(
            async move |request: InitializeRequest, responder, _editor| {
                greeted.note_the_editor(&request);
                responder.respond(introduction(&version))
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: NewSessionRequest, responder, editor: ConnectionTo<Client>| {
                if !request.cwd.is_absolute() {
                    return responder.respond_with_error(refused("cwd must be an absolute path"));
                }
                // Opening one can take seconds, and a cancel for another session must not wait.
                let opened = open(Opening {
                    workspace: request.cwd.clone(),
                    editor: locked(&opening.editor).clone(),
                });
                let sessions = Arc::clone(&opening);
                let connection = editor.clone();
                editor.spawn(async move {
                    match opened.await {
                        Ok(session) => sessions.begin(session, request, responder, connection),
                        Err(problem) => responder.respond_with_error(failed(problem)),
                    }
                })
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: PromptRequest, responder, _editor| {
                prompted.prompt(&request, responder)
            },
            on_receive_request!(),
        )
        .on_receive_notification(
            async move |request: CancelNotification, _editor| {
                cancelled.cancel(&request.session_id);
                Ok(())
            },
            on_receive_notification!(),
        )
        // What the sessions still say as they close is written before the connection ends.
        .on_close(async move |_editor| {
            sessions.leaving.notify_one();
            sessions.close_all().await;
            Ok(())
        })
        .connect_to(lines)
        .await
}

/// What Halter says of itself: version 1 of the protocol, and prompts with text files in them.
fn introduction(version: &str) -> InitializeResponse {
    let prompts = PromptCapabilities::new().embedded_context(true);
    InitializeResponse::new(ProtocolVersion::V1)
        .agent_capabilities(AgentCapabilities::new().prompt_capabilities(prompts))
        .agent_info(Implementation::new("halter", version).title("Halter".to_owned()))
}

/// The error for a request that can't be met as it stands.
fn refused(problem: impl Into<String>) -> Error {
    Error::new(ErrorCode::INVALID_PARAMS, problem)
}

/// The error for a request that was right and failed.
fn failed(problem: impl Into<String>) -> Error {
    Error::new(ErrorCode::INTERNAL_ERROR, problem)
}

/// The sessions one editor opened.
struct Sessions {
    open: Mutex<HashMap<SessionId, Arc<OpenSession>>>,
    /// Told once the editor has closed its end or Halter is to stop.
    leaving: Notify,
    /// Whether the sessions are being closed, so one that opens only now is closed too.
    closing: AtomicBool,
    /// One task for each session, which tells the editor what the session does.
    tasks: Mutex<JoinSet<()>>,
    room: Room,
    /// Whether the editor can show a notice apart from the conversation.
    shows_notices: AtomicBool,
    /// What the editor calls itself.
    editor: Mutex<Option<String>>,
}

/// The part of a session that the editor's messages reach.
struct OpenSession {
    commands: Sender<Command>,
    skills: Vec<CallableSkill>,
    /// The answer to the prompt that runs, until it is sent.
    answer: Mutex<Option<Responder<PromptResponse>>>,
}

impl Sessions {
    fn new(room: Room) -> Sessions {
        Sessions {
            open: Mutex::default(),
            leaving: Notify::new(),
            closing: AtomicBool::new(false),
            tasks: Mutex::default(),
            room,
            shows_notices: AtomicBool::new(false),
            editor: Mutex::default(),
        }
    }

    fn note_the_editor(&self, request: &InitializeRequest) {
        let editor = request.client_info.as_ref();
        *locked(&self.editor) = editor.map(|editor| format!("{} {}", editor.name, editor.version));
        let session = request.client_capabilities.session.as_ref();
        let shown = session.is_some_and(|session| session.notices.is_some());
        self.shows_notices.store(shown, Ordering::Relaxed);
    }

    /// Tells the editor its new session's id, and from then on what the session does.
    fn begin(
        self: &Arc<Self>,
        new: NewSession,
        request: NewSessionRequest,
        responder: Responder<NewSessionResponse>,
        editor: ConnectionTo<Client>,
    ) -> Result<(), Error> {
        let id = SessionId::new(new.id);
        let session = Arc::new(OpenSession {
            commands: new.handle.commands.clone(),
            skills: new.skills,
            answer: Mutex::new(None),
        });
        locked(&self.open).insert(id.clone(), Arc::clone(&session));
        if self.closing.load(Ordering::Relaxed) {
            // There is room: nobody else has had this session to send it anything.
            let _ = session.commands.try_send(Command::Close);
        }
        // The id goes first, since an editor drops an update for a session it does not know.
        let answered = responder.respond(NewSessionResponse::new(id.clone()));
        let telling = Telling {
            sessions: Arc::clone(self),
            session,
            id,
            editor,
            questions: new.questions,
        };
        let mut notices = new.notices;
        notices.extend(server_notices(&request.mcp_servers, &request.cwd));
        let updates = EventUpdates::new(request.cwd);
        locked(&self.tasks).spawn(telling.run(new.handle, updates, notices));
        answered
    }

    fn prompt(
        &self,
        request: &PromptRequest,
        responder: Responder<PromptResponse>,
    ) -> Result<(), Error> {
        let Some(session) = self.get(&request.session_id) else {
            return responder.respond_with_error(refused("this connection has no such session"));
        };
        let words = match prompt_words(&request.prompt) {
            Ok(words) => words,
            Err(problem) => return responder.respond_with_error(refused(problem.to_string())),
        };
        let words = with_called_skill(words, &session.skills);
        {
            let mut answer = locked(&session.answer);
            if answer.is_some() {
                let problem = "a prompt already runs in this session; cancel it first";
                return responder.respond_with_error(refused(problem));
            }
            *answer = Some(responder);
        }
        let problem = match session.commands.try_send(Command::Message(words)) {
            Ok(()) => return Ok(()),
            Err(TrySendError::Closed(_)) => "the session has ended",
            Err(TrySendError::Full(_)) => "the session is still stopping; send the prompt again",
        };
        session.answer_with(|responder| responder.respond_with_error(failed(problem)))
    }

    fn cancel(&self, id: &SessionId) {
        if let Some(session) = self.get(id) {
            // It fails once the session has ended, when there is nothing to cancel, or when its
            // queue is full. The queue then holds earlier cancels that the session has yet to
            // reach, and waiting here would keep every other message of the editor waiting.
            let _ = session.commands.try_send(Command::Cancel);
        }
    }

    fn get(&self, id: &SessionId) -> Option<Arc<OpenSession>> {
        locked(&self.open).get(id).cloned()
    }

    /// Cancels every prompt that runs, closes every session and waits until each has ended.
    /// Dropping the future ends the wait and no session, and a second call then picks it up.
    async fn close_all(&self) {
        // Before the sessions are listed, so each is either listed or sees this as it begins.
        self.closing.store(true, Ordering::Relaxed);
        let open: Vec<_> = locked(&self.open).values().cloned().collect();
        // All at once, since a session whose updates nobody reads may have no room for it yet.
        // Each send fails only once its session has ended.
        join_all(
            open.iter()
                .map(|session| session.commands.send(Command::Close)),
        )
        .await;
        while let Some(ended) = poll_fn(|context| locked(&self.tasks).poll_join_next(context)).await
        {
            if let Err(error) = ended
                && error.is_panic()
            {
                resume_unwind(error.into_panic());
            }
        }
    }
}

impl OpenSession {
    /// Answers the prompt that runs, if there is one.
    fn answer_with(
        &self,
        answer: impl FnOnce(Responder<PromptResponse>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let responder = locked(&self.answer).take();
        responder.map_or(Ok(()), answer)
    }
}

/// Tells the editor what one session does, until the session ends.
struct Telling {
    sessions: Arc<Sessions>,
    session: Arc<OpenSession>,
    id: SessionId,
    editor: ConnectionTo<Client>,
    questions: Questions,
}

/// The question that the editor's user has not answered yet.
struct OpenQuestion {
    asked: AskedQuestion,
    /// The editor's answer. Dropping it tells the editor that none is needed any more.
    answer: BoxFuture<'static, Result<RequestPermissionResponse, Error>>,
}

impl Telling {
    async fn run(
        self,
        mut handle: OpenSessionHandle,
        mut updates: EventUpdates,
        notices: Vec<String>,
    ) {
        self.offer_skills().await;
        for notice in notices {
            self.say(notice).await;
        }
        let mut open: Option<OpenQuestion> = None;
        let mut answered: Option<Question> = None;
        loop {
            let event = tokio::select! {
                event = handle.events.recv() => event,
                answer = answer_to(&mut open) => {
                    if let Some(OpenQuestion { asked, .. }) = open.take() {
                        // Only what the user picked says anything about later sessions.
                        let choice = self.picked(answer).await;
                        self.decide(asked.call_id, choice.unwrap_or(Decision::Refused));
                        answered = choice.map(|_| asked.question);
                    }
                    continue;
                }
            };
            let Some(event) = event else { break };
            let end = match &event {
                Event::Recorded(line) => match &line.entry {
                    Entry::PromptEnded { end, .. } => Some(end.clone()),
                    _ => None,
                },
                _ => None,
            };
            for told in updates.of(event) {
                match told {
                    Told::Update(update) => self.tell(*update).await,
                    Told::Notice(text) => self.say(text).await,
                    Told::Question(asked) => open = Some(self.ask(*asked).await),
                    Told::Decided { in_the_editor } => {
                        // Stopped before the user answered, the question is not theirs any more.
                        open = None;
                        if let Some(question) = answered.take()
                            && let Some(decision) = in_the_editor
                            && let Some(text) = (self.questions.answered)(&question, decision).await
                        {
                            self.say(text).await;
                        }
                    }
                }
            }
            if let Some(end) = end {
                self.answer(&end).await;
            }
        }
        // The prompt is answered before a panic carries on, or the editor would show it as
        // running for good.
        let ended = AssertUnwindSafe(handle.finish()).catch_unwind().await;
        let problem = match &ended {
            Ok(Ok(())) => "the session has ended".to_owned(),
            Ok(Err(error)) => error.to_string(),
            Err(_) => "a bug in Halter ended the session".to_owned(),
        };
        // Sending fails once the editor has gone, and then nobody waits for an answer.
        let _ = self
            .session
            .answer_with(|responder| responder.respond_with_error(failed(problem)));
        if let Err(panic) = ended {
            resume_unwind(panic);
        }
    }

    async fn answer(&self, end: &EndReason) {
        let answer = match prompt_end(end) {
            Ok((stop, words)) => {
                if let Some(words) = words {
                    self.say(words.to_owned()).await;
                }
                Ok(PromptResponse::new(stop))
            }
            Err(problem) => Err(failed(problem)),
        };
        // Sending fails once the editor has gone, and then nobody waits for an answer.
        let _ = self
            .session
            .answer_with(|responder| responder.respond_with_result(answer));
    }

    /// Tells the editor the skills its user can call with a slash.
    async fn offer_skills(&self) {
        if self.session.skills.is_empty() {
            return;
        }
        let commands = self.session.skills.iter().map(|skill| {
            let input = UnstructuredCommandInput::new("what to use it for");
            AvailableCommand::new(skill.name.clone(), skill.description.clone())
                .input(AvailableCommandInput::Unstructured(input))
        });
        let update = AvailableCommandsUpdate::new(commands.collect::<Vec<_>>());
        self.tell(SessionUpdate::AvailableCommandsUpdate(update))
            .await;
    }

    /// Has the editor put the question to its user, once it has read enough of what came before.
    async fn ask(&self, asked: AskedQuestion) -> OpenQuestion {
        let words = (self.questions.words)(&asked);
        let request = permission_request(self.id.clone(), &asked, &words);
        self.sessions.room.take().await;
        let answer = self.editor.send_request(request).block_task().boxed();
        OpenQuestion { asked, answer }
    }

    /// The answer the user picked. None when they picked none, or their editor could not ask.
    async fn picked(&self, answer: Result<RequestPermissionResponse, Error>) -> Option<Decision> {
        match answer {
            Ok(answer) => picked(&answer.outcome),
            Err(error) => {
                self.say(format!(
                    "Your editor could not ask you about this, so the answer is no: {error}."
                ))
                .await;
                None
            }
        }
    }

    /// Passes the answer about `call_id` on to the session.
    fn decide(&self, call_id: String, decision: Decision) {
        // It fails once the session has ended, or when its queue is full of cancels that the
        // session has yet to reach. Either way the call is not made.
        let _ = self
            .session
            .commands
            .try_send(Command::Decide { call_id, decision });
    }

    /// Tells the user something Halter itself has to say.
    async fn say(&self, text: String) {
        let update = if self.sessions.shows_notices.load(Ordering::Relaxed) {
            SessionUpdate::Notice(Notice::new(NoticeSeverity::Info, text))
        } else {
            // Between blank lines, since an editor may join it to the model's own words.
            let text = format!("\n\n**Halter:** {text}\n\n");
            SessionUpdate::AgentMessageChunk(ContentChunk::new(text.into()))
        };
        self.tell(update).await;
    }

    /// Sends the editor one update, once it has read enough of the ones before.
    async fn tell(&self, update: SessionUpdate) {
        self.sessions.room.take().await;
        // Sending fails once the editor has gone. The session still ends as it should.
        let _ = self
            .editor
            .send_notification(SessionNotification::new(self.id.clone(), update));
    }
}

/// The editor's answer to the `open` question. It never comes while none is open.
async fn answer_to(open: &mut Option<OpenQuestion>) -> Result<RequestPermissionResponse, Error> {
    match open {
        Some(question) => (&mut question.answer).await,
        None => pending().await,
    }
}

/// The value in `mutex`. A panic elsewhere leaves nothing half-changed in these.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
