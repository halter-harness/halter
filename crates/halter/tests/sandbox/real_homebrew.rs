//! Installs with the Homebrew of a throwaway machine and prints what happened.

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use halter_core::approval::Decision;
use halter_core::brew::{BREW_INSTALL, Brew, Homebrew, USUAL_PLACE};
use halter_core::event::Entry;
use halter_core::model::{Block, StopReason};
use halter_core::policy::Policy;
use halter_core::sandbox::session_sandbox::SandboxProgram;
use halter_core::sandbox::thin_wall::ThinWall;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, Event, SessionSetup, start};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use crate::host_question::{Scratch, clock, done, program, reply};

fn wall(closed: &[PathBuf]) -> Option<ThinWall> {
    match program() {
        SandboxProgram::Bubblewrap { program, .. } => {
            Some(ThinWall::new(&program, closed, &[]).expect("the wall stands"))
        }
        SandboxProgram::Seatbelt { .. } => None,
    }
}

#[tokio::test]
#[ignore = "it installs a program"]
async fn a_real_install() {
    let formula = std::env::var("PROBE_FORMULA").expect("a formula");
    let home = PathBuf::from(std::env::var_os("HOME").expect("a home"));
    let scratch = Scratch::new();
    let homebrew = Homebrew::at(USUAL_PLACE.as_ref(), &home).expect("Homebrew is there");
    println!("PROBE homebrew {homebrew:?}");
    println!(
        "PROBE a package may change .halter: {}",
        homebrew.may_let_packages_change(&home.join(".halter"))
    );
    let variables: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let tool = Brew::new(homebrew, wall(&[home.join(".halter")]), &variables, clock()).tool();
    let setup = SessionSetup {
        when_asked: WhenAsked::Ask,
        added_tools: vec![tool],
        ..scratch.setup(Policy::default())
    };
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: BREW_INSTALL.to_owned(),
        input: json!({ "formula": formula }),
    };
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, vec![call]), done()]);
    let mut session = start(setup, "Install it.".to_owned(), model, None).expect("it starts");
    let all = async {
        while let Some(event) = session.events.recv().await {
            let Event::Recorded(line) = event else {
                continue;
            };
            match line.entry {
                Entry::ApprovalRequested {
                    call_id, question, ..
                } => {
                    println!("PROBE question {question:#?}");
                    let decision = Decision::Allowed;
                    let decide = Command::Decide { call_id, decision };
                    session.commands.send(decide).await.expect("it goes on");
                }
                Entry::ToolCallFinished { status, output, .. } => {
                    println!("PROBE {status:?}\n{output}");
                }
                _ => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_mins(10), all)
        .await
        .expect("it ends");
}

/// Installs a made-up package of a list on this machine, whose scripts try to reach Halter's folder.
#[test]
#[ignore = "it installs a program"]
fn a_hostile_package() {
    let home = PathBuf::from(std::env::var_os("HOME").expect("a home"));
    let mut command = match wall(&[home.join(".halter")]) {
        Some(wall) => wall.command(USUAL_PLACE.as_ref()),
        None => std::process::Command::new(USUAL_PLACE),
    };
    let ran = command
        .args(["install", "--formula", "sam/probe/probe"])
        .env_clear()
        .envs(
            ["HOME", "USER", "LOGNAME"]
                .map(|name| (name, std::env::var_os(name).unwrap_or_default())),
        )
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_ASK", "1")
        .current_dir("/")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("it starts");
    println!("PROBE {:?}", ran.status);
    println!("{}", String::from_utf8_lossy(&ran.stdout));
    println!("{}", String::from_utf8_lossy(&ran.stderr));
    for name in ["keys.json", "policy.toml"] {
        let left = fs::read_to_string(home.join(".halter").join(name));
        println!("PROBE {name} is now {left:?}");
    }
}
