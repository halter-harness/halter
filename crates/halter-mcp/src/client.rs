//! One open connection to a server, and the calls made over it.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use halter_core::pins::PinnedTool;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ClientCapabilities, ClientConfig, ClientRequest,
    DiscoverRequest, DiscoverRequestParams, Implementation, PingRequest, ProtocolVersion, Tool,
};
use rmcp::service::{
    ClientInitializeError, ClientLifecycleMode, RunningService, ServiceError,
    serve_client_with_lifecycle,
};
use rmcp::transport::Transport;
use rmcp::{ClientCacheConfig, RoleClient};
use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::answer::Answer;
use crate::fault::{Fault, ServerError};
use crate::hosted_server::HostedServer;
use crate::message_lines::MessageLines;
use crate::posted_messages::PostedMessages;
use crate::watched::Watched;

/// The most pages read of one list of tools. Real servers send one or two, and a list without an
/// end would fill Halter's memory.
const PAGE_LIMIT: usize = 16;

/// How a server's connection is opened, which depends on the version of the protocol it speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    /// The server is asked what it speaks, and every later request stands alone. New in the
    /// version of July 2026.
    Discover,
    /// The two sides agree on a version first. Every version before July 2026.
    Initialize,
}

/// A tool as a server describes it. Every word of it is the server's.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerTool {
    /// The name a call uses.
    pub name: String,
    /// What the server says the tool does.
    pub description: Option<String>,
    /// The JSON Schema of the tool's arguments.
    pub input_schema: Map<String, Value>,
    /// Whether the server marks the tool as one that changes nothing. A server can claim
    /// anything here, so it is for a person to see and never for a rule.
    pub claims_read_only: bool,
}

impl ServerTool {
    /// What the user approves of the tool: all of it that the model reads. A tool with no
    /// description is one with an empty description to the model.
    pub fn pinned(&self) -> PinnedTool {
        PinnedTool {
            description: self.description.clone().unwrap_or_default(),
            input_schema: Value::Object(self.input_schema.clone()),
        }
    }
}

/// How one call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEnd {
    /// The server answered, with a result or with an error.
    Answered(Answer),
    /// There was no connection to send it over, or no session to take it, so the server did
    /// nothing.
    NeverSent(Fault),
    /// The call went out and no answer came. The server may have done what it asked.
    Unanswered(Fault),
}

/// An open connection to one server.
///
/// It keeps no time limits. A caller that has waited long enough drops the future it waits on,
/// and the server is then told that the call is cancelled. Dropping the client closes the
/// connection, the server's input included, which tells a local server to end.
#[derive(Debug)]
pub struct Client {
    connection: RunningService<RoleClient, ClientConfig>,
    opening: Opening,
    watched: Arc<Watched>,
}

