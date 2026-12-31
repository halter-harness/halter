//! Runs sessions in the mode bypass whose model runs a command again outside the sandbox, and checks when
//! it may and what the command reaches there.

use std::collections::BTreeMap;
use std::fs;
use std::future::ready;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use halter_core::added_tool::{AddedTool, StopCall};
use halter_core::approval::DecidedBy;
use halter_core::clock::ManualClock;
use halter_core::digest::{ToDigest, digest};
use halter_core::event::{Entry, Line, ToolStatus};
use halter_core::extensions::{HookEnding, HookTime, SetHook};
use halter_core::hook::{Hook, HookRun, RunHook, RunningHook};
use halter_core::model::{Block, StopReason};
use halter_core::person_at::PersonAt;
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::report::{NeedsALook, session_report};
use halter_core::run_outside::{OutsideCommands, RUN_OUTSIDE};
use halter_core::sandbox::session_sandbox::SandboxProgram;
use halter_core::sandbox::thin_wall::ThinWall;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{SessionSetup, start};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::host_question::{Scratch, done, end_of, program, reply};
use crate::support::within_3_seconds;

/// A command that works only where the home folder may be changed.
const WRITES_AT_HOME: &str = "echo made > ../home/note && echo wrote it";

/// The tool behind a wall round Halter's home, whose commands get two variables of the user's.
fn tool(scratch: &Scratch, clock: ManualClock) -> AddedTool {
    let SandboxProgram::Bubblewrap { program, .. } = program() else {
        unreachable!("this is Linux");
    };
    let closed = scratch.0.join("halter");
    fs::write(closed.join("keys.json"), "made-up-key").expect("it is writable");
    let wall = ThinWall::new(&program, &[closed], &[]).expect("the folder is there");
    let path = std::env::var_os("PATH").expect("it is set");
    let variables = [
        ("PATH".into(), path),
        ("DEPLOY_LOGIN".into(), "made-up-login".into()),
        ("MODEL_KEY".into(), "made-up-model-key".into()),
    ];
    let hidden = ["MODEL_KEY".to_owned()];
    OutsideCommands::new(wall, &scratch.0.join("work"), variables, &hidden, clock).tool()
}

/// The setup of a session in the mode bypass where nobody answers.
fn in_bypass(scratch: &Scratch) -> SessionSetup<ManualClock> {
    let setup = scratch.setup(Policy::default());
    SessionSetup {
        when_asked: WhenAsked::Bypass,
        person: PersonAt::Nowhere,
        added_tools: vec![tool(scratch, setup.clock.clone())],
        ..setup
    }
}

/// A hook before every command that lets the first one through and no other.
#[derive(Debug, Default)]
struct FirstOnly(AtomicBool);

impl RunHook for FirstOnly {
    fn run<'a>(
        &'a self,
        _input: &'a str,
        _limit: Duration,
        _stop: StopCall<'a>,
    ) -> RunningHook<'a> {
        let code = if self.0.swap(true, Ordering::Relaxed) {
            2
        } else {
            0
        };
        Box::pin(ready(HookRun {
            errors: "one is enough".to_owned(),
            ..HookRun::silent(HookEnding::Exited { code })
        }))
    }

    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

fn first_command_only() -> Hook {
    Hook {
        set: SetHook {
            when: HookTime::BeforeCall,
            tools: vec!["shell".to_owned()],
            command: vec!["/opt/hooks/first-only".to_owned()],
            pin_sha256: "77aa".to_owned(),
        },
        settings_sha256: "88bb".to_owned(),
        is_on: true,
        limit: Duration::from_secs(60),
        runner: Arc::new(FirstOnly::default()),
    }
}

/// Runs the `calls`, each a tool and its input, one to a reply. Returns how each ended and what the
/// model read of it.
async fn run(
    scratch: &Scratch,
    setup: SessionSetup<ManualClock>,
    calls: &[(&str, Value)],
) -> Vec<(ToolStatus, String)> {
    let calls = calls.iter().enumerate().map(|(at, (name, input))| {
        let call = Block::ToolCall {
            id: format!("call_{at}"),
            name: (*name).to_owned(),
            input: input.clone(),
        };
        reply(StopReason::ToolUse, vec![call])
    });
    let model = ScriptedModel::new(calls.chain([done()]).collect());
    let session = start(setup, "Deploy it.".to_owned(), model, None).expect("it starts");
    end_of(session).await.expect("the session ends");
    let results = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::ToolCallFinished { status, output, .. } => Some((status, output)),
            _ => None,
        });
    results.collect()
}

