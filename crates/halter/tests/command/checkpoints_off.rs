//! The `--no-checkpoints` flag and the policy's `enabled`: what the record says when the user
//! switches checkpoints off.

use std::fs;

use halter_core::checkpoints::{Checkpoints, CheckpointsOff};
use halter_core::event::Entry;

use crate::model_server::{ModelServer, text};
use crate::scratch::{Scratch, last_error_line, output};

const TASK: &str = "Say hello.";

/// What each line that can say whether checkpoints are taken says, in file order.
pub(crate) fn recorded(scratch: &Scratch) -> Vec<Option<Checkpoints>> {
    scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::SessionStarted(manifest) => Some(manifest.checkpoints),
            Entry::SessionResumed { checkpoints, .. } => Some(checkpoints),
            _ => None,
        })
        .collect()
}

pub(crate) fn off(reason: CheckpointsOff) -> Checkpoints {
    Checkpoints::Off { reason }
}

fn switch_off_in_the_policy(scratch: &Scratch) {
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().expect("it is in a folder")).expect("the folder is made");
    fs::write(&policy, "[checkpoints]\nenabled = false\n").expect("the policy is written");
}

pub(crate) fn run(scratch: &Scratch, flags: &[&str]) {
    let ended = output(scratch.run(TASK, flags));
    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
}

pub(crate) fn resume(scratch: &Scratch, arguments: &[&str]) {
    let ended = output(scratch.resume(arguments));
    assert_eq!(ended.status.code(), Some(0), "{}", last_error_line(&ended));
}

#[test]
fn a_run_and_a_resume_record_that_the_flag_switched_checkpoints_off() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);

    run(&scratch, &["--no-checkpoints"]);
    resume(&scratch, &["Again.", "--no-checkpoints"]);

    assert_eq!(
        recorded(&scratch),
        [
            Some(off(CheckpointsOff::Flag)),
            Some(off(CheckpointsOff::Flag))
        ]
    );
}

#[test]
fn the_policy_switches_checkpoints_off_and_the_flag_is_named_when_both_do() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    switch_off_in_the_policy(&scratch);

    run(&scratch, &[]);
    resume(&scratch, &["Again.", "--no-checkpoints"]);

    assert_eq!(
        recorded(&scratch),
        [
            Some(off(CheckpointsOff::Policy)),
            Some(off(CheckpointsOff::Flag))
        ]
    );
}

#[test]
fn a_session_from_an_older_record_format_resumes_without_a_word_on_checkpoints() {
    let server = ModelServer::start(vec![text("Hello."), text("Hello again.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    run(&scratch, &[]);
    let record = scratch
        .sessions()
        .join(scratch.session_id())
        .join("record.jsonl");
    let written = fs::read_to_string(&record).expect("the record reads");
    assert!(written.contains("\"schema_version\":3,"));
    fs::write(
        &record,
        written.replacen("\"schema_version\":3,", "\"schema_version\":2,", 1),
    )
    .expect("the record is written");

    resume(&scratch, &["Again.", "--no-checkpoints"]);

    assert_eq!(recorded(&scratch).last(), Some(&None));
}
