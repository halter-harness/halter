//! The ports that background jobs serve: who reaches them, from when and until when.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream};

use super::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

/// A server that sends back all it got, with `page ` before it, once a client has sent a line `hi`
/// or its last byte. It takes its address and its port, and how many clients it serves before it
/// ends, if not all. When it can't have the port it says why in one line.
const SERVER: &str = "\
import os, socket, sys, threading
address, port = sys.argv[1], int(sys.argv[2])
kind = socket.AF_INET6 if ':' in address else socket.AF_INET
server = socket.socket(kind)
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
try: server.bind((address, port))
except OSError as error: sys.exit(error)
server.listen(64)
def answer(client):
    with client:
        got = b''
        while got != b'hi\\n' and (more := client.recv(65536)):
            got += more
        client.sendall(b'page ' + got)
if len(sys.argv) > 3:
    for _ in range(int(sys.argv[3])):
        answer(server.accept()[0])
    os._exit(0)
while True:
    threading.Thread(target=answer, args=server.accept()[:1]).start()
";

fn scratch() -> Scratch {
    let scratch = Scratch::new();
    fs::write(scratch.0.join("work/serve.py"), SERVER).expect("the server is written");
    scratch
}

/// The command for a job that serves `port` of `address`.
fn serve(address: &str, port: u16) -> String {
    format!("exec python3 serve.py {address} {port}")
}

fn start_serving(command: &str, ports: &[u16]) -> Reply {
    call(
        "job",
        json!({"action": "start", "command": command, "ports": ports}),
    )
}

/// A command that sends `hi` to `port` of `localhost` and prints what comes back. It ends with exit
/// code 1 when nobody listens there. bash does it by itself, since a program that takes long to
/// start would use up the time of a test on a busy machine.
fn ask(port: u16) -> String {
    format!("(exec 3<>/dev/tcp/localhost/{port}; echo hi >&3; cat <&3) 2>/dev/null")
}

/// What the computer itself gets for `text` on `port` of `localhost`.
fn ask_from_outside(port: u16, text: &[u8]) -> Vec<u8> {
    let mut client = TcpStream::connect(("localhost", port)).expect("somebody listens");
    // Real time is only the bound here.
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("the time is more than none");
    client.write_all(text).expect("the server reads");
    client
        .shutdown(Shutdown::Write)
        .expect("the connection is open");
    let mut got = Vec::new();
    client.read_to_end(&mut got).expect("the server answers");
    got
}

/// Whether `result` of a start says that `port` answers.
fn says_that_it_answers(result: &str, port: u16) -> bool {
    let answers =
        format!("\nPort {port} answers. Reach it at http://localhost:{port} from shell.\n");
    result.contains(&answers)
}

/// Waits for `done`. On macOS Halter looks for a job's server again and again, so the clock moves on
/// whenever it waits for the next look.
#[cfg(target_os = "macos")]
pub(crate) async fn while_halter_looks<T>(clock: &ManualClock, done: impl Future<Output = T>) -> T {
    let looks = async {
        loop {
            clock
                .advance_through_sleep(Duration::from_millis(200))
                .await;
        }
    };
    tokio::select! {
        done = done => done,
        () = looks => unreachable!("it looks on"),
    }
}

/// Waits for `done`. On Linux a job's server is heard of without a look.
#[cfg(target_os = "linux")]
pub(crate) async fn while_halter_looks<T>(
    _clock: &ManualClock,
    done: impl Future<Output = T>,
) -> T {
    done.await
}

impl Open {
    /// Runs a prompt whose jobs all serve ports, and says how it ended.
    async fn serving(&mut self) -> EndReason {
        self.ask("do it").await;
        self.served().await
    }

    /// Reads events until the prompt ends, and says how it did.
    async fn served(&mut self) -> EndReason {
        let clock = self.clock.clone();
        while_halter_looks(&clock, self.end()).await
    }

    /// Allows the next command that is asked about.
    async fn allow(&mut self) {
        let clock = self.clock.clone();
        while_halter_looks(&clock, super::pause::allow(self)).await;
    }
}

