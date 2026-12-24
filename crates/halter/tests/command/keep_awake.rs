//! The Mac stays awake while a prompt runs. On Linux nothing does that.

use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use crate::acp::Editor;
use crate::model_server::{ModelServer, Reply, text};
use crate::scratch::{Scratch, finish};
use crate::screen::{Last, PAGER_READY, start_with_saving_pager};

const IS_MAC: bool = cfg!(target_os = "macos");

/// How long halter may take to ask the model. It checks the sandbox before that.
const PATIENCE: Duration = Duration::from_secs(20);

/// The processes that keep the machine awake for the halter that runs as `halter`.
fn kept_awake_by(halter: u32) -> Vec<Pid> {
    let mut looking = Command::new("pgrep");
    looking.args(["-P", &halter.to_string(), "-x", "caffeinate"]);
    let found = String::from_utf8(looking.output().unwrap().stdout).unwrap();
    let pids = found.lines().map(|pid| pid.parse().unwrap());
    pids.map(Pid::from_raw).collect()
}

fn is_kept_awake(halter: u32) -> bool {
    !kept_awake_by(halter).is_empty()
}

/// A model server whose one reply comes once the test lets it.
struct SlowServer {
    server: ModelServer,
    asked: Receiver<()>,
    answer: Sender<()>,
}

impl SlowServer {
    fn start() -> SlowServer {
        let (asks, asked) = channel();
        let (answer, answers) = channel();
        let waits = move || {
            // The test may have failed and be gone, and then there is no more to wait for.
            let _ = asks.send(());
            let _ = answers.recv();
        };
        let reply = Reply::After(Box::new(waits), Box::new(text("The dates are fixed.")));
        SlowServer {
            server: ModelServer::start(vec![reply]),
            asked,
            answer,
        }
    }

    /// Waits until halter has asked the model.
    fn is_asked(&self) {
        let asked = self.asked.recv_timeout(PATIENCE);
        asked.expect("halter asks the model");
    }
}

#[test]
fn a_run_keeps_the_mac_awake() {
    let model = SlowServer::start();
    let scratch = Scratch::new(&model.server.base_url);
    let mut run = scratch.run("fix the dates", &["--sandbox", "outside"]);
    let halter = run.stdout(Stdio::null()).spawn().unwrap();
    model.is_asked();
    let is_awake = is_kept_awake(halter.id());
    model.answer.send(()).unwrap();
    assert!(finish(halter).status.success());
    assert_eq!(is_awake, IS_MAC);
}

#[test]
fn a_halter_that_is_killed_leaves_nothing_that_keeps_the_mac_awake() {
    let model = SlowServer::start();
    let scratch = Scratch::new(&model.server.base_url);
    let mut run = scratch.run("fix the dates", &["--sandbox", "outside"]);
    let halter = run.stdout(Stdio::null()).spawn().unwrap();
    model.is_asked();
    let kept_by = kept_awake_by(halter.id());
    kill(Pid::from_raw(halter.id().cast_signed()), Signal::SIGKILL).unwrap();
    assert!(!finish(halter).status.success());
    assert_eq!(kept_by.len(), usize::from(IS_MAC));
    for pid in kept_by {
        // Its end follows at once. Each look starts a process, so a few hundred are seconds.
        let mut looks = 0..500;
        let is_there = || Command::new("ps").args(["-p", &pid.to_string()]).output();
        assert!(looks.any(|_| !is_there().unwrap().status.success()));
    }
}

#[test]
fn a_prompt_keeps_the_mac_awake_to_its_end_also_when_a_pager_hides_the_screen() {
    let model = SlowServer::start();
    let scratch = Scratch::new(&model.server.base_url);
    let mut halter = start_with_saving_pager(&scratch);
    let pid = halter.pid();
    halter.written.wait_for("Type what you want done");
    assert!(!is_kept_awake(pid));
    halter.press("fix the dates\r");
    model.is_asked();
    assert_eq!(is_kept_awake(pid), IS_MAC);
    halter.press("\u{14}");
    halter.written.wait_for(PAGER_READY);
    assert_eq!(is_kept_awake(pid), IS_MAC);
    model.answer.send(()).unwrap();
    // Under the pager nothing is written that could be waited for. Each look starts a process, so a
    // few hundred are seconds.
    let is_over = || !is_kept_awake(pid) && scratch.record().contains("prompt_ended");
    assert!((0..500).any(|_| is_over()));
    halter.end_with(Last::Signal(Signal::SIGTERM));
}

#[test]
fn a_prompt_from_an_editor_keeps_the_mac_awake() {
    let model = SlowServer::start();
    let scratch = Scratch::new(&model.server.base_url);
    let mut editor = Editor::start(&scratch, &[]);
    let opened = editor.open(&scratch);
    editor.prompt(&opened["result"]["sessionId"], "Fix the dates.");
    model.is_asked();
    assert_eq!(is_kept_awake(editor.pid()), IS_MAC);
    model.answer.send(()).unwrap();
    editor.answer();
    assert!(!is_kept_awake(editor.pid()));
    assert!(editor.wait().0.success());
}
