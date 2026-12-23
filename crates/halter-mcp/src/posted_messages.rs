//! The connection to a hosted server: each message is one HTTPS request, and the server's
//! messages come in the responses.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use futures_util::stream::BoxStream;
use futures_util::{Stream, StreamExt, TryStreamExt};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{RequestBuilder, Response, StatusCode};
use rmcp::RoleClient;
use rmcp::model::{
    ClientJsonRpcMessage, ErrorData, JsonRpcMessage, RequestId, ServerJsonRpcMessage,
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

/// Sends Halter's messages to a hosted server and passes the server's on.
///
/// The library keeps the server's session and writes the headers that each version of the
/// protocol wants. When a server has forgotten the session, which it says instead of taking the
/// message, the library opens a new one and sends that message there.
pub(crate) struct PostedMessages {
    messages: WorkerTransport<Worker>,
    watched: Arc<Watched>,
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
            let events = self.events(response);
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

    /// The events of a `response`, up to the first one that is not a message of the protocol.
    fn events(&self, response: Response) -> Events {
        let watched = Arc::clone(&self.watched);
        SseStream::from_bytes_stream(limited(response).map_ok(Cursor::new))
            .map(move |event| {
                let read = event.and_then(|event| {
                    let text = event.data.as_deref().unwrap_or_default();
                    match read_message(text.as_bytes()) {
                        Ok(_) => Ok(event),
                        Err(fault) => Err(SseError::Body(Box::new(fault))),
                    }
                });
                if let Err(SseError::Body(error)) = &read
                    && let Some(&fault) = error.downcast_ref::<Fault>()
                {
                    watched.fault.get_or_init(|| fault);
                }
                read
            })
            .boxed()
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
        let read = async {
            let response = Self::send(request).await?;
            if in_a_session && response.status() == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            self.answer(response, asked.id).await.map(Some)
        };
        match read.await {
            Ok(Some(answer)) => Ok(answer),
            Ok(None) => Err(StreamableHttpError::SessionExpired),
            Err(fault) => {
                self.watched.fault.get_or_init(|| fault);
                Err(StreamableHttpError::Client(fault))
            }
        }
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
        // A server may keep its sessions until they run out, so whatever it says is fine.
        Self::send(request)
            .await
            .map(|_| ())
            .map_err(StreamableHttpError::Client)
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
        std::future::ready(Err(StreamableHttpError::ServerDoesNotSupportSse))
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
