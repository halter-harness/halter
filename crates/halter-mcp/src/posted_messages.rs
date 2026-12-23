//! The connection to a hosted server: each message is one HTTPS request, and the server's
//! messages come in the responses.

use std::collections::HashMap;
use std::future::ready;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::BoxStream;
use futures_util::{FutureExt, Stream, StreamExt, TryStreamExt};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{RequestBuilder, Response, StatusCode};
use rmcp::RoleClient;
use rmcp::model::{
    ClientJsonRpcMessage, ClientRequest, ErrorData, JsonRpcMessage, RequestId, ServerJsonRpcMessage,
};
use rmcp::transport::common::client_side_sse::FixedInterval;
use rmcp::transport::streamable_http_client::{
    SseError, StreamableHttpClient, StreamableHttpClientTransport,
    StreamableHttpClientTransportConfig, StreamableHttpClientWorker, StreamableHttpError,
    StreamableHttpPostResponse,
};
use rmcp::transport::{Transport, WorkerTransport};
use sse_stream::{Sse, SseStream};

use crate::fault::Fault;
use crate::hosted_server::{HostedServer, is_refused_address};
use crate::watched::{MESSAGE_LIMIT, Watched, read_message, with_readable_result};

const JSON: &str = "application/json";
const EVENTS: &str = "text/event-stream";

/// The header that names the session a server of the older versions opened.
const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");

/// How long a server gets to say what it speaks. The library asks for 10 seconds and then opens
/// the server in the old way, but its next request waits until this one has ended.
const DISCOVER_LIMIT: Duration = Duration::from_secs(8);

/// How long a server gets to take note that its session is over, which is also what a program on
/// this machine gets.
const GOODBYE_LIMIT: Duration = Duration::from_secs(2);

/// Sends Halter's messages to a hosted server and passes the server's on.
///
/// The library keeps the server's session and writes the headers that each version of the
/// protocol wants.
pub(crate) struct PostedMessages {
    messages: WorkerTransport<Worker>,
    watched: Arc<Watched>,
}

/// The library's own task can wait for a request long after nobody else does.
impl Drop for PostedMessages {
    fn drop(&mut self) {
        self.watched.end_requests();
    }
}

type Worker = StreamableHttpClientWorker<Posts>;

/// What a server says in one response, one event after the other.
type Events = BoxStream<'static, Result<Sse, SseError>>;

impl PostedMessages {
    pub(crate) fn new(server: &HostedServer, watched: Arc<Watched>) -> Self {
        let mut config = StreamableHttpClientTransportConfig::with_uri(server.url.as_str());
        // An answer that breaks off is told as such. Waiting to pick it up again would hold the
        // call for as long as the server likes.
        let mut never_again = FixedInterval::default();
        never_again.max_times = Some(0);
        config.retry_config = Arc::new(never_again);
        // The library would open a new session and send the call there. A server that forgot its
        // session may have changed, so its tools are compared first.
        config.reinit_on_expired_session = false;
        let posts = Posts {
            http: server.http.clone(),
            watched: Arc::clone(&watched),
        };
        Self {
            messages: StreamableHttpClientTransport::with_client(posts, config),
            watched,
        }
    }
}

impl Transport<RoleClient> for PostedMessages {
    type Error = StreamableHttpError<Fault>;

    fn send(
        &mut self,
        message: ClientJsonRpcMessage,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        let answering = self.watched.goes_out(&message);
        let sending = self.messages.send(message);
        async move {
            let _answering = answering;
            sending.await
        }
    }

    async fn receive(&mut self) -> Option<ServerJsonRpcMessage> {
        let message = with_readable_result(self.messages.receive().await?);
        match self.watched.came_in(message) {
            Ok(message) => Some(message),
            Err(fault) => {
                self.watched.fault.get_or_init(|| fault);
                None
            }
        }
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.messages.close().await
    }
}

/// Makes the requests, and reads what a server says in HTTP's own terms.
#[derive(Clone)]
pub(crate) struct Posts {
    http: reqwest::Client,
    watched: Arc<Watched>,
}

