//! Runs a session whose snapshots fail, and checks what its record says of them.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;

use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::event::{EndReason, Entry};
use halter_core::model::{Block, StopReason};
use halter_core::policy::Policy;
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, open};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use serde_json::json;

use crate::host_question::{Scratch, clock, done, prompt_end, reply, send};
use crate::support::{within_3_seconds, write_program};

const TOKEN: &str = "made-up-token-0123456789";

#[tokio::test]
async fn a_credential_in_what_git_says_of_a_file_is_hidden_in_the_record() {
    let scratch = Scratch::new();
    let policy = Policy::default();
    // It opens the store, and fails every snapshot with a file's name.
    let program = scratch.0.join("snapshots");
    let failed = format!(
        r#"{{"answer":{{"Err":{{"kind":"git_failed","problem":"cannot store {TOKEN}.txt"}}}}}}"#
    );
    write_program(
        &program,
        &format!(
            "#!/bin/sh\ncase $(cat) in *'\"job\":\"open\"'*) echo '{{\"answer\":{{\"Ok\":\"2.43.0\"}}}}';; \
             *) echo '{failed}';; esac\n"
        ),
    );
    let store = scratch.0.join("store");
    fs::create_dir(&store).unwrap();
    let paths = StorePaths {
        git: "/usr/bin/git".into(),
        store,
        workspace: scratch.0.join("work"),
    };
    let jobs = StoreJobs::new(StorePlace::Outside(program), paths);
    let name = "work-1".to_owned();
    let store = CheckpointStore::open(jobs, name, &policy.checkpoints, &clock()).await;
    let mut setup = scratch.setup(policy);
    let granted = setup.os_sandbox.take().unwrap().granting(
        &["CI_TOKEN".to_owned()],
        [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))],
        &BTreeMap::new(),
        &[],
    );
    setup.os_sandbox = Some(granted.unwrap());
    setup.checkpoints = CheckpointSetup::On(Box::new(store.unwrap()));
    let call = Block::ToolCall {
        id: "call_1".to_owned(),
        name: "shell".to_owned(),
        input: json!({"command": "true"}),
    };
    let model = ScriptedModel::new(vec![reply(StopReason::ToolUse, vec![call]), done()]);

    let ended = within_3_seconds(async {
        let mut session = open(setup, model, None).unwrap();
        send(&session, Command::Message("First prompt.".to_owned())).await;
        let ended = prompt_end(&mut session.events).await;
        send(&session, Command::Close).await;
        session.finish().await.unwrap();
        ended
    });

    assert_eq!(ended.await, EndReason::Completed);
    let failures: Vec<CheckpointFailure> = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::CheckpointFailed { failure, .. } => Some(failure),
            _ => None,
        })
        .collect();
    let hidden = CheckpointFailure::GitFailed {
        problem: "cannot store [CI_TOKEN].txt".to_owned(),
    };
    // The session's first one, and one on each side of the call.
    assert_eq!(failures, [hidden.clone(), hidden.clone(), hidden]);
}