#[tokio::test]
async fn a_command_and_the_computer_reach_the_port_that_a_job_names_and_no_other() {
    let scratch = scratch();
    let (named, unnamed) = (port(), port());
    let command = format!(
        "python3 serve.py 127.0.0.1 {unnamed} & {}",
        serve("127.0.0.1", named)
    );
    let replies = vec![
        start_serving(&command, &[named]),
        shell(&ask(named)),
        shell(&ask(unnamed)),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    assert_eq!(ask_from_outside(named, b"you"), b"page you");
    let outside = TcpStream::connect((Ipv4Addr::LOCALHOST, unnamed));
    assert_eq!(outside.unwrap_err().kind(), ErrorKind::ConnectionRefused);
    // A server may stay up, so the model is not asked about it.
    assert_eq!(open.model.requests().len(), 4);
    open.close().await;

    let results = completed(&scratch);
    assert!(says_that_it_answers(&results[0], named), "{}", results[0]);
    assert_eq!(results[1], "exit code 0\npage hi\n");
    assert_eq!(results[2], "exit code 1\n(no output)");
    let started = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::JobStarted { ports, .. } => Some(ports),
            _ => None,
        });
    assert_eq!(started, Some(vec![named]));
}

#[tokio::test]
async fn a_server_on_the_other_address_of_localhost_is_reached_too() {
    if TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_err() {
        // Some containers have no IPv6, and there localhost has one address.
        return;
    }
    let scratch = scratch();
    let port = port();
    let replies = vec![
        start_serving(&serve("::1", port), &[port]),
        shell(&ask(port)),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    assert_eq!(ask_from_outside(port, b"you"), b"page you");
    open.close().await;
    assert_eq!(completed(&scratch)[1], "exit code 0\npage hi\n");
}

#[tokio::test]
async fn a_port_is_closed_and_free_again_when_its_job_has_ended() {
    let scratch = scratch();
    let port = port();
    let command = serve("0.0.0.0", port);
    let replies = vec![
        start_serving(&command, &[port]),
        stop(1),
        shell(&ask(port)),
        start_serving(&command, &[port]),
        shell(&ask(port)),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    open.close().await;

    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("the port is free");
    let results = completed(&scratch);
    assert!(!results[1].contains("Port"), "{}", results[1]);
    assert_eq!(results[2], "exit code 1\n(no output)");
    assert_eq!(results[4], "exit code 0\npage hi\n");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_command_that_runs_already_reaches_a_port_once_it_answers() {
    let scratch = scratch();
    let port = port();
    let command = format!(
        "mkfifo gate; echo up; read -r _ < gate; {}",
        serve("127.0.0.1", port)
    );
    let asks = format!("echo go > gate; until {}; do :; done", ask(port));
    let replies = vec![start_serving(&command, &[port]), shell(&asks), done()];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    within_3_seconds(async {
        until_up(&open.output_file(1)).await;
        open.clock.advance_through_sleep(PORTS_LOOK).await;
    })
    .await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;

    let results = completed(&scratch);
    let not_yet = format!("is running, 30s so far.\nPort {port} doesn't answer now.\n");
    assert!(results[0].contains(&not_yet), "{}", results[0]);
    assert_eq!(results[1], "exit code 0\npage hi\n");
}

#[tokio::test]
async fn a_server_for_one_client_is_not_used_up_by_a_look_at_its_port() {
    let scratch = scratch();
    let port = port();
    let command = format!("{} 1", serve("127.0.0.1", port));
    let replies = vec![
        start_serving(&command, &[port]),
        shell(&ask(port)),
        wait(1),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    open.close().await;
    assert_eq!(completed(&scratch)[1], "exit code 0\npage hi\n");
    assert_eq!(endings(&scratch), [(1, exited(0))]);
}

#[tokio::test]
async fn what_a_server_sends_last_arrives_though_its_job_ends_then() {
    let scratch = scratch();
    let port = port();
    let command = format!("{} 1", serve("127.0.0.1", port));
    let replies = vec![start_serving(&command, &[port]), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    let sent = vec![7; 3_000_000];
    let got = ask_from_outside(port, &sent);
    assert_eq!(got.len(), sent.len() + "page ".len());
    open.close().await;
}

#[tokio::test]
async fn what_a_command_sends_last_arrives_though_it_ends_then() {
    let scratch = scratch();
    let port = port();
    // It reads only once the command has nothing left to do.
    let counts = format!(
        "mkfifo gate; python3 -c \"import socket; \
         s = socket.create_server(('127.0.0.1', {port})); c = s.accept()[0]; open('gate').read(); \
         print(sum(map(len, iter(lambda: c.recv(65536), b''))))\""
    );
    // Sends until the whole way to the server is full, so that the last of it is still in here.
    let sends = format!(
        "python3 -c \"import os, socket; \
         c = socket.create_connection(('localhost', {port})); c.setblocking(False)
sent = tries = 0
while tries < 2000:
    try: sent += c.send(bytes(65536)); tries = 0
    except BlockingIOError: tries += 1; os.sched_yield()
print(sent)\"; echo > gate"
    );
    let replies = vec![
        start_serving(&counts, &[port]),
        shell(&sends),
        wait(1),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    open.close().await;
    let results = completed(&scratch);
    let sent = results[1].strip_prefix("exit code 0").expect("it ran");
    assert!(results[2].ends_with(sent), "{results:?}");
}

#[tokio::test]
async fn many_clients_at_once_get_all_that_is_theirs() {
    let scratch = scratch();
    let port = port();
    let replies = vec![start_serving(&serve("127.0.0.1", port), &[port]), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    std::thread::scope(|scope| {
        for client in 0..20_u8 {
            scope.spawn(move || {
                let sent = vec![client; 300_000];
                let got = ask_from_outside(port, &sent);
                assert!(got.starts_with(b"page ") && got[5..] == sent);
            });
        }
    });
    open.close().await;
}

#[tokio::test]
async fn a_port_that_is_taken_is_refused_before_anything_starts() {
    let scratch = scratch();
    let (taken, everywhere, port) = (port(), port(), port());
    let _theirs = [
        (Ipv4Addr::LOCALHOST, taken),
        (Ipv4Addr::UNSPECIFIED, everywhere),
    ]
    .map(|theirs| TcpListener::bind(theirs).expect("the port is free"));
    let command = serve("127.0.0.1", port);
    let replies = vec![
        start_serving("touch ran", &[port, taken]),
        start_serving("touch ran", &[everywhere]),
        start_serving(&command, &[port]),
        start_serving("touch ran", &[port]),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    open.close().await;

    let results = results(&scratch);
    let another = |port| {
        let text = format!(
            "another program on this computer uses port {port} already, so nothing was started."
        );
        (ToolStatus::Failed, text)
    };
    assert_eq!(results[..2], [another(taken), another(everywhere)]);
    assert!(says_that_it_answers(&results[2].1, port), "{results:?}");
    let ours = format!("job 1 serves port {port} already, so nothing was started.");
    assert_eq!(results[3], (ToolStatus::Failed, ours));
    assert!(!scratch.0.join("work/ran").exists());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn zz_a() {
    let scratch = scratch();
    let port = port();
    let asks = format!(
        "until {} > got; do :; done; echo up; exec sleep 1000",
        ask(port)
    );
    let own_server = format!("python3 old.py 127.0.0.1 {port} 2>&1 | tail -n 1");
    let replies = vec![
        start_job(&format!("echo up; {asks}")),
        start_serving(&serve("127.0.0.1", port), &[port]),
        wait_until(1, "up\n"),
        shell(&format!("cat got; {own_server}")),
        done(),
        // It is asked about the job that has no port.
        done(),
    ];
    fs::write(scratch.0.join("work/old.py"), SERVER.replace("sys.exit(error)", "raise")).unwrap();
    let begun = std::time::Instant::now();
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(40), open.session.events.recv()).await;
        let Ok(event) = event else { break };
        let shown = format!("{:?}", event.unwrap());
        println!("zz_a {:?} {}", begun.elapsed(), shown.chars().take(260).collect::<String>());
        if shown.contains("PromptEnded") { break; }
    }
    open.close().await;
}

#[tokio::test]
async fn zz_b() {
    let scratch = scratch();
    let port = port();
    let asks = format!(
        "until {} > got; do :; done; echo up; exec sleep 1000",
        ask(port)
    );
    let own_server = format!("python3 old.py 127.0.0.1 {port} 2>&1");
    let replies = vec![
        start_job(&format!("echo up; {asks}")),
        start_serving(&serve("127.0.0.1", port), &[port]),
        wait_until(1, "up\n"),
        shell(&format!("cat got; {own_server}")),
        done(),
        // It is asked about the job that has no port.
        done(),
    ];
    fs::write(scratch.0.join("work/old.py"), SERVER.replace("sys.exit(error)", "raise")).unwrap();
    let begun = std::time::Instant::now();
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(40), open.session.events.recv()).await;
        let Ok(event) = event else { break };
        let shown = format!("{:?}", event.unwrap());
        println!("zz_b {:?} {}", begun.elapsed(), shown.chars().take(260).collect::<String>());
        if shown.contains("PromptEnded") { break; }
    }
    open.close().await;
}

#[tokio::test]
async fn zz_c() {
    let scratch = scratch();
    let port = port();
    let asks = format!(
        "until {} > got; do :; done; echo up; exec sleep 1000",
        ask(port)
    );
    let own_server = format!("python3 serve.py 127.0.0.1 {port} 2>&1 | tail -n 1");
    let replies = vec![
        start_job(&format!("echo up; {asks}")),
        start_serving(&serve("127.0.0.1", port), &[port]),
        wait_until(1, "up\n"),
        shell(&format!("cat got; {own_server}")),
        done(),
        // It is asked about the job that has no port.
        done(),
    ];
    fs::write(scratch.0.join("work/old.py"), SERVER.replace("sys.exit(error)", "raise")).unwrap();
    let begun = std::time::Instant::now();
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(40), open.session.events.recv()).await;
        let Ok(event) = event else { break };
        let shown = format!("{:?}", event.unwrap());
        println!("zz_c {:?} {}", begun.elapsed(), shown.chars().take(260).collect::<String>());
        if shown.contains("PromptEnded") { break; }
    }
    open.close().await;
}

#[tokio::test]
async fn zz_d() {
    let scratch = scratch();
    let port = port();
    let asks = format!(
        "until {} > got; do :; done; echo up; exec sleep 1000",
        ask(port)
    );
    let own_server = format!("python3 -c 'raise OSError(1)' 2>&1");
    let replies = vec![
        start_job(&format!("echo up; {asks}")),
        start_serving(&serve("127.0.0.1", port), &[port]),
        wait_until(1, "up\n"),
        shell(&format!("cat got; {own_server}")),
        done(),
        // It is asked about the job that has no port.
        done(),
    ];
    fs::write(scratch.0.join("work/old.py"), SERVER.replace("sys.exit(error)", "raise")).unwrap();
    let begun = std::time::Instant::now();
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(40), open.session.events.recv()).await;
        let Ok(event) = event else { break };
        let shown = format!("{:?}", event.unwrap());
        println!("zz_d {:?} {}", begun.elapsed(), shown.chars().take(260).collect::<String>());
        if shown.contains("PromptEnded") { break; }
    }
    open.close().await;
}

#[tokio::test]
async fn zz_e() {
    let scratch = scratch();
    let port = port();
    let asks = format!(
        "until {} > got; do :; done; echo up; exec sleep 1000",
        ask(port)
    );
    let own_server = format!("echo hi | tail -n 1");
    let replies = vec![
        start_job(&format!("echo up; {asks}")),
        start_serving(&serve("127.0.0.1", port), &[port]),
        wait_until(1, "up\n"),
        shell(&format!("cat got; {own_server}")),
        done(),
        // It is asked about the job that has no port.
        done(),
    ];
    fs::write(scratch.0.join("work/old.py"), SERVER.replace("sys.exit(error)", "raise")).unwrap();
    let begun = std::time::Instant::now();
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(40), open.session.events.recv()).await;
        let Ok(event) = event else { break };
        let shown = format!("{:?}", event.unwrap());
        println!("zz_e {:?} {}", begun.elapsed(), shown.chars().take(260).collect::<String>());
        if shown.contains("PromptEnded") { break; }
    }
    open.close().await;
}

