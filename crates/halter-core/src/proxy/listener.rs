//! Where the proxy takes its connections from: a port on the loopback address, which macOS
//! commands reach directly, or a Unix socket, which each Linux sandbox's bridge connects to.

use std::future::Future;
use std::io;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};

/// A listener the proxy can serve.
pub trait ProxyListener: Send + 'static {
    /// One client's connection.
    type Client: AsyncRead + AsyncWrite + Unpin + Send + 'static;

    /// Waits for the next client.
    fn next_client(&self) -> impl Future<Output = io::Result<Self::Client>> + Send;

    /// Writes what of `bytes` goes at once to `client`, without waiting. What does not go is
    /// lost.
    fn send_now(client: &Self::Client, bytes: &[u8]);
}

impl ProxyListener for TcpListener {
    type Client = TcpStream;

    async fn next_client(&self) -> io::Result<TcpStream> {
        self.accept().await.map(|(client, _)| client)
    }

    fn send_now(client: &TcpStream, bytes: &[u8]) {
        // A client that cannot take the bytes sees its connection close, which says the same.
        let _ = client.try_write(bytes);
    }
}

impl ProxyListener for UnixListener {
    type Client = UnixStream;

    async fn next_client(&self) -> io::Result<UnixStream> {
        self.accept().await.map(|(client, _)| client)
    }

    fn send_now(client: &UnixStream, bytes: &[u8]) {
        // A client that cannot take the bytes sees its connection close, which says the same.
        let _ = client.try_write(bytes);
    }
}
