//! Runs sessions in the mode bypass whose model runs a command again outside the sandbox, and checks when
//! it may and what the command reaches there.

use std::cell::Cell;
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
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{SessionSetup, start};
use halter_core::when_asked::WhenAsked;
use serde_json::{Value, json};

use crate::host_question::{Scratch, done, end_of, reply};
use crate::support::{lets_programs_hear_ctrl_c, within_3_seconds};
use crate::thin_wall::wall_with;

/// A command that works only where the home folder may be changed.
const WRITES_AT_HOME: &str = "echo made > ../home/note && echo wrote it";

/// The tool behind a wall round Halter's home, whose commands get two of the variables.
fn tool(scratch: &Scratch, sandbox: &SessionSandbox, clock: ManualClock) -> AddedTool {
    let closed = scratch.0.join("halter");
    fs::write(closed.join("keys.json"), "made-up-key").expect("it is writable");
    let (kept, missing) = sandbox.kept_in_the_workspace();
    let wall = wall_with(&[closed], &kept, &missing).expect("the folder is there");
    let path = std::env::var_os("PATH").expect("it is set");
    let variables = [
        ("PATH".into(), path),
        ("DEPLOY_LOGIN".into(), "made-up-login".into()),
        ("MODEL_KEY".into(), "made-up-model-key".into()),
        ("TMUX".into(), "/no-such/tmux,1,0".into()),
    ];
    let hidden = ["MODEL_KEY".to_owned()];
    OutsideCommands::new(wall, &scratch.0.join("work"), variables, &hidden, clock).tool()
}

/// The setup of a session in the mode bypass where nobody answers.
fn in_bypass(scratch: &Scratch) -> SessionSetup<ManualClock> {
    under(scratch, Policy::default())
}

/// The same under `policy`.
fn under(scratch: &Scratch, policy: Policy) -> SessionSetup<ManualClock> {
    let setup = scratch.setup(policy);
    let sandbox = setup.os_sandbox.as_ref().expect("there is one");
    SessionSetup {
        when_asked: WhenAsked::Bypass,
        person: PersonAt::Nowhere,
        added_tools: vec![tool(scratch, sandbox, setup.clock.clone())],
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
    let look = "cat ../halter/keys.json; echo $DEPLOY_LOGIN; env | grep -cE 'made-up-model-key|TMUX'; exit 3";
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
    // Halter's folder is closed there too, and neither the key of the model nor the way to tmux is passed on.
    let (status, said) = &ran[3];
    assert_eq!(*status, ToolStatus::Completed);
    assert!(said.starts_with("exit code 3\n"), "{said}");
    // The first is what Linux says, the second what a Mac does.
    let is_closed = ["No such file", "Operation not permitted"]
        .iter()
        .any(|why| said.contains(why));
    assert!(is_closed && !said.contains("made-up-key"), "{said}");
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

#[tokio::test]
async fn a_missing_file_that_the_user_froze_is_not_made_outside_either() {
    is_made_nowhere(&[
        "echo made > .devcontainer.json",
        "mkdir -p .git && echo made > .git/config",
    ])
    .await;
}

#[tokio::test]
async fn a_missing_folder_round_a_frozen_file_is_not_made_outside_either() {
    is_made_nowhere(&[
        "mkdir -p new && echo made > new/pins",
        "mkdir -p x && echo made > x/pins && mv x new",
    ])
    .await;
}

#[tokio::test]
async fn the_projects_rules_are_not_made_outside_either() {
    is_made_nowhere(&[
        "mkdir -p .halter && echo made > .halter/policy.toml",
        "mkdir ../other && mv ../work ../aside && mv ../other ../work",
    ])
    .await;
}

/// Tries each of `commands` in the sandbox and outside it. Every one fails, and nothing is there
/// afterwards at the places that the user froze or where the project's rules go.
async fn is_made_nowhere(commands: &[&str]) {
    let freeze = |path: &str| SourcedRule {
        rule: PolicyRule::Frozen(path.into()),
        from: "policy.toml".into(),
    };
    let policy = Policy {
        rules: [".devcontainer.json", "new/pins", ".git/config"]
            .map(freeze)
            .into(),
        ..Policy::default()
    };
    for wanted in commands {
        let scratch = Scratch::new();
        let work = scratch.0.join("work");
        let wanted = command(&format!("{wanted} && echo done"));
        let calls = [("shell", wanted.clone()), (RUN_OUTSIDE, wanted)];
        let ran = run(&scratch, under(&scratch, policy.clone()), &calls).await;
        for (status, said) in &ran {
            assert_eq!(*status, ToolStatus::Completed, "{said}");
            assert!(said.starts_with("exit code 1"), "{said}");
        }
        for place in [".devcontainer.json", "new", ".halter", ".git"] {
            assert!(!work.join(place).exists(), "{place} {ran:?}");
        }
    }
}

/// The command that worked outside is no failure any more, and `look` is one there too.
fn what_the_user_and_the_model_are_told(lines: &[Line], look: &str) {
    let looks = session_report(lines, None).needs_a_look;
    let [
        NeedsALook::CommandFailed {
            call,
            result: Some(result),
        },
    ] = &looks[..]
    else {
        panic!("{looks:?}");
    };
    assert_eq!(result.exit_code, 3);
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
        ("shell", command("ls \"${TMPDIR}\"/made-up")),
        (RUN_OUTSIDE, command("ls \"${TMPDIR}\"/made-up")),
    ];
    let ran = run(&scratch, in_bypass(&scratch), &calls).await;

    for (at, why) in [
        (0, "Run it in the shell first"),
        (2, "Run it in the shell first"),
        (4, "it can't tell from the words"),
        (6, "$TMPDIR has another value or none"),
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
    lets_programs_hear_ctrl_c();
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
    let has_ended = Cell::new(false);
    let session = async {
        let ran = run(&scratch, setup, &calls).await;
        has_ended.set(true);
        ran
    };
    let limit_passes = async {
        let pipe = scratch.0.join("home/pipe");
        while !pipe.exists() {
            assert!(!has_ended.get(), "the command ended before its time");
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
    let (mut ran, left) = tokio::join!(session, limit_passes);

    assert_eq!(ran[1].0, ToolStatus::Failed);
    assert_eq!(left, 0);
    ran.swap_remove(1).1
}
