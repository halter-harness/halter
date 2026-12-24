//! What the program inside a Linux sandbox does with the connections it leads to jobs.

use std::os::unix::fs::OpenOptionsExt;

use nix::fcntl::OFlag;
use nix::sys::resource::{Resource, getrlimit, setrlimit};
use nix::sys::stat::Mode;
use nix::unistd::mkfifo;

use super::*;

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
