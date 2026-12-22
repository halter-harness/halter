//! Checks that a credential the session was granted at its start stays hidden in a process that
//! was not granted it again.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;

use halter_core::approval::Question;
use halter_core::clock::ManualClock;
use halter_core::event::{EndReason, Entry};
use halter_core::model::{Block, StopReason};
use halter_core::policy::{Policy, PolicyRule, SourcedRule};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, open};
use halter_core::when_asked::WhenAsked;
use serde_json::json;

use crate::failed_snapshot::TOKEN;
use crate::host_question::{Scratch, allowing_reviewer, done, prompt_end, reply, send};
use crate::support::within_3_seconds;

#[tokio::test]
async fn a_credential_an_earlier_command_left_is_hidden_in_the_question_the_review_and_the_result()
{
    let scratch = Scratch::new();
    let write = |name: &str, contents: &str| {
        let path = scratch.0.join("work").join(name);
        fs::write(path, contents).expect("the workspace is writable");
    };
    write(&format!("held-{TOKEN}"), &format!("key {TOKEN}\n"));
    let script = format!("script-{TOKEN}.sh");
    write(&script, &format!("# {TOKEN}\ncat held-*\n"));
    symlink(script, scratch.0.join("work/deploy.sh")).expect("the workspace is writable");
    let mut setup = scratch.setup(Policy {
        rules: vec![SourcedRule {
            rule: PolicyRule::Ask(vec!["sh".to_owned()]),
            from: scratch.0.join("halter/policy.toml"),
        }],
        ..Policy::default()
    });
    // It started before the files were made, so they count as changed in the session.
    let started = "2020-01-10T09:00:00Z".parse();
    setup.clock = ManualClock::new(started.expect("the time is valid"));
    setup.when_asked = WhenAsked::Review;
    let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
    setup.os_sandbox = setup
        .os_sandbox
        .map(|sandbox| sandbox.hiding(&["CI_TOKEN".to_owned()], current));
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": "sh deploy.sh"}),
    };
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, vec![call]), done()]);
    let (reviewer, reviewer_model) = allowing_reviewer(&scratch);

    let ended = within_3_seconds(async {
        let mut session = open(setup, model, Some(reviewer)).expect("the session opens");
        send(&session, Command::Message("fetch the page".to_owned())).await;
        let ended = prompt_end(&mut session.events).await;
        send(&session, Command::Close).await;
        session.finish().await.expect("the session ends cleanly");
        ended
    });
    assert_eq!(ended.await, EndReason::Completed);

    let review = format!("{:?}", reviewer_model.requests());
    assert!(review.contains("script-[CI_TOKEN].sh"), "{review}");
    assert!(review.contains("# [CI_TOKEN]"), "{review}");
    assert!(!review.contains(TOKEN), "{review}");
    let lines = scratch.lines();
    let shown = lines.iter().find_map(|line| match &line.entry {
        Entry::ApprovalRequested {
            question:
                Question::Command {
                    script_files,
                    changed_beside,
                    ..
                },
            ..
        } => Some((script_files[0].path.as_str(), changed_beside.clone())),
        _ => None,
    });
    let beside = vec!["held-[CI_TOKEN]".to_owned()];
    assert_eq!(shown, Some(("script-[CI_TOKEN].sh", beside)));
    let result = lines.iter().find_map(|line| match &line.entry {
        Entry::ToolCallFinished { output, .. } => Some(output.as_str()),
        _ => None,
    });
    assert_eq!(result, Some("exit code 0\nkey [CI_TOKEN]\n"));
}
