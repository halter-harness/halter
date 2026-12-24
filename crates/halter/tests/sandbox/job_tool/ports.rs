//! The ports that background jobs serve: who reaches them, from when and until when.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;

use nix::fcntl::OFlag;
use nix::sys::resource::{Resource, getrlimit, setrlimit};
use nix::sys::stat::Mode;
use nix::unistd::mkfifo;

use super::*;

/// A server that sends back all it got, with `page ` before it. It takes its address and its port,
/// and how many clients it serves before it ends, if not all.
const SERVER: &str = "\
import os, socket, sys, threading
address, port = sys.argv[1], int(sys.argv[2])
kind = socket.AF_INET6 if ':' in address else socket.AF_INET
server = socket.socket(kind)
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind((address, port))
server.listen(64)
def answer(client):
    with client:
        got = b''.join(iter(lambda: client.recv(65536), b''))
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
/// code 1 when nobody listens there.
fn ask(port: u16) -> String {
    format!(
        "python3 -c \"import socket, sys; c = socket.create_connection(('localhost', {port})); \
         c.sendall(b'hi'); c.shutdown(1); print(c.makefile().read())\" 2>/dev/null"
    )
}

/// What the computer itself gets for `text` on `port` of its own address.
fn ask_from_outside(port: u16, text: &[u8]) -> Vec<u8> {
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("somebody listens");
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

fn answers(command: &str, port: u16) -> String {
    format!(
        "Job 1 ({command}) is running, 0s so far.\nPort {port} answers. Reach it at \
         http://localhost:{port} from shell.\n"
    )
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
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    assert_eq!(ask_from_outside(named, b"you"), b"page you");
    let outside = TcpStream::connect((Ipv4Addr::LOCALHOST, unnamed));
    assert_eq!(outside.unwrap_err().kind(), ErrorKind::ConnectionRefused);
    // A server may stay up, so the model is not asked about it.
    assert_eq!(open.model.requests().len(), 4);
    open.close().await;

    let results = completed(&scratch);
    assert!(
        results[0].starts_with(&answers(&command, named)),
        "{}",
        results[0]
    );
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
    assert_eq!(open.prompt(0).await, EndReason::Completed);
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
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;

    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("the port is free");
    let results = completed(&scratch);
    assert!(!results[1].contains("Port"), "{}", results[1]);
    assert_eq!(results[2], "exit code 1\n(no output)");
    assert_eq!(results[4], "exit code 0\npage hi\n");
}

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
    assert_eq!(open.prompt(0).await, EndReason::Completed);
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
    assert_eq!(open.prompt(0).await, EndReason::Completed);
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
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    let results = completed(&scratch);
    let sent = results[1].strip_prefix("exit code 0").expect("it ran");
    assert!(results[2].ends_with(sent), "{results:?}");
}