impl Posts {
    /// Sends `request` and waits for the start of the response.
    async fn send(request: RequestBuilder) -> Result<Response, Fault> {
        request.send().await.map_err(|error| {
            if is_refused_address(&error) {
                Fault::AddressRefused
            } else if error.is_connect() {
                Fault::Unreachable
            } else {
                Fault::Closed
            }
        })
    }

    /// The answer to the request `asked` that a `response` holds.
    async fn answer(
        &self,
        response: Response,
        asked: RequestId,
    ) -> Result<StreamableHttpPostResponse, Fault> {
        let status = response.status();
        let session = header(response.headers(), &SESSION).map(str::to_owned);
        let kind = media_type(response.headers());
        if status.is_success() && kind == EVENTS {
            let events = self.events(response, asked);
            return Ok(StreamableHttpPostResponse::Sse(events, session));
        }
        let message = if kind == JSON {
            let body = limited(response).try_concat().await;
            body.and_then(|body| read_message(&body))
        } else {
            Err(Fault::NotTheProtocol)
        };
        // Whatever number an answer has, it is the one to this request, because it came in the
        // response to it. An error can have none, when the server did not get to reading it.
        let answer = match message {
            Ok(Some(JsonRpcMessage::Error(mut error))) => {
                error.id = Some(asked);
                JsonRpcMessage::Error(error)
            }
            _ if !status.is_success() => {
                let error = ErrorData::invalid_request(meaning(status), None);
                ServerJsonRpcMessage::error(error, Some(asked))
            }
            Ok(Some(JsonRpcMessage::Response(mut answer))) => {
                answer.id = asked;
                JsonRpcMessage::Response(answer)
            }
            Ok(_) => return Err(Fault::NotTheProtocol),
            Err(fault) => return Err(fault),
        };
        Ok(StreamableHttpPostResponse::Json(answer, session))
    }

    /// The events of a `response`, up to the answer to the request `asked` or to the first one
    /// that breaks the protocol.
    fn events(&self, response: Response, asked: RequestId) -> Events {
        let watched = Arc::clone(&self.watched);
        SseStream::from_bytes_stream(limited(response).map_ok(Cursor::new))
            .scan(false, move |is_over, event| {
                // What goes wrong after the answer is no matter.
                if *is_over {
                    return ready(None);
                }
                let read = match event {
                    Ok(event) => read_event(event, &asked),
                    Err(error) => Err(broken_stream(&error)),
                };
                *is_over = !matches!(read, Ok((_, Holds::Other)));
                ready(Some(match read {
                    Ok((event, _)) => Ok(event),
                    Err(fault) => {
                        watched.fault.get_or_init(|| fault);
                        Err(SseError::Body(Box::new(fault)))
                    }
                }))
            })
            .take_until(Arc::clone(&self.watched).requests_end().boxed())
            .boxed()
    }
}

/// What an event of a response holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    Answer,
    Other,
}

/// Checks an event of the response to the request `asked`. An error can have no number, when the
/// server did not get to reading the request's, and is given it here.
fn read_event(mut event: Sse, asked: &RequestId) -> Result<(Sse, Holds), Fault> {
    // Servers send events of other names to keep the connection open.
    if !matches!(event.event.as_deref(), None | Some("" | "message")) {
        return Ok((event, Holds::Other));
    }
    let text = event.data.as_deref().unwrap_or_default();
    let holds = match read_message(text.as_bytes())? {
        Some(JsonRpcMessage::Response(_)) => Holds::Answer,
        Some(JsonRpcMessage::Error(mut error)) => {
            if error.id.is_none() {
                error.id = Some(asked.clone());
                let error: ServerJsonRpcMessage = JsonRpcMessage::Error(error);
                event.data = serde_json::to_string(&error).ok();
            }
            Holds::Answer
        }
        Some(JsonRpcMessage::Request(_) | JsonRpcMessage::Notification(_)) | None => Holds::Other,
    };
    Ok((event, holds))
}

/// What broke a stream of events.
fn broken_stream(error: &SseError) -> Fault {
    match error {
        SseError::Body(error) => match error.downcast_ref::<Fault>() {
            Some(&fault) => fault,
            None => Fault::Closed,
        },
        _ => Fault::NotTheProtocol,
    }
}

impl StreamableHttpClient for Posts {
    type Error = Fault;

