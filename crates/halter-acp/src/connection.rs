//! One editor's connection: what it asks, the sessions it opened and what each one answers.

use std::any::Any;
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
    CancelNotification, CloseSessionRequest, CloseSessionResponse, ContentChunk, Implementation,
    InitializeRequest, InitializeResponse, ListSessionsRequest, LoadSessionRequest,
    LoadSessionResponse, McpServer, NewSessionRequest, NewSessionResponse, Notice, NoticeSeverity,
    PromptCapabilities, PromptRequest, PromptResponse, RequestPermissionResponse,
    ResumeSessionRequest, ResumeSessionResponse, SessionCapabilities, SessionCloseCapabilities,
    SessionId, SessionListCapabilities, SessionNotification, SessionResumeCapabilities,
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
use halter_core::event::{EndReason, Entry, Line};
use halter_core::picture::SavedPicture;
use halter_core::rewind_targets::unfinished_rewind;
use halter_core::session::{Command, Event, KeptMessage, OpenSessionHandle, SessionError};
use halter_core::session_list::cut_off;
use halter_core::when_asked::WhenAsked;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::JoinSet;

use crate::editor_lines::{Room, editor_lines};
use crate::event_updates::{EventUpdates, Told, prompt_end};
use crate::listed_sessions::{EarlierSession, listed};
use crate::offered_servers::server_notices;
use crate::prompt_pictures::{PromptRead, ReadsPicture, UnreadPrompt};
use crate::prompt_words::{PromptPart, PromptWords, prompt_words, with_called_skill};
use crate::question::{AskedQuestion, QuestionWords, permission_request, picked};
use crate::shown_pictures::with_pictures;

/// How long an editor that stops Halter, or closes its end, may leave a line unread. One that
/// has gone without closing the connection must not keep Halter alive.
const LONGEST_UNREAD: Duration = Duration::from_secs(5);

/// The error for a folder that is not told from the root down.
const CWD_IS_RELATIVE: &str = "cwd must be an absolute path";

/// The error for a session that was never opened here, or was closed.
const NO_SUCH_SESSION: &str = "this connection has no such session";

/// The error for a prompt to a session that has ended.
const SESSION_ENDED: &str = "the session has ended";

/// What the user should know of a prompt that an earlier process left.
const CARRIED_ON: &str = "The last prompt was cut off before it was done. Your next message \
                          carries on from there.";

/// What the user should know of a rewind that an earlier process left.
const REWIND_FINISHED: &str = "A rewind of this session was cut off part way. Halter has now \
                               finished it.";

/// What an editor asks for when it opens a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    /// The folder the session works in, by an absolute path.
    pub workspace: PathBuf,
    /// The id of the stopped session to open again, or none for a new one.
    pub again: Option<String>,
    /// What the editor calls itself, with its version, or none when it doesn't say.
    pub editor: Option<String>,
}

/// A session opened for the editor.
pub struct OpenedSession {
    /// The session's id.
    pub id: String,
    /// The running session.
    pub handle: OpenSessionHandle,
    /// Its record from before it was opened again, and nothing for a new one.
    pub earlier: Vec<Line>,
    /// What the user should know before the first prompt, one sentence or two each.
    pub notices: Vec<String>,
    /// The skills the user can call with a slash and their names.
    pub skills: Vec<CallableSkill>,
    /// Its folder, where its pictures are saved.
    pub folder: PathBuf,
    /// Reads a picture that comes with a prompt.
    pub reads_picture: ReadsPicture,
    /// How its questions are put and what an answer changes beyond the session.
    pub questions: Questions,
    /// Clears away what the session leaves behind. Awaited once it has ended, however it ended.
    pub tidy: BoxFuture<'static, ()>,
    /// Told as Halter begins to work on a prompt.
    pub at_work: AtWork,
}