#[tokio::test]
async fn a_command_that_ended_in_time_did_so_though_its_last_bytes_are_still_on_their_way() {
    let scratch = scratch();
    let port = port();
    let never_reads = format!(
        "python3 -c \"import socket, time; s = socket.create_server(('127.0.0.1', {port})); \
         c = s.accept(); time.sleep(1000)\""
    );
    // More than fits on the way to a server that doesn't read. The rest stays with the command.
    let sends = format!(
        "(echo x; exec sleep 1000) > alive & python3 -c \"import socket; \
         c = socket.create_connection(('localhost', {port})); c.setblocking(False); \
         left = 4000000
while left:
    try: left -= c.send(bytes(left))
    except BlockingIOError: break\""
    );
    let sends = json!({"command": sends, "timeout_seconds": 10});
    let alive = scratch.0.join("work/alive");
    mkfifo(&alive, Mode::S_IRWXU).unwrap();
    let mut alive = fs::OpenOptions::new()
        .read(true)
        .custom_flags(OFlag::O_NONBLOCK.bits())
        .open(alive)
        .unwrap();
    let replies = vec![
        start_serving(&never_reads, &[port]),
        call("shell", sends),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    // The process beside the command is ended once the command's own end is told.
    within_3_seconds(async {
        let mut byte = [0; 8];
        while !matches!(alive.read(&mut byte), Ok(1..)) {
            tokio::task::yield_now().await;
        }
        while !matches!(alive.read(&mut byte), Ok(0)) {
            tokio::task::yield_now().await;
        }
    })
    .await;
    open.clock.advance(Duration::from_secs(10));
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;
    let ended = &completed(&scratch)[1];
    assert!(ended.starts_with("exit code 0\n"), "{ended}");
}

#[tokio::test]
async fn a_command_may_open_as_many_connections_as_the_system_allows() {
    let (most, highest) = getrlimit(Resource::RLIMIT_NOFILE).unwrap();
    // One file less than the system allows, so that there is something to raise.
    setrlimit(Resource::RLIMIT_NOFILE, most.min(highest - 1), highest).unwrap();
    let scratch = scratch();
    let limits = "until read -r _ _ _ most highest _ < <(grep 'Max open files' /proc/$PPID/limits) \
                  && [ \"$most\" = \"$highest\" ]; do :; done; \
                  [ \"$(ulimit -Sn)\" != \"$(ulimit -Hn)\" ]";
    let mut open = Open::new(&scratch, vec![shell(limits), done()]);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;
    assert_eq!(completed(&scratch)[0], "exit code 0\n(no output)");
}

#[tokio::test]
async fn many_clients_at_once_get_all_that_is_theirs() {
    let scratch = scratch();
    let port = port();
    let replies = vec![start_serving(&serve("127.0.0.1", port), &[port]), done()];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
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
    let theirs = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port is free");
    let (taken, port) = (theirs.local_addr().unwrap().port(), port());
    let command = serve("127.0.0.1", port);
    let replies = vec![
        start_serving("touch ran", &[port, taken]),
        start_serving(&command, &[port]),
        start_serving("touch ran", &[port]),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.prompt(0).await, EndReason::Completed);
    open.close().await;

    let results = results(&scratch);
    let another = format!(
        "another program on this computer uses port {taken} already, so nothing was started."
    );
    assert_eq!(results[0], (ToolStatus::Failed, another));
    assert!(
        results[1].1.starts_with(&answers(&command, port)),
        "{results:?}"
    );
    let ours = format!("job 1 serves port {port} already, so nothing was started.");
    assert_eq!(results[2], (ToolStatus::Failed, ours));
    assert!(!scratch.0.join("work/ran").exists());
}

#[tokio::test]
async fn another_job_reaches_the_port_and_a_command_can_not_take_it() {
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
    let begun = std::time::Instant::now();
    let mut open = Open::new(&scratch, replies);
    open.ask("do it").await;
    open.let_start(1).await;
    let mut seen = String::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(3), open.session.events.recv()).await;
        let event = match event {
            Ok(event) => event,
            Err(_) => {
                let shown = std::process::Command::new("sh").arg("-c").arg("for p in $(pgrep -f 'serve.py|tail -n 1'); do echo; ps -o pid,ppid,etimes,time,stat,wchan:30,args -p $p | tail -n 1 | cut -c1-200; sudo cat /proc/$p/stack | head -5; sudo ls -l /proc/$p/fd | tail -n +2 | cut -c40-160 | head -12; sudo grep -c . /proc/$p/net/tcp; sudo cat /proc/$p/net/tcp | cut -c1-90; done").output().unwrap();
                seen += &format!("HANG {:?}\n{}\n", begun.elapsed(), String::from_utf8_lossy(&shown.stdout));
                let more = tokio::time::timeout(Duration::from_secs(25), open.session.events.recv()).await;
                panic!("hung\n{seen}\nlater {:?} {:?}", begun.elapsed(), more);
            }
        };
        let shown = format!("{:?}", event.unwrap());
        seen += &format!("EV {:?} {}\n", begun.elapsed(), shown.chars().take(700).collect::<String>());
        if shown.contains("PromptEnded") { break; }
    }
    open.close().await;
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
    super::pause::allow(&mut open).await;
    assert_eq!(open.end().await, EndReason::Completed);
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
async fn a_job_whose_start_pauses_the_others_reaches_their_ports_only_after_that() {
    let scratch = scratch();
    let port = port();
    let asks = format!("echo deploy; {} || echo refused", ask(port));
    let replies = vec![
        start_serving(&serve("127.0.0.1", port), &[port]),
        start_job(&asks),
        shell(&ask(port)),
        done(),
    ];
    let mut open = Open::with(super::pause::setup(&scratch), replies);
    open.ask("do it").await;
    super::pause::allow(&mut open).await;
    assert_eq!(open.end().await, EndReason::Completed);
    open.close().await;
    let results = completed(&scratch);
    assert!(results[1].contains("\ndeploy\nrefused\n"), "{}", results[1]);
    assert_eq!(results[2], "exit code 0\npage hi\n");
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

    let session = start(
        setup,
        "serve it".to_owned(),
        ScriptedModel::new(replies),
        None,
    );
    let ended = within_3_seconds(session.expect("the session starts").finish()).await;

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