#[tokio::test]
async fn another_job_reaches_the_port_and_a_command_can_not_take_it() {
    let scratch = scratch();
    let port = port();
    let asks = format!(
        "until {} > got; do :; done; echo up; exec sleep 1000",
        ask(port)
    );
    let own_server = format!("python3 serve.py 127.0.0.1 {port}");
    let replies = vec![
        start_job(&format!("echo up; {asks}")),
        start_serving(&serve("127.0.0.1", port), &[port]),
        wait_until(1, "up\n"),
        shell(&format!("cat got; {own_server}")),
        done(),
        // It is asked about the job that has no port.
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(1).await, EndReason::Completed);
    open.close().await;
    assert_eq!(
        completed(&scratch)[3],
        "exit code 1\npage hi\n[Errno 98] Address already in use\n"
    );
}

#[tokio::test]
async fn a_command_that_pauses_the_jobs_does_not_reach_their_ports() {
    let scratch = scratch();
    let port = port();
    let replies = vec![
        start_serving(&serve("127.0.0.1", port), &[port]),
        shell(&format!("echo deploy; {}", ask(port))),
        shell(&ask(port)),
        done(),
    ];
    let mut open = Open::with(super::pause::setup(&scratch), replies);
    open.ask("do it").await;
    open.allow().await;
    assert_eq!(open.served().await, EndReason::Completed);
    open.close().await;
    let results = completed(&scratch);
    assert!(
        results[1].starts_with("exit code 1\ndeploy\nHalter paused job 1"),
        "{}",
        results[1]
    );
    assert_eq!(results[2], "exit code 0\npage hi\n");
}

