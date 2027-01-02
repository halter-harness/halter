//! A tunnel to a server that one of the command's keys belongs to. The proxy ends the client's
//! encryption, fills the key in and encrypts the request anew for the server.

use std::io;
use std::sync::Arc;

use rustls::pki_types::ServerName;
use rustls::server::Acceptor;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio_rustls::{LazyConfigAcceptor, TlsConnector, client, server};

use crate::clock::Clock;
use crate::proxy::certificates::{CertificateAuthority, TrustedServers};
use crate::proxy::keys_in_use::{KeysForServer, KeysInUse, Pushes};
use crate::proxy::opened_request::{OpenedRequest, RequestRefusal};
use crate::proxy::{CONNECT_TIME_LIMIT, HEAD_TIME_LIMIT, Reply, host_text, reply};
use crate::request_target::{Target, TargetHost};

/// What the proxy opens tunnels with.
pub(crate) struct TunnelOpener {
    pub(crate) keys: Arc<KeysInUse>,
    pub(crate) authority: Arc<CertificateAuthority>,
    pub(crate) trusted: TrustedServers,
}

/// The two connections of a tunnel, before the client has been told that it stands.
pub(crate) struct Ends<S> {
    pub(crate) client: S,
    /// What the client sent after its request for the tunnel.
    pub(crate) sent_already: Vec<u8>,
    pub(crate) server: TcpStream,
}

impl TunnelOpener {
    /// Carries one request through the tunnel to `target` with `keys` filled in, and closes both
    /// ends. When the command of `keys` ends, both are closed wherever the request stands.
    pub(crate) async fn carry(
        &self,
        clock: &impl Clock,
        ends: Ends<impl AsyncRead + AsyncWrite + Unpin>,
        target: &Target,
        keys: &KeysForServer,
    ) {
        tokio::select! {
            // First, so that no key is filled in once the command's end has been seen.
            biased;
            () = keys.command_ended() => {}
            // What fails here has closed the client's connection, and nobody else is to be told.
            _ = self.carry_one(clock, ends, target, keys) => {}
        }
    }

    async fn carry_one(
        &self,
        clock: &impl Clock,
        ends: Ends<impl AsyncRead + AsyncWrite + Unpin>,
        target: &Target,
        keys: &KeysForServer,
    ) -> io::Result<()> {
        let mut client = ends.client;
        client
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .await?;
        let (reading, writing) = tokio::io::split(client);
        let client = tokio::io::join(ends.sent_already.chain(reading), writing);
        let mut client = tokio::select! {
            opened = self.answer_as(target, client) => opened?,
            () = clock.sleep(HEAD_TIME_LIMIT) => return Err(io::ErrorKind::TimedOut.into()),
        };
        self.answer(clock, &mut client, ends.server, target, keys)
            .await?;
        // Closing with unread bytes would cost the client the end of its answer, and a client that
        // is still sending a body may not have read any of it.
        let mut nowhere = tokio::io::sink();
        tokio::select! {
            rest = tokio::io::copy(&mut client, &mut nowhere) => rest.map(|_| ()),
            () = clock.sleep(HEAD_TIME_LIMIT) => Ok(()),
        }
    }

    /// Reads the client's request and answers it, with the server's answer or with why there is
    /// none, and then ends what it writes to the client. After a failure the client has no whole
    /// answer.
    async fn answer(
        &self,
        clock: &impl Clock,
        client: &mut (impl AsyncRead + AsyncWrite + Unpin),
        server: TcpStream,
        target: &Target,
        keys: &KeysForServer,
    ) -> io::Result<()> {
        let read = tokio::select! {
            read = OpenedRequest::read(client, target) => read,
            () = clock.sleep(HEAD_TIME_LIMIT) => {
                reply(client, Reply::TooSlow).await;
                return Ok(());
            }
        };
        let request = match read {
            Ok(request) if keys.pushes == Pushes::Refused && request.pushes_with(&keys.keys) => {
                reply(client, Reply::RequestRefused(RequestRefusal::Push)).await;
                return Ok(());
            }
            Ok(request) => request,
            Err(refusal) => {
                reply(client, Reply::RequestRefused(refusal)).await;
                return Ok(());
            }
        };
        let connected = tokio::select! {
            connected = self.connect_to(target, server) => connected,
            () = clock.sleep(CONNECT_TIME_LIMIT) => Err(io::ErrorKind::TimedOut.into()),
        };
        let server = match connected {
            Ok(server) => server,
            Err(error) => {
                let (host, why) = (host_text(target), error.to_string());
                reply(client, Reply::NotSecure { host, why }).await;
                return Ok(());
            }
        };
        request.pass_on(client, server, &keys.keys).await
    }

    /// Encrypts the connection to `client` with a certificate for `target`. The name that the
    /// client asks for must be the one it connected to.
    async fn answer_as<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        target: &Target,
        client: S,
    ) -> io::Result<server::TlsStream<S>> {
        let name = name_of(target)?;
        let hello = LazyConfigAcceptor::new(Acceptor::default(), client).await?;
        let asked = hello.client_hello().server_name().map(str::to_owned);
        if !asked.is_some_and(|asked| asked.eq_ignore_ascii_case(name)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let config = self
            .authority
            .answering_as(name)
            .map_err(io::Error::other)?;
        hello.into_stream(config).await
    }

    /// Encrypts the connection to `server`, whose certificate must be for `target` and signed by an
    /// authority that is trusted. Dropping the future closes the connection.
    ///
    /// This runs on a thread of its own. macOS may ask the network about a certificate and holds
    /// the thread until it knows, and the proxy's one thread serves every other connection.
    async fn connect_to(
        &self,
        target: &Target,
        server: TcpStream,
    ) -> io::Result<client::TlsStream<TcpStream>> {
        let name = ServerName::try_from(name_of(target)?.to_owned()).map_err(io::Error::other)?;
        let connector = TlsConnector::from(self.trusted.config());
        let (_open_until_dropped, dropped) = oneshot::channel::<()>();
        let runtime = Handle::current();
        let connected = tokio::task::spawn_blocking(move || {
            runtime.block_on(async {
                tokio::select! {
                    connected = connector.connect(name, server) => connected,
                    // Nothing is ever sent. This comes when the future around this is dropped.
                    _ = dropped => Err(io::ErrorKind::Interrupted.into()),
                }
            })
        });
        connected.await.map_err(io::Error::other)?
    }
}

/// The name of `target`. A key's server always has one, since an address can't be such a server.
fn name_of(target: &Target) -> io::Result<&str> {
    match &target.host {
        TargetHost::Name(name) => Ok(name),
        TargetHost::Address(_) => Err(io::ErrorKind::InvalidInput.into()),
    }
}
