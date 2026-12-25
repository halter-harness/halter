//! Runs a session whose snapshots fail, and checks what its record says of them.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use halter_core::checkpoint_store::serve_job::StorePaths;
use halter_core::checkpoint_store::store_jobs::{StoreJobs, StorePlace};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::event::{EndReason, Entry, Line};
use halter_core::model::{Block, StopReason};
use halter_core::policy::{CheckpointSettings, Policy};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, open};
use halter_core::session_checkpoints::{CheckpointSetup, CheckpointStore};
use serde_json::json;

use crate::host_question::{Scratch, clock, done, prompt_end, reply, send};
use crate::support::{within_3_seconds, write_program};

pub(crate) const TOKEN: &str = "made-up-token-0123456789";

/// A store in `folder` that opens and then fails every job, naming a file with `TOKEN` in its
/// name.
pub(crate) async fn failing_store(folder: &Path, workspace: PathBuf) -> CheckpointStore {
    let failed = format!(
        r#"{{"answer":{{"Err":{{"kind":"git_failed","problem":"cannot store {TOKEN}.txt"}}}}}}"#
    );
    scripted_store(folder, workspace, &format!("*) echo '{failed}';;")).await
}

/// A store in `folder` that opens and then never ends a job, but for those that `answered` answers,
/// as arms of a shell's `case` over the job.
pub(crate) async fn hanging_store(
    folder: &Path,
    workspace: PathBuf,
    answered: &str,
) -> CheckpointStore {
    scripted_store(folder, workspace, &format!("{answered} *) exec sleep 60;;")).await
}

/// A store in `folder` that opens and answers every other job by `arms`, those of a shell's `case`
/// over the job.
async fn scripted_store(folder: &Path, workspace: PathBuf, arms: &str) -> CheckpointStore {
    let program = folder.join("snapshots");
    write_program(
        &program,
        &format!(
            "#!/bin/sh\ncase $(cat) in *'\"job\":\"open\"'*) echo '{{\"answer\":{{\"Ok\":\"2.43.0\"}}}}';; \
             {arms} esac\n"
        ),
    );
    let store = folder.join("store");
    fs::create_dir_all(&store).expect("the scratch folder is writable");
    let paths = StorePaths {
        git: "/usr/bin/git".into(),
        store,
        workspace,
    };
    let jobs = StoreJobs::new(StorePlace::Outside(program), paths);
    let settings = CheckpointSettings::default();
    CheckpointStore::open(
        jobs,
        "work-1".to_owned(),
        "program-1".to_owned(),
        &settings,
        &clock(),
    )
    .await
    .expect("the store opens")
}

/// The failure of such a store as a record may hold it.
pub(crate) fn hidden_failure() -> CheckpointFailure {
    CheckpointFailure::GitFailed {
        problem: "cannot store [CI_TOKEN].txt".to_owned(),
    }
}

/// The failed snapshots that `lines` tell of.
pub(crate) fn failures(lines: Vec<Line>) -> Vec<CheckpointFailure> {
    let failure = |line: Line| match line.entry {
        Entry::CheckpointFailed { failure, .. } => Some(failure),
        _ => None,
    };
    lines.into_iter().filter_map(failure).collect()
}

#[tokio::test]
async fn a_credential_in_what_git_says_of_a_file_is_hidden_in_the_record() {
    let scratch = Scratch::new();
    let store = failing_store(&scratch.0, scratch.0.join("work")).await;
    let mut setup = scratch.setup(Policy::default());
    let granted = setup.os_sandbox.take().unwrap().granting(
        &["CI_TOKEN".to_owned()],
        [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))],
        &BTreeMap::new(),
        &[],
    );
    setup.os_sandbox = Some(granted.unwrap());
    setup.checkpoints = CheckpointSetup::On(Box::new(store));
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
    // The session's first one, and one on each side of the call.
    let hidden = [hidden_failure(), hidden_failure(), hidden_failure()];
    assert_eq!(failures(scratch.lines()), hidden);
}