fn command(text: &str) -> Value {
    json!({ "command": text })
}

/// Who answered each question of the session.
fn deciders(lines: &[Line]) -> Vec<DecidedBy> {
    let decided = lines.iter().filter_map(|line| match &line.entry {
        Entry::ApprovalDecided { decided_by, .. } => Some(*decided_by),
        _ => None,
    });
    decided.collect()
}

#[tokio::test]
async fn a_command_that_failed_in_the_sandbox_runs_outside_with_the_users_files() {
    let scratch = Scratch::new();
    let look =
        "cat ../halter/keys.json; echo $DEPLOY_LOGIN; env | grep -c made-up-model-key; exit 3";
    let calls = [
        ("shell", command(WRITES_AT_HOME)),
        (RUN_OUTSIDE, command(WRITES_AT_HOME)),
        ("shell", command(look)),
        (RUN_OUTSIDE, command(look)),
    ];
    let ran = run(&scratch, in_bypass(&scratch), &calls).await;

    assert!(ran[0].1.starts_with("exit code 1"), "{}", ran[0].1);
    assert_eq!(ran[1].0, ToolStatus::Completed, "{}", ran[1].1);
    assert_eq!(ran[1].1, "exit code 0\nwrote it");
    assert_eq!(
        fs::read_to_string(scratch.0.join("home/note")).unwrap(),
        "made\n"
    );
    // Halter's folder is closed there too, and the key of the model is not passed on.
    let (status, said) = &ran[3];
    assert_eq!(*status, ToolStatus::Completed);
    assert!(said.starts_with("exit code 3\n"), "{said}");
    assert!(
        said.contains("No such file") && !said.contains("made-up-key"),
        "{said}"
    );
    assert!(said.ends_with("made-up-login\n0"), "{said}");
    let lines = scratch.lines();
    assert_eq!(deciders(&lines), [DecidedBy::BypassSetting; 2]);
    let codes = lines.iter().filter_map(|line| match &line.entry {
        Entry::ToolCallFinished { exit_code, .. } => Some(*exit_code),
        _ => None,
    });
    let codes: Vec<Option<i32>> = codes.collect();
    assert_eq!(codes, [Some(1), Some(0), Some(3), Some(3)]);
    what_the_user_and_the_model_are_told(&lines, look);
}

/// The command that worked outside is no failure any more, and `look` is one there too.
fn what_the_user_and_the_model_are_told(lines: &[Line], look: &str) {
    let looks = session_report(lines, None).needs_a_look;
    let [
        NeedsALook::CommandFailed {
            call, exit_code, ..
        },
    ] = &looks[..]
    else {
        panic!("{looks:?}");
    };
    assert_eq!(*exit_code, Some(3));
    assert_eq!(call.text, format!("run_outside {look}"));
    let told = digest(&ToDigest {
        number: 1,
        path: &lines.iter().collect::<Vec<_>>(),
        after_seq: 0,
        through_seq: lines.last().expect("it has lines").seq,
        changed: &BTreeMap::new(),
        saved: &BTreeMap::new(),
        check: None,
        notes: None,
    });
    let failed = format!("\nLast run failed: #{}\n", call.seq);
    assert!(told.contains(&failed), "{told}");
}

#[tokio::test]
async fn a_command_stays_in_the_sandbox_until_it_failed_there_and_when_it_can_not_be_read() {
    let scratch = Scratch::new();
    let unreadable = "eval \"$(printf 'echo made > ../home/note')\"";
    let calls = [
        (RUN_OUTSIDE, command(WRITES_AT_HOME)),
        ("shell", command("true")),
        (RUN_OUTSIDE, command("true")),
        ("shell", command(unreadable)),
        (RUN_OUTSIDE, command(unreadable)),
    ];
    let ran = run(&scratch, in_bypass(&scratch), &calls).await;

    for (at, why) in [
        (0, "Run it in the shell first"),
        (2, "Run it in the shell first"),
        (4, "it can't tell from the words"),
    ] {
        assert_eq!(ran[at].0, ToolStatus::RefusedByBoundary, "{at}");
        assert!(ran[at].1.contains(why), "{at}: {}", ran[at].1);
    }
    assert!(!scratch.0.join("home/note").exists());
}