impl Client {
    /// Opens a connection over a server's output and input.
    ///
    /// Without a `known` opening the server is asked in the new way first. One that refuses, or
    /// says nothing for 10 seconds, is then opened in the old way over the same connection.
    ///
    /// Some servers can only be opened in the old way and still fail here: one that ends at a
    /// question it does not know, or that names only older versions in its answer. So when this
    /// fails without a `known` opening, the server is worth one more start with
    /// [`Opening::Initialize`].
    pub async fn open<R, W>(
        reader: R,
        writer: W,
        known: Option<Opening>,
    ) -> Result<Self, ServerError>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let watched = Arc::new(Watched::default());
        let lines = MessageLines::new(reader, writer, Arc::clone(&watched));
        Self::open_over(lines, watched, known).await
    }

    /// Opens a connection to a hosted server.
    ///
    /// Without a `known` opening the server is asked in the new way first. One that refuses, or
    /// says nothing for 8 seconds, is then opened in the old way.
    ///
    /// The server's words can repeat the key it was sent, so whoever shows an answer or an
    /// error of this client hides the key in it.
    pub async fn open_hosted(
        server: &HostedServer,
        known: Option<Opening>,
    ) -> Result<Self, ServerError> {
        let watched = Arc::new(Watched::default());
        let posts = PostedMessages::new(server, Arc::clone(&watched));
        Self::open_over(posts, watched, known).await
    }

    async fn open_over(
        messages: impl Transport<RoleClient> + 'static,
        watched: Arc<Watched>,
        known: Option<Opening>,
    ) -> Result<Self, ServerError> {
        let connection = serve_client_with_lifecycle(halter(), messages, lifecycle(known))
            .await
            .map_err(|error| opening_error(error, watched.fault.get().copied()))?;
        // The library keeps lists of tools and gives an old one when the server is gone.
        connection
            .set_response_cache_config(ClientCacheConfig::disabled())
            .await;
        let opening = if watched.initialized.load(Ordering::Acquire) {
            Opening::Initialize
        } else {
            Opening::Discover
        };
        Ok(Self {
            connection,
            opening,
            watched,
        })
    }

    /// The opening that worked, to pass to [`Client::open`] the next time.
    pub fn opening(&self) -> Opening {
        self.opening
    }

    /// Asks the server for its tools, in the order it lists them.
    pub async fn tools(&self) -> Result<Vec<ServerTool>, ServerError> {
        match self
            .connection
            .list_all_tools_with_max_pages(PAGE_LIMIT)
            .await
        {
            Ok(list) => Ok(list.items.into_iter().map(read_tool).collect()),
            Err(ServiceError::McpError(error)) => Err(ServerError::Refused(error.message.into())),
            Err(ServiceError::ListPaginationExceeded { max_pages }) => {
                Err(ServerError::TooManyPages(max_pages))
            }
            Err(error) => Err(self.broken_by(&error).into()),
        }
    }

    /// Sends one call and waits for its answer.
    ///
    /// Nothing is sent twice. Dropping the future tells the server that the call is cancelled,
    /// and the server may have finished it by then.
    pub async fn call(&self, tool: &str, arguments: Map<String, Value>) -> CallEnd {
        if let Some(&fault) = self.watched.fault.get() {
            return CallEnd::NeverSent(fault);
        }
        let call = CallToolRequestParams::new(tool.to_owned()).with_arguments(arguments);
        match self.connection.call_tool_once(call).await {
            Ok(CallToolResponse::Complete(result)) => {
                CallEnd::Answered(Answer::from_result(result))
            }
            Ok(CallToolResponse::InputRequired(_)) => CallEnd::Answered(Answer::failed(
                "The server stopped to ask for more input, which Halter does not offer.",
            )),
            // The other answer the library knows is a task to ask about later. Halter never says
            // that it takes those.
            Ok(_) => CallEnd::Unanswered(self.break_off(Fault::NotTheProtocol)),
            Err(ServiceError::McpError(error)) => CallEnd::Answered(Answer::failed(error.message)),
            Err(error) => match self.broken_by(&error) {
                // Either no connection was made, or the server turned the call away unread.
                fault @ (Fault::Unreachable | Fault::AddressRefused | Fault::SessionForgotten) => {
                    CallEnd::NeverSent(fault)
                }
                fault @ (Fault::Closed
                | Fault::NotTheProtocol
                | Fault::MessageTooLong
                | Fault::TooManyRequests) => CallEnd::Unanswered(fault),
            },
        }
    }

    /// Asks the server a question that does nothing, and says whether any answer came.
    ///
    /// It waits as long as the caller lets it. A server that is stuck in a call it was told to
    /// cancel does not answer.
    pub async fn answers(&self) -> bool {
        let question = match self.opening {
            Opening::Discover => {
                ClientRequest::DiscoverRequest(DiscoverRequest::new(DiscoverRequestParams {}))
            }
            Opening::Initialize => ClientRequest::PingRequest(PingRequest::default()),
        };
        matches!(
            self.connection.send_request(question).await,
            Ok(_) | Err(ServiceError::McpError(_))
        )
    }

    /// Closes the connection and waits until a hosted server was told that its session is over,
    /// for 2 seconds at most.
    pub(crate) async fn close(self) {
        // The library would first wait for a server that is stuck.
        self.watched.end_requests();
        // It fails only when the task that held the connection is gone, and the connection with
        // it.
        let _ = self.connection.cancel().await;
    }

    /// Closes a connection that failed under a request, and says what broke it.
    fn broken_by(&self, error: &ServiceError) -> Fault {
        match error {
            ServiceError::TransportClosed | ServiceError::TransportSend(_) => {
                self.break_off(Fault::Closed)
            }
            _ => self.break_off(Fault::NotTheProtocol),
        }
    }

    /// Closes the connection. The first thing that broke it is the one to report, so `fault` is
    /// kept only when nothing did before.
    fn break_off(&self, fault: Fault) -> Fault {
        // Kept first: another call that waits sees the connection close, and would keep that.
        let fault = *self.watched.fault.get_or_init(|| fault);
        self.connection.cancellation_token().cancel();
        fault
    }
}

/// What Halter tells a server about itself: its name, and that it can do nothing for a server.
/// So a request from the server is refused, or gets an empty list when it asks for folders.
fn halter() -> ClientConfig {
    ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("halter", env!("CARGO_PKG_VERSION")),
    )
    // Only the old opening sends this one, and a server answers it with the version it speaks.
    .with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
}

fn lifecycle(known: Option<Opening>) -> ClientLifecycleMode {
    let preferred_versions = vec![ProtocolVersion::LATEST];
    match known {
        None => ClientLifecycleMode::Auto {
            preferred_versions,
            legacy_version: None,
        },
        Some(Opening::Discover) => ClientLifecycleMode::Discover { preferred_versions },
        Some(Opening::Initialize) => ClientLifecycleMode::Initialize,
    }
}

fn opening_error(error: ClientInitializeError, fault: Option<Fault>) -> ServerError {
    if let Some(fault) = fault {
        return fault.into();
    }
    match error {
        ClientInitializeError::JsonRpcError(error) => ServerError::Refused(error.message.into()),
        ClientInitializeError::LegacyFallbackFailed { fallback, .. } => {
            opening_error(*fallback, None)
        }
        ClientInitializeError::NoCompatibleProtocolVersion {
            server_supported, ..
        } => ServerError::NoSharedVersion(
            server_supported
                .iter()
                .map(|version| version.as_str().to_owned())
                .collect(),
        ),
        ClientInitializeError::TransportError { .. } => Fault::Closed.into(),
        _ => Fault::NotTheProtocol.into(),
    }
}

fn read_tool(tool: Tool) -> ServerTool {
    ServerTool {
        name: tool.name.into(),
        description: tool.description.map(Into::into),
        input_schema: Arc::unwrap_or_clone(tool.input_schema),
        claims_read_only: tool.annotations.and_then(|claims| claims.read_only_hint) == Some(true),
    }
}
