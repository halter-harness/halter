//! What is so of the ports of jobs on macOS alone, where a command is told of them as it starts.

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use super::*;

/// How long Halter waits to hear who listens on a job's ports.
const ANSWER_TIME: Duration = Duration::from_secs(4);

#[tokio::test]
async fn a_job_that_starts_later_reaches_the_port_and_a_command_can_not_take_it() {
    let scratch = scratch();
    let (first, second) = (port(), port());
    let replies = vec![
        start_serving(&serve("127.0.0.1", first), &[first]),
        start_serving(
            &format!("{} > got; {}", ask(first), serve("127.0.0.1", second)),
            &[second],
        ),
        shell(&format!("cat got; python3 serve.py 127.0.0.1 {first}")),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    open.close().await;
    assert_eq!(
        completed(&scratch)[2],
        "exit code 1\npage hi\n[Errno 1] Operation not permitted\n\
         Halter's sandbox may be the cause of this error. It limits where commands can write and which \
         ports, hosts and processes they reach."
    );
}

#[tokio::test]
async fn no_command_is_led_to_another_program_that_listens_on_the_port_too() {
    let scratch = scratch();
    let port = port();
    let replies = vec![
        start_serving(&serve("127.0.0.1", port), &[port]),
        done(),
        shell(&ask(port)),
        done(),
        shell(&ask(port)),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    let theirs = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).expect("nobody has it");
    assert_eq!(open.serving().await, EndReason::Completed);
    drop(theirs);
    assert_eq!(open.serving().await, EndReason::Completed);
    open.close().await;
    let results = completed(&scratch);
    assert_eq!(results[1], "exit code 1\n(no output)");
    assert_eq!(results[2], "exit code 0\npage hi\n");
}

#[tokio::test]
async fn a_job_whose_start_pauses_the_others_reaches_their_ports_after_that() {
    let scratch = scratch();
    let port = port();
    let replies = vec![
        start_serving(&serve("127.0.0.1", port), &[port]),
        start_job(&format!("echo deploy; {}", ask(port))),
        wait(2),
        done(),
    ];
    let mut open = Open::with(super::super::pause::setup(&scratch), replies);
    open.ask("do it").await;
    open.allow().await;
    // The start returns with the job still waiting for the paused server.
    within_3_seconds(open.clock.advance_through_sleep(FIRST_LOOK)).await;
    assert_eq!(open.served().await, EndReason::Completed);
    open.close().await;
    let results = completed(&scratch);
    assert!(
        results[1].contains("is running, 5s so far"),
        "{}",
        results[1]
    );
    assert!(results[2].ends_with("\npage hi\n"), "{}", results[2]);
}

#[tokio::test]
async fn a_cancel_while_halter_looks_for_the_ports_starts_nothing() {
    let scratch = scratch();
    let port = port();
    let serves = format!("echo $PPID > halter; {}", serve("127.0.0.1", port));
    let replies = vec![
        start_serving(&serves, &[port]),
        done(),
        shell("touch ran"),
        start_job("touch ran"),
        shell(&ask(port)),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    // Halter's own program in the job's sandbox answers who is in there. Stopped, it doesn't.
    let inside = fs::read_to_string(scratch.0.join("work/halter")).expect("the job wrote it");
    let inside = Pid::from_raw(inside.trim().parse().expect("it is a number"));
    kill(inside, Signal::SIGSTOP).expect("it runs");
    for _ in 0..2 {
        open.ask("do it").await;
        within_3_seconds(open.clock.sleep_begins(ANSWER_TIME)).await;
        send(&open.session, Command::Cancel).await;
        assert_eq!(open.end().await, EndReason::Cancelled);
    }
    // When nobody stops it, the command starts without the port once the time is up.
    open.ask("do it").await;
    within_3_seconds(open.clock.advance_through_sleep(ANSWER_TIME)).await;
    assert_eq!(open.end().await, EndReason::Completed);
    kill(inside, Signal::SIGCONT).expect("it is still there");
    open.close().await;
    assert!(!scratch.0.join("work/ran").exists());
    let results = results(&scratch);
    let statuses: Vec<_> = results.iter().map(|(status, _)| *status).collect();
    let (ran, not_run) = (ToolStatus::Completed, ToolStatus::NotRun);
    assert_eq!(statuses, [ran, not_run, not_run, ran]);
    let unknown = format!(
        "exit code 1\n(no output)\nHalter couldn't find out who listens on port {port}, so what \
         started here can't reach it. If it has to, stop it when it still runs and start it once more."
    );
    assert_eq!(results[3].1, unknown);
}

#[tokio::test]
async fn a_port_is_not_open_to_datagrams() {
    let scratch = scratch();
    let (port, other) = (port(), port());
    let sends = |port| format!("(echo hi > /dev/udp/127.0.0.1/{port}) 2>/dev/null && echo sent");
    let serves = format!("{}; {}", sends(port), serve("127.0.0.1", port));
    let takes = format!(
        "python3 -c \"import socket; socket.socket(type=socket.SOCK_DGRAM).bind(('127.0.0.1', \
         {other}))\" 2>/dev/null && echo bound; {}",
        serve("127.0.0.1", other)
    );
    let replies = vec![
        start_serving(&serves, &[port]),
        start_serving(&takes, &[other]),
        shell(&sends(port)),
        done(),
    ];
    let mut open = Open::new(&scratch, replies);
    assert_eq!(open.serving().await, EndReason::Completed);
    open.close().await;
    let results = completed(&scratch);
    assert!(says_that_it_answers(&results[0], port), "{}", results[0]);
    assert!(says_that_it_answers(&results[1], other), "{}", results[1]);
    let all = results.join("\n");
    assert!(
        !all.contains("\nsent\n") && !all.contains("\nbound\n"),
        "{all}"
    );
    assert_eq!(results[2], "exit code 1\n(no output)");
}