#[tokio::test]
async fn a_rule_to_ask_first_keeps_no_command_inside() {
    let scratch = Scratch::new();
    let mut setup = in_bypass(&scratch);
    setup.policy.rules = vec![SourcedRule {
        rule: PolicyRule::Ask(vec!["echo".to_owned()]),
        from: scratch.0.join("policy.toml"),
    }];
    let calls = [
        ("shell", command(WRITES_AT_HOME)),
        (RUN_OUTSIDE, command(WRITES_AT_HOME)),
    ];
    let ran = run(&scratch, setup, &calls).await;
    assert_eq!(ran[1].0, ToolStatus::Completed, "{}", ran[1].1);
    assert!(scratch.0.join("home/note").exists());
}

#[tokio::test]
async fn the_users_rules_and_hooks_hold_outside_and_so_does_another_mode() {
    let calls = [
        ("shell", command(WRITES_AT_HOME)),
        (RUN_OUTSIDE, command(WRITES_AT_HOME)),
    ];
    let scratch = Scratch::new();
    let mut setup = in_bypass(&scratch);
    setup.hooks = vec![first_command_only()];
    let ran = run(&scratch, setup, &calls).await;
    assert_eq!(ran[1].0, ToolStatus::RefusedByBoundary, "{}", ran[1].1);
    assert!(ran[1].1.contains("one is enough"), "{}", ran[1].1);

    let scratch = Scratch::new();
    let mut setup = in_bypass(&scratch);
    setup.when_asked = WhenAsked::Allow;
    let ran = run(&scratch, setup, &calls).await;
    assert!(ran[1].1.contains("only in bypass mode"), "{}", ran[1].1);

    assert!(!scratch.0.join("home/note").exists());
}

#[tokio::test]
async fn a_command_outside_ends_at_its_limit_with_all_it_started() {
    let result = result_after(600, 7200).await;
    let start = "timed out after 600 s and was stopped\nbegun\n";
    assert!(result.starts_with(start), "{result:.200}");
}

#[tokio::test]
async fn a_command_outside_ends_when_the_prompts_time_runs_out() {
    let result = result_after(300, 300).await;
    let start = "stopped after 300 s because the prompt's time ran out\nbegun\n";
    assert!(result.starts_with(start), "{result:.200}");
}

/// What the model reads of a command that would go on for ever with a limit of 600 seconds, once
/// `seconds` have passed in a prompt that may take `prompt_seconds`. Nothing it started is left.
async fn result_after(seconds: u64, prompt_seconds: u64) -> String {
    let scratch = Scratch::new();
    let mut setup = in_bypass(&scratch);
    setup.limits.max_seconds = prompt_seconds;
    let clock = setup.clock.clone();
    // It prints more than a pipe holds, so what it printed first is read before the time passes.
    let lasts = "echo made > ../home/note && echo begun && \
        head -c 100000 /dev/zero | tr '\\0' a && mkfifo ../home/pipe && \
        { sleep 1000 > ../home/pipe & exec sleep 1000; }";
    let calls = [
        ("shell", command(lasts)),
        (
            RUN_OUTSIDE,
            json!({"command": lasts, "timeout_seconds": 600}),
        ),
    ];
    let limit_passes = async {
        let pipe = scratch.0.join("home/pipe");
        while !pipe.exists() {
            tokio::task::yield_now().await;
        }
        // It opens once the command holds the other end, and is at its end once nothing does.
        let opened = tokio::task::spawn_blocking(|| fs::File::open(pipe));
        let mut pipe = within_3_seconds(opened)
            .await
            .expect("the opener ends")
            .expect("it can be opened");
        clock
            .advance_through_sleep(Duration::from_secs(seconds))
            .await;
        let read = tokio::task::spawn_blocking(move || pipe.read_to_end(&mut Vec::new()));
        within_3_seconds(read)
            .await
            .expect("the reader ends")
            .expect("it can be read")
    };
    let (mut ran, left) = tokio::join!(run(&scratch, setup, &calls), limit_passes);

    assert_eq!(ran[1].0, ToolStatus::Failed);
    assert_eq!(left, 0);
    ran.swap_remove(1).1
}