    async fn post_message(
        &self,
        address: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        _key: Option<String>,
        headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Fault>> {
        let mut request = self
            .http
            .post(address.as_ref())
            .headers(headers.into_iter().collect())
            .header(ACCEPT, format!("{JSON}, {EVENTS}"))
            .header(CONTENT_TYPE, JSON)
            .body(serde_json::to_vec(&message)?);
        let in_a_session = session.is_some();
        if let Some(session) = session {
            request = request.header(SESSION, session.as_ref());
        }
        let JsonRpcMessage::Request(asked) = message else {
            // Nothing waits for an answer to any other message.
            let response = Self::send(request).await;
            let response = response.map_err(StreamableHttpError::Client)?;
            return if response.status().is_success() {
                Ok(StreamableHttpPostResponse::Accepted)
            } else {
                Err(StreamableHttpError::Client(Fault::NotTheProtocol))
            };
        };
        let is_first_question = matches!(asked.request, ClientRequest::DiscoverRequest(_));
        let read = async {
            let response = Self::send(request).await?;
            if in_a_session && response.status() == StatusCode::NOT_FOUND {
                return Err(Fault::SessionForgotten);
            }
            self.answer(response, asked.id.clone()).await
        };
        let read = tokio::select! {
            read = read => read,
            () = Arc::clone(&self.watched).requests_end() => Err(Fault::Closed),
            () = tokio::time::sleep(DISCOVER_LIMIT), if is_first_question => {
                let error = ErrorData::invalid_request("it did not say what it speaks", None);
                let answer = ServerJsonRpcMessage::error(error, Some(asked.id));
                Ok(StreamableHttpPostResponse::Json(answer, None))
            }
        };
        read.map_err(|fault| {
            self.watched.fault.get_or_init(|| fault);
            StreamableHttpError::Client(fault)
        })
    }

    async fn delete_session(
        &self,
        address: Arc<str>,
        session: Arc<str>,
        _key: Option<String>,
        headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), StreamableHttpError<Fault>> {
        let request = self
            .http
            .delete(address.as_ref())
            .headers(headers.into_iter().collect())
            .header(SESSION, session.as_ref());
        // A server may keep its sessions until they run out, so nothing it says is a failure.
        let _ = tokio::time::timeout(GOODBYE_LIMIT, Self::send(request)).await;
        Ok(())
    }

    /// Never opens one: a stream like this carries what a server says unasked, and Halter has
    /// no use for that.
    fn get_stream(
        &self,
        _address: Arc<str>,
        _session: Option<Arc<str>>,
        _last_event: Option<String>,
        _key: Option<String>,
        _headers: HashMap<HeaderName, HeaderValue>,
    ) -> impl Future<Output = Result<Events, StreamableHttpError<Fault>>> + Send + '_ {
        ready(Err(StreamableHttpError::ServerDoesNotSupportSse))
    }
}

/// The body of `response`, up to the limit for one message. A server that answers in events may
/// send others before the answer, and all of them together have to stay under it.
fn limited(response: Response) -> impl Stream<Item = Result<Vec<u8>, Fault>> + Send + 'static {
    let mut read = 0;
    response.bytes_stream().map(move |part| {
        let part = part.map_err(|_| Fault::Closed)?;
        read += part.len();
        if read > MESSAGE_LIMIT {
            return Err(Fault::MessageTooLong);
        }
        Ok(part.to_vec())
    })
}

/// What a response that is no success tells, for the model or the user to act on.
fn meaning(status: StatusCode) -> String {
    let what = match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            ", so the server's key is missing or not accepted"
        }
        StatusCode::TOO_MANY_REQUESTS => ", so the server takes no more requests for now",
        status if status.is_redirection() => {
            ", so the server points to another address, which Halter doesn't follow"
        }
        status if status.is_server_error() => {
            ", so the server failed, and it may have done part of what it was asked"
        }
        _ => "",
    };
    format!("HTTP status {status}{what}")
}

/// What kind of text a response holds, without its parameters.
fn media_type(headers: &HeaderMap) -> String {
    let kind = header(headers, &CONTENT_TYPE).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default();
    kind.trim().to_ascii_lowercase()
}

fn header<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}
