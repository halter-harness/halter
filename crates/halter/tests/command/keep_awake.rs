//! The Mac stays awake while a prompt runs. On Linux nothing does that.

use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::model_server::{ModelServer, Reply, text};
use crate::scratch::{Scratch, finish};
use crate::screen::{Last, OnTerminal};

const IS_MAC: bool = cfg!(target_os = "macos");

/// Whether the halter that runs as `pid` keeps the machine awake.
fn is_kept_awake(pid: u32) -> bool {
    let mut looking = Command::new("pgrep");
    looking.args(["-P", &pid.to_string(), "-x", "caffeinate"]);
    looking.stdout(Stdio::null()).status().unwrap().success()
}

/// A model server whose one reply comes once the test has sent something. It tells the test when
/// it has been asked.
fn asked_and_answered() -> (ModelServer, Receiver<()>, Sender<()>) {
    let (asks, asked) = channel();
    let (answer, answers) = channel();
    let waits = move || {
        asks.send(()).unwrap();
        answers.recv().unwrap();
    };
    let reply = Reply::After(Box::new(waits), Box::new(text("The dates are fixed.")));
    (ModelServer::start(vec![reply]), asked, answer)
}

#[test]
fn a_run_keeps_the_mac_awake() {
    let (server, asked, answer) = asked_and_answered();
    let scratch = Scratch::new(&server.base_url);
    let mut run = scratch.run("fix the dates", &["--sandbox", "outside"]);
    let halter = run.stdout(Stdio::null()).spawn().unwrap();
    let pid = halter.id();
    asked.recv().unwrap();
    assert_eq!(is_kept_awake(pid), IS_MAC);
    answer.send(()).unwrap();
    assert!(finish(halter).status.success());
}

#[test]
fn the_screen_keeps_the_mac_awake_only_while_a_prompt_runs() {
    let (server, asked, answer) = asked_and_answered();
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    let pid = halter.pid();
    halter.written.wait_for("Type what you want done");
    assert!(!is_kept_awake(pid));
    halter.press("fix the dates\r");
    asked.recv().unwrap();
    let wanted = "the Mac kept awake";
    let is_right = || is_kept_awake(pid) == IS_MAC;
    halter.written.wait_until(wanted, is_right);
    answer.send(()).unwrap();
    let wanted = "the Mac left to sleep";
    let is_right = || scratch.record().contains("prompt_ended") && !is_kept_awake(pid);
    halter.written.wait_until(wanted, is_right);
    halter.end_with(Last::Keys("\u{4}"));
}
