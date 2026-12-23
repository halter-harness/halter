//! An HTTP server on the test machine, which stands in for a host on the network.

use std::net::{Ipv4Addr, SocketAddr};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// What the local test server sends back.
pub(crate) const SERVED: &str = "served by the test server";

/// A task that is stopped when it is dropped.
pub(crate) struct Task(pub(crate) JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// An HTTP server on a free loopback port of the test machine that answers every request with
/// [`SERVED`].
pub(crate) async fn local_server() -> (SocketAddr, Task) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a loopback port is free");
    let address = listener
        .local_addr()
        .expect("a bound listener has an address");
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0_u8; 4096];
            // One read holds curl's whole short request.
            if stream.read(&mut request).await.is_err() {
                continue;
            }
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{SERVED}",
                SERVED.len()
            );
            // A client that left early has nothing to read the answer.
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    (address, Task(task))
}
