//! The Linux sandbox's way out: a loopback port inside that leads to Halter's proxy on a Unix
//! socket outside, and nothing else.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use halter_core::host_rule::HostRule;
use halter_core::proxy::Proxy;
use halter_core::sandbox::bubblewrap::{BRIDGE_PORT, Bubblewrap};
use halter_core::tool::shell::Shell;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixListener};
use tokio::task::JoinHandle;

use crate::support::{Scratch, clock, environment, exit_code, run};

/// What the local test server sends back.
pub(crate) const SERVED: &str = "served by the test server";

/// A task that is stopped when it is dropped.
pub(crate) struct Task(JoinHandle<()>);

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

/// A server on a free loopback port that reads one connection to its end, then answers with
/// how many bytes it read and closes.
async fn counting_server() -> (SocketAddr, Task) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a loopback port is free");
    let address = listener
        .local_addr()
        .expect("a bound listener has an address");
    let task = tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut read = Vec::new();
        if stream.read_to_end(&mut read).await.is_err() {
            return;
        }
        // A client that left early has nothing to read the answer.
        let _ = stream
            .write_all(format!("read {} bytes", read.len()).as_bytes())
            .await;
    });
    (address, Task(task))
}

/// A server on a free loopback port that greets one connection and closes it without reading.
async fn greeting_server() -> (SocketAddr, Task) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("a loopback port is free");
    let address = listener
        .local_addr()
        .expect("a bound listener has an address");
    let task = tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        // A client that left early has nothing to read the greeting.
        let _ = stream.write_all(b"made-up greeting").await;
    });
    (address, Task(task))
}

/// A shell whose sandboxes bridge to Halter's proxy on a socket in `scratch`, which lets
/// commands reach `allowed` only.
fn shell_through_proxy(scratch: &Scratch, allowed: &[String]) -> (Shell, Task) {
    let socket = scratch.path("proxy.sock");
    let listener = UnixListener::bind(&socket).expect("the scratch folder is writable");
    let rule = HostRule::new(allowed, &[]).expect("the test hosts are valid");
    let finding_nothing = |_: String, _: u16| {
        std::future::ready(Err::<Vec<IpAddr>, _>(io::Error::from(
            io::ErrorKind::NotFound,
        )))
    };
    let proxy = Proxy::new(rule, clock(), finding_nothing, 8, std::sync::Arc::default());
    let task = tokio::spawn(proxy.serve(listener, std::future::pending()));
    let bubblewrap = Bubblewrap::new(
        "bwrap".into(),
        env!("CARGO_BIN_EXE_halter").into(),
        &scratch.rules(),
    )
    .through_proxy(socket);
    let shell = Shell::in_bubblewrap(bubblewrap, environment(), scratch.outputs());
    (shell, Task(task))
}

#[tokio::test]
async fn a_request_through_the_bridge_reaches_an_allowed_server_that_a_direct_one_cannot() {
    let (server, _server) = local_server().await;
    let scratch = Scratch::new();
    let (mut shell, _proxy) = shell_through_proxy(&scratch, &[server.to_string()]);

    let through =
        format!("curl -sS --noproxy '' --proxy http://127.0.0.1:{BRIDGE_PORT} http://{server}/");
    let run_through = run(&mut shell, &through).await;
    let direct = format!("curl -sS --noproxy '*' http://{server}/");
    let run_direct = run(&mut shell, &direct).await;

    assert_eq!(exit_code(&run_through), 0, "{}", run_through.output);
    assert!(
        run_through.output.contains(SERVED),
        "{}",
        run_through.output
    );
    assert_ne!(exit_code(&run_direct), 0, "{}", run_direct.output);
}

#[tokio::test]
async fn a_tunnel_through_the_bridge_carries_bytes_both_ways() {
    let (server, _server) = local_server().await;
    let scratch = Scratch::new();
    let (mut shell, _proxy) = shell_through_proxy(&scratch, &[server.to_string()]);
    // curl's -p asks the proxy for a CONNECT tunnel even for plain HTTP.
    let command =
        format!("curl -sS -p --noproxy '' --proxy http://127.0.0.1:{BRIDGE_PORT} http://{server}/");
    let run = run(&mut shell, &command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(run.output.contains(SERVED), "{}", run.output);
}

#[tokio::test]
async fn a_host_the_policy_does_not_allow_is_refused_through_the_bridge() {
    let (server, _server) = local_server().await;
    let scratch = Scratch::new();
    let (mut shell, _proxy) = shell_through_proxy(&scratch, &[]);
    let command =
        format!("curl -sS --noproxy '' --proxy http://127.0.0.1:{BRIDGE_PORT} http://{server}/");
    let run = run(&mut shell, &command).await;
    assert!(
        run.output.contains("Halter's proxy refused"),
        "{}",
        run.output
    );
    assert!(!run.output.contains(SERVED), "{}", run.output);
}

#[tokio::test]
async fn without_a_proxy_nothing_listens_on_the_bridge_port() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    let command = format!("exec 3<>/dev/tcp/127.0.0.1/{BRIDGE_PORT}");
    let run = run(&mut shell, &command).await;
    assert_ne!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn the_end_of_what_a_command_sends_reaches_the_server_and_the_end_of_the_answer_comes_back() {
    let (server, _server) = counting_server().await;
    let scratch = Scratch::new();
    let (mut shell, _proxy) = shell_through_proxy(&scratch, &[server.to_string()]);
    // The server answers only once it has read to the end, and the client prints only once
    // the answer has ended, so each end must cross the bridge for the command to finish.
    let client = format!(
        "import socket
s = socket.create_connection(('127.0.0.1', {BRIDGE_PORT}))
s.sendall(b'CONNECT {server} HTTP/1.1\\r\\n\\r\\n')
head = b''
while not head.endswith(b'\\r\\n\\r\\n'):
    head += s.recv(1)
s.sendall(b'hello')
s.shutdown(socket.SHUT_WR)
answer = b''
while True:
    part = s.recv(4096)
    if not part:
        break
    answer += part
print(answer.decode())
"
    );
    std::fs::write(scratch.path("work/client.py"), client).expect("the workspace is writable");
    let command = "python3 client.py";
    let run = run(&mut shell, command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(run.output.contains("read 5 bytes"), "{}", run.output);
}

#[tokio::test]
async fn the_end_of_an_answer_reaches_a_command_that_has_not_finished_sending() {
    let (server, _server) = greeting_server().await;
    let scratch = Scratch::new();
    let (mut shell, _proxy) = shell_through_proxy(&scratch, &[server.to_string()]);
    // The client keeps its side open and reads until the answer ends, which it sees only if
    // the server's close crosses the bridge.
    let client = format!(
        "import socket
s = socket.create_connection(('127.0.0.1', {BRIDGE_PORT}))
s.sendall(b'CONNECT {server} HTTP/1.1\\r\\n\\r\\n')
answer = b''
while True:
    part = s.recv(4096)
    if not part:
        break
    answer += part
print(answer.decode())
"
    );
    std::fs::write(scratch.path("work/client.py"), client).expect("the workspace is writable");
    let run = run(&mut shell, "python3 client.py").await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(run.output.contains("made-up greeting"), "{}", run.output);
}