/// Called as a session begins to work on a prompt. What it gives back is dropped while a question
/// waits for the user, after which it is called again, and once the prompt or the session ends.
pub type AtWork = Box<dyn Fn() -> Box<dyn Any + Send> + Send + Sync>;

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
    /// Who answers them, in the process that runs the session now.
    pub when_asked: WhenAsked,
    /// Whether it is a person who answers in the editor for certain, and not a setting there.
    pub certain_person: bool,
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
/// `open` opens a session as the editor asks, or says why it can't. `list` gives the user's
/// earlier sessions, those of one folder when it is given one, or says why it can't. `version`
/// is Halter's own.
///
/// A caller can rely on this:
/// - `open` is never asked for a session that this connection has open.
/// - An editor that loads a session gets its whole conversation first. One that resumes it has
///   the conversation already and gets none of it.
/// - An editor hears that a session is closed once its record is complete and nothing of it runs.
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
/// - A prompt with pictures runs once each was read. One that can't be read fails the prompt, and a
///   cancel or a close stops the reading.
/// - MCP servers the editor passes along are never started. The user is told of each.
///
/// # Panics
///
/// When a session's task panicked, which is a bug in Halter, the panic carries on here.
pub async fn serve<O, F, L, G>(
    input: impl AsyncRead + Unpin + Send + 'static,
    output: impl AsyncWrite + Unpin + Send + 'static,
    version: &str,
    clock: impl Clock,
    open: O,
    list: L,
    stop: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ConnectionError>
where
    O: Fn(Opening) -> F + Send + Sync + 'static,
    F: Future<Output = Result<OpenedSession, String>> + Send + 'static,
    L: Fn(Option<PathBuf>) -> G + Send + Sync + 'static,
    G: Future<Output = Result<Vec<EarlierSession>, String>> + Send + 'static,
{
    let room = Room::new();
    let sessions = Arc::new(Sessions::new(room.clone()));
    let ended = {
        let served = connect(
            editor_lines(input, output, room.clone(), stop),
            version.to_owned(),
            Arc::clone(&sessions),
            open,
            list,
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
async fn connect<O, F, L, G>(
    lines: impl agent_client_protocol::ConnectTo<Agent>,
    version: String,
    sessions: Arc<Sessions>,
    open: O,
    list: L,
) -> Result<(), Error>
where
    O: Fn(Opening) -> F + Send + Sync + 'static,
    F: Future<Output = Result<OpenedSession, String>> + Send + 'static,
    L: Fn(Option<PathBuf>) -> G + Send + Sync + 'static,
    G: Future<Output = Result<Vec<EarlierSession>, String>> + Send + 'static,
{
    let greeted = Arc::clone(&sessions);
    let open = Arc::new(open);
    let (opened, loaded, resumed) = (Arc::clone(&open), Arc::clone(&open), open);
    let (opening, loading, resuming) = (
        Arc::clone(&sessions),
        Arc::clone(&sessions),
        Arc::clone(&sessions),
    );
    let closed = Arc::clone(&sessions);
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
            async move |request: NewSessionRequest, responder, editor| {
                let asked = AskedToOpen {
                    cwd: request.cwd,
                    servers: request.mcp_servers,
                    answer: ToOpening::New(responder),
                };
                opening.open(asked, &*opened, &editor)
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: LoadSessionRequest, responder, editor| {
                let asked = AskedToOpen {
                    cwd: request.cwd,
                    servers: request.mcp_servers,
                    answer: ToOpening::Load(request.session_id, responder),
                };
                loading.open(asked, &*loaded, &editor)
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: ResumeSessionRequest, responder, editor| {
                let asked = AskedToOpen {
                    cwd: request.cwd,
                    servers: request.mcp_servers,
                    answer: ToOpening::Resume(request.session_id, responder),
                };
                resuming.open(asked, &*resumed, &editor)
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: ListSessionsRequest, responder, editor: ConnectionTo<Client>| {
                if request.cursor.is_some() {
                    let problem = "there is no further page: every session was in the first one";
                    return responder.respond_with_error(refused(problem));
                }
                if request.cwd.as_ref().is_some_and(|cwd| !cwd.is_absolute()) {
                    return responder.respond_with_error(refused(CWD_IS_RELATIVE));
                }
                // Reading many records can take a while, and the sessions that run go on.
                let sessions = list(request.cwd);
                editor.spawn(async move {
                    let listed = sessions.await.map(listed).map_err(failed);
                    responder.respond_with_result(listed)
                })
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: CloseSessionRequest, responder, _editor| {
                closed.close(&request.session_id, responder)
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: PromptRequest, responder, _editor| {
                prompted.prompt(request, responder)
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

/// What Halter says of itself: version 1 of the protocol, prompts with text files and pictures, and
/// earlier sessions that can be listed, opened again and closed.
fn introduction(version: &str) -> InitializeResponse {
    let prompts = PromptCapabilities::new().embedded_context(true).image(true);
    let sessions = SessionCapabilities::new()
        .list(SessionListCapabilities::new())
        .resume(SessionResumeCapabilities::new())
        .close(SessionCloseCapabilities::new());
    let capabilities = AgentCapabilities::new()
        .load_session(true)
        .prompt_capabilities(prompts)
        .session_capabilities(sessions);
    InitializeResponse::new(ProtocolVersion::V1)
        .agent_capabilities(capabilities)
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
    /// Takes a prompt with pictures, which the session's task reads before it sends it.
    unread: Sender<UnreadPrompt>,
    /// How far the prompt that `answer` belongs to has come.
    prompt: Mutex<PromptStage>,
    /// The answer to the editor that closes the session, until it is sent.
    closed: Mutex<Option<Responder<CloseSessionResponse>>>,
}

/// What an editor asks of a session it opens, new or again.
struct AskedToOpen {
    cwd: PathBuf,
    /// The MCP servers it offers.
    servers: Vec<McpServer>,
    answer: ToOpening,
}

/// The answer to the editor that opens a session, with the id of the one it opens again.
enum ToOpening {
    New(Responder<NewSessionResponse>),
    Load(SessionId, Responder<LoadSessionResponse>),
    Resume(SessionId, Responder<ResumeSessionResponse>),
}

impl ToOpening {
    fn again(&self) -> Option<&SessionId> {
        match self {
            ToOpening::New(_) => None,
            ToOpening::Load(id, _) | ToOpening::Resume(id, _) => Some(id),
        }
    }

    /// Tells the editor that the session `opened` is open.
    fn respond(self, opened: &SessionId) -> Result<(), Error> {
        match self {
            ToOpening::New(responder) => responder.respond(NewSessionResponse::new(opened.clone())),
            ToOpening::Load(_, responder) => responder.respond(LoadSessionResponse::new()),
            ToOpening::Resume(_, responder) => responder.respond(ResumeSessionResponse::new()),
        }
    }

    fn respond_with_error(self, error: Error) -> Result<(), Error> {
        match self {
            ToOpening::New(responder) => responder.respond_with_error(error),
            ToOpening::Load(_, responder) => responder.respond_with_error(error),
            ToOpening::Resume(_, responder) => responder.respond_with_error(error),
        }
    }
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

    /// Opens a session with `open` as the editor `asked`, and from then on tells the editor what
    /// it does.
    fn open<F>(
        self: &Arc<Self>,
        asked: AskedToOpen,
        open: &(impl Fn(Opening) -> F + ?Sized),
        editor: &ConnectionTo<Client>,
    ) -> Result<(), Error>
    where
        F: Future<Output = Result<OpenedSession, String>> + Send + 'static,
    {
        if !asked.cwd.is_absolute() {
            return asked.answer.respond_with_error(refused(CWD_IS_RELATIVE));
        }
        let again = asked.answer.again();
        if let Some(id) = again
            && let Some(session) = self.get(id)
            && !session.commands.is_closed()
        {
            let problem = "this session is open here already";
            return asked.answer.respond_with_error(refused(problem));
        }
        // Opening one can take seconds, and a cancel for another session must not wait.
        let opened = open(Opening {
            workspace: asked.cwd.clone(),
            again: again.map(ToString::to_string),
            editor: locked(&self.editor).clone(),
        });
        let sessions = Arc::clone(self);
        let connection = editor.clone();
        editor.spawn(async move {
            match opened.await {
                Ok(session) => {
                    sessions.begin(session, asked, connection);
                    Ok(())
                }
                Err(problem) => asked.answer.respond_with_error(failed(problem)),
            }
        })
    }

    /// Has a task of its own tell the editor that the session is open and what it does.
    fn begin(
        self: &Arc<Self>,
        opened: OpenedSession,
        asked: AskedToOpen,
        editor: ConnectionTo<Client>,
    ) {
        let id = SessionId::new(opened.id);
        // One prompt at a time runs, so there is room for each.
        let (unread, prompts) = mpsc::channel(1);
        let session = Arc::new(OpenSession {
            commands: opened.handle.commands.clone(),
            skills: opened.skills,
            answer: Mutex::new(None),
            unread,
            prompt: Mutex::new(PromptStage::Sent),
            closed: Mutex::new(None),
        });
        locked(&self.open).insert(id.clone(), Arc::clone(&session));
        if self.closing.load(Ordering::Relaxed) {
            // There is room: nobody else has had this session to send it anything.
            let _ = session.commands.try_send(Command::Close);
        }
        let mut notices = opened.notices;
        notices.extend(server_notices(&asked.servers, &asked.cwd));
        let telling = Telling {
            sessions: Arc::clone(self),
            session,
            id,
            editor,
            questions: opened.questions,
            at_work: opened.at_work,
            prompts,
            folder: opened.folder,
            reads_picture: opened.reads_picture,
        };
        let updates = EventUpdates::new(asked.cwd, telling.questions.when_asked);
        let begun = telling.run(
            opened.handle,
            updates,
            opened.earlier,
            asked.answer,
            notices,
            opened.tidy,
        );
        locked(&self.tasks).spawn(begun);
    }

    fn prompt(
        &self,
        request: PromptRequest,
        responder: Responder<PromptResponse>,
    ) -> Result<(), Error> {
        let Some(session) = self.get(&request.session_id) else {
            return responder.respond_with_error(refused(NO_SUCH_SESSION));
        };
        let words = match prompt_words(request.prompt) {
            Ok(words) => words,
            Err(problem) => return responder.respond_with_error(refused(problem.to_string())),
        };
        {
            let mut answer = locked(&session.answer);
            if answer.is_some() {
                let problem = "a prompt already runs in this session; cancel it first";
                return responder.respond_with_error(refused(problem));
            }
            *answer = Some(responder);
        }
        let sent = match words {
            PromptWords::Text(text) => {
                *locked(&session.prompt) = PromptStage::Sent;
                let text = with_called_skill(text, &session.skills);
                session.send(Command::Message(text))
            }
            PromptWords::WithPictures { words, parts } => {
                let words = with_called_skill(words, &session.skills);
                session.read_first(words, parts)
            }
        };
        sent.or_else(|problem| {
            session.answer_with(|responder| responder.respond_with_error(failed(problem)))
        })
    }

    /// Closes the session, which cancels what runs in it. The editor is answered once it has
    /// ended.
    fn close(
        &self,
        id: &SessionId,
        responder: Responder<CloseSessionResponse>,
    ) -> Result<(), Error> {
        let Some(session) = self.get(id) else {
            return responder.respond_with_error(refused(NO_SUCH_SESSION));
        };
        *locked(&session.closed) = Some(responder);
        session.stop_reading();
        match session.commands.try_send(Command::Close) {
            Ok(()) => {
                locked(&self.open).remove(id);
                Ok(())
            }
            Err(TrySendError::Closed(_)) => {
                locked(&self.open).remove(id);
                session.answer_to_close()
            }
            Err(TrySendError::Full(_)) => {
                let problem = "the session is still stopping; close it again";
                let responder = locked(&session.closed).take();
                responder.map_or(Ok(()), |responder| {
                    responder.respond_with_error(failed(problem))
                })
            }
        }
    }

    fn cancel(&self, id: &SessionId) {
        // With no prompt of this editor under way a cancel would end the one that an earlier
        // process left, which the next message is to carry on.
        if let Some(session) = self.get(id)
            && locked(&session.answer).is_some()
            && !session.stop_reading()
        {
            // This fails once the session has ended, when there is nothing to cancel, or when its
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
        for session in &open {
            session.stop_reading();
        }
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
    /// Sends the session the `command` that brings a prompt, or says why it can't.
    fn send(&self, command: Command) -> Result<(), &'static str> {
        self.commands
            .try_send(command)
            .map_err(|error| match error {
                TrySendError::Closed(_) => SESSION_ENDED,
                TrySendError::Full(_) => "the session is still stopping; send the prompt again",
            })
    }

    /// Has the session's task read the pictures among `parts` and then send the prompt.
    fn read_first(&self, words: String, parts: Vec<PromptPart>) -> Result<(), &'static str> {
        let (stop, cancelled) = oneshot::channel();
        *locked(&self.prompt) = PromptStage::BeingRead { stop };
        let prompt = UnreadPrompt {
            words,
            parts,
            cancelled,
        };
        self.unread.try_send(prompt).map_err(|_| {
            self.stop_reading();
            SESSION_ENDED
        })
    }

    /// Stops the last prompt when its pictures are still being read, and says whether it is stopped
    /// before it reached the session, now or earlier.
    fn stop_reading(&self) -> bool {
        let mut prompt = locked(&self.prompt);
        match std::mem::replace(&mut *prompt, PromptStage::Stopped) {
            PromptStage::BeingRead { stop } => {
                drop(stop);
                true
            }
            PromptStage::Stopped => true,
            PromptStage::Sent => {
                *prompt = PromptStage::Sent;
                false
            }
        }
    }

    /// Whether the last prompt was stopped before it reached the session.
    fn is_stopped(&self) -> bool {
        matches!(*locked(&self.prompt), PromptStage::Stopped)
    }

    /// Sends the session the `message` whose pictures are read, unless that was stopped. No cancel can
    /// come between the two.
    fn send_read(&self, message: KeptMessage) -> Result<(), NotSent> {
        let mut prompt = locked(&self.prompt);
        if let PromptStage::Stopped = *prompt {
            return Err(NotSent::Cancelled);
        }
        *prompt = PromptStage::Sent;
        self.send(Command::MessageWithFiles(message))
            .map_err(NotSent::Failed)
    }

    /// Answers the prompt that runs, if there is one.
    fn answer_with(
        &self,
        answer: impl FnOnce(Responder<PromptResponse>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let responder = locked(&self.answer).take();
        responder.map_or(Ok(()), answer)
    }

    /// Tells the editor that closes the session that it is closed.
    fn answer_to_close(&self) -> Result<(), Error> {
        let responder = locked(&self.closed).take();
        responder.map_or(Ok(()), |responder| {
            responder.respond(CloseSessionResponse::new())
        })
    }
}

/// How far a prompt of the editor has come.
enum PromptStage {
    /// The session has it.
    Sent,
    /// Its pictures are read first. Dropping `stop` ends that.
    BeingRead { stop: oneshot::Sender<()> },
    /// It was stopped before the session had it, so there is nothing to cancel there.
    Stopped,
}

/// Why a prompt with pictures did not reach its session.
enum NotSent {
    Cancelled,
    Failed(&'static str),
}

/// Tells the editor what one session does, until the session ends.
struct Telling {
    sessions: Arc<Sessions>,
    session: Arc<OpenSession>,
    id: SessionId,
    editor: ConnectionTo<Client>,
    questions: Questions,
    at_work: AtWork,
    /// The prompts whose pictures are to be read.
    prompts: Receiver<UnreadPrompt>,
    folder: PathBuf,
    reads_picture: ReadsPicture,
}

/// The question that the editor's user has not answered yet.
struct OpenQuestion {
    asked: AskedQuestion,
    /// The editor's answer. Dropping it tells the editor that none is needed any more.
    answer: BoxFuture<'static, Result<RequestPermissionResponse, Error>>,
}

impl Telling {
    /// Shows an editor that loads the session its `earlier` lines, answers the one that opens it
    /// with `opened`, and says what the user should know. Then it tells what the session does.
    async fn run(
        mut self,
        mut handle: OpenSessionHandle,
        mut updates: EventUpdates,
        mut earlier: Vec<Line>,
        opened: ToOpening,
        mut notices: Vec<String>,
        tidy: BoxFuture<'static, ()>,
    ) {
        if unfinished_rewind(&earlier).is_some() {
            // The session finishes it first, and the conversation is the one that is left.
            finish_the_rewind(&mut handle, &mut earlier).await;
            notices.push(REWIND_FINISHED.to_owned());
        }
        let conversation = updates.catch_up(&earlier);
        if let ToOpening::Load(..) = &opened {
            self.show(conversation).await;
        }
        // An editor drops what it is told of a session before it knows its id. Sending fails once
        // the editor has gone, and the session still ends as it should.
        let _ = opened.respond(&self.id);
        let left_open = updates.settle_left_open(self.questions.certain_person);
        if cut_off(&earlier) {
            let words = [CARRIED_ON].into_iter().chain(left_open);
            notices.push(words.collect::<Vec<_>>().join(" "));
        }
        self.offer_skills().await;
        for notice in notices {
            self.say(notice).await;
        }
        let mut open: Option<OpenQuestion> = None;
        let mut answered: Option<Question> = None;
        let mut reading: Option<BoxFuture<'static, PromptRead>> = None;
        // Whether the prompt the editor sent has begun. Before it does, the end of a prompt is
        // that of one an earlier process had all but ended.
        let mut begun = false;
        let mut working = None;
        loop {
            let event = tokio::select! {
                event = handle.events.recv() => event,
                Some(prompt) = self.prompts.recv() => {
                    let reads = Arc::clone(&self.reads_picture);
                    reading = Some(prompt.read(reads, handle.files.clone()).boxed());
                    continue;
                }
                read = read_prompt(&mut reading) => {
                    reading = None;
                    self.send_or_answer(read).await;
                    continue;
                }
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
            let mut end = None;
            if let Event::Recorded(line) = &event {
                if let Entry::PromptStarted { .. } | Entry::UserMessage { .. } = &line.entry {
                    begun = true;
                }
                if let Entry::PromptEnded { end: why, .. } = &line.entry {
                    end = std::mem::take(&mut begun).then(|| why.clone());
                }
            }
            for told in updates.of(event) {
                match told {
                    Told::Update(update) => self.tell(*update).await,
                    Told::WithPictures { update, pictures } => {
                        self.tell_with_pictures(*update, pictures).await;
                    }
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
            working = (begun && open.is_none())
                .then(|| working.take().unwrap_or_else(|| (self.at_work)()));
            if let Some(end) = end {
                self.answer(&end).await;
            }
        }
        drop(working);
        // From here on a prompt is refused as it comes.
        self.prompts.close();
        let was_waiting = reading.take().is_some() || self.prompts.try_recv().is_ok();
        if was_waiting && self.session.is_stopped() {
            self.answer(&EndReason::Cancelled).await;
        }
        // The prompt is answered before a panic carries on, or the editor would show it as
        // running for good.
        let ended = AssertUnwindSafe(handle.finish()).catch_unwind().await;
        let problem = why_ended(&ended);
        // Sending fails once the editor has gone, and then nobody waits for an answer.
        let _ = self
            .session
            .answer_with(|responder| responder.respond_with_error(failed(problem)));
        tidy.await;
        let _ = self.session.answer_to_close();
        if let Err(panic) = ended {
            resume_unwind(panic);
        }
    }

    /// Sends the session a prompt whose pictures are read, or answers it when it can't be sent.
    async fn send_or_answer(&self, read: PromptRead) {
        let (message, notices) = match read {
            PromptRead::Ready { message, notices } => (message, notices),
            PromptRead::Cancelled => return self.answer(&EndReason::Cancelled).await,
            PromptRead::Unreadable(problem) => {
                // Sending fails once the editor has gone, and then nobody waits for an answer.
                let _ = self
                    .session
                    .answer_with(|responder| responder.respond_with_error(refused(problem)));
                return;
            }
        };
        match self.session.send_read(message) {
            Ok(()) => {
                for notice in notices {
                    self.say(notice).await;
                }
            }
            Err(NotSent::Cancelled) => self.answer(&EndReason::Cancelled).await,
            Err(NotSent::Failed(problem)) => {
                let _ = self
                    .session
                    .answer_with(|responder| responder.respond_with_error(failed(problem)));
            }
        }
    }

    /// Shows the editor the conversation so far of a session it loads.
    async fn show(&self, conversation: Vec<Told>) {
        for told in conversation {
            match told {
                Told::Update(update) => self.tell(*update).await,
                Told::WithPictures { update, pictures } => {
                    self.tell_with_pictures(*update, pictures).await;
                }
                Told::Notice(text) => self.say(text).await,
                // It is asked again when its prompt is carried on.
                Told::Question(_) | Told::Decided { .. } => {}
            }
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

    /// Sends the editor `update` with `pictures` of the session's folder.
    async fn tell_with_pictures(&self, update: SessionUpdate, pictures: Vec<SavedPicture>) {
        for update in with_pictures(update, pictures, &self.folder).await {
            self.tell(update).await;
        }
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

/// What a prompt is answered with once its session has `ended`.
fn why_ended<P>(ended: &Result<Result<(), SessionError>, P>) -> String {
    match ended {
        Ok(Ok(())) => SESSION_ENDED.to_owned(),
        Ok(Err(error)) => error.to_string(),
        Err(_) => "a bug in Halter ended the session".to_owned(),
    }
}

/// Adds to `earlier` what the session writes up to the end of the rewind it finishes first. A
/// session that fails at it ends here.
async fn finish_the_rewind(handle: &mut OpenSessionHandle, earlier: &mut Vec<Line>) {
    while unfinished_rewind(earlier).is_some()
        && let Some(event) = handle.events.recv().await
    {
        if let Event::Recorded(line) = event {
            earlier.push(line);
        }
    }
}

/// What comes of reading a prompt. It never comes while none is read.
async fn read_prompt(reading: &mut Option<BoxFuture<'static, PromptRead>>) -> PromptRead {
    match reading {
        Some(reading) => reading.await,
        None => pending().await,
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