#[tokio::test]
async fn a_port_that_is_taken_while_the_user_is_asked_starts_nothing() {
    let scratch = scratch();
    let port = port();
    let command = format!("echo deploy; touch ran; {}", serve("127.0.0.1", port));
    let replies = vec![start_serving(&command, &[port]), done()];
    let mut open = Open::with(super::pause::setup(&scratch), replies);
    open.ask("do it").await;
    let asked = open
        .line(|entry| matches!(entry, Entry::ApprovalRequested { .. }))
        .await;
    let Entry::ApprovalRequested { call_id, .. } = asked else {
        panic!("{asked:?}");
    };
    let _theirs = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("nobody has it");
    let decision = Decision::Allowed;
    send(&open.session, Command::Decide { call_id, decision }).await;
    assert_eq!(open.served().await, EndReason::Completed);
    open.close().await;

    let taken = format!(
        "another program on this computer uses port {port} already, so nothing was started."
    );
    assert_eq!(results(&scratch), [(ToolStatus::Failed, taken)]);
    assert_eq!(endings(&scratch), []);
    assert!(!scratch.0.join("work/ran").exists());
}

#[tokio::test]
async fn the_check_of_the_user_reaches_the_port_of_a_job() {
    let scratch = scratch();
    let port = port();
    let setup = SessionSetup {
        check: Some(ask(port)),
        ..with_jobs(scratch.setup(Policy::default()))
    };
    let replies = vec![start_serving(&serve("127.0.0.1", port), &[port]), done()];

    let clock = setup.clock.clone();

    let session = start(
        setup,
        "serve it".to_owned(),
        ScriptedModel::new(replies),
        None,
    );
    let session = session.expect("the session starts");
    let ended = within_3_seconds(while_halter_looks(&clock, session.finish())).await;

    assert_eq!(ended.expect("nothing stops it"), EndReason::Completed);
    let lines = scratch.lines().into_iter();
    let gave: Vec<_> = lines
        .filter_map(|line| match line.entry {
            Entry::CheckFinished { output, .. } => Some(output),
            _ => None,
        })
        .collect();
    // It runs once before the work too, when nobody serves the port.
    assert_eq!(gave.len(), 2);
    assert!(!gave[0].contains("page hi"), "{}", gave[0]);
    assert!(gave[1].contains("page hi"), "{}", gave[1]);
}
