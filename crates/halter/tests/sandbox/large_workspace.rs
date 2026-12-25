//! Runs a session in a workspace with thousands of folders, where the look at Git repositories goes
//! only by what changed, and checks that nothing planted gets past it.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use halter_core::event::{EndReason, Entry};
use halter_core::nested_git::{GitFinding, GitFindings};
use halter_core::scripted_model::ScriptedModel;
use halter_core::session::{Command, OpenSessionHandle, open};
use serde_json::json;

use crate::host_question::{Scratch, done, prompt_end, send};
use crate::nested_git::{MAKE_LIB, call, with_a_watch_that};
use crate::support::within_3_seconds;

/// More than a session needs until the system watches a few thousand folders.
const PROMPTS: usize = 200;

/// A session in a large workspace. Each prompt has it run the script `next`, which the test writes.
struct Large {
    scratch: Scratch,
    session: OpenSessionHandle,
}

impl Large {
    /// One whose next look at Git repositories goes by what changed.
    async fn new() -> Large {
        let scratch = Scratch::new();
        let work = scratch.0.join("work");
        for folder in 0..4_100 {
            fs::create_dir_all(work.join(format!("folders/{folder}"))).expect("it is writable");
        }
        // The sandbox maps root to another user, who must still be able to use the folder.
        fs::set_permissions(&work, fs::Permissions::from_mode(0o777)).expect("the test owns it");
        let log = scratch.0.join("requests");
        let instead = format!(
            "echo \"$request\" >> '{}'; exec bwrap \"$@\" <<< \"$request\"",
            log.display()
        );
        let setup = with_a_watch_that(&scratch, &instead);
        let run_next = || [call("shell", json!({"command": "sh ./next"})), done()];
        let replies = (0..PROMPTS).flat_map(|_| run_next()).collect();
        let session = open(setup, ScriptedModel::new(replies), None).expect("the session opens");
        let mut large = Large { scratch, session };
        large.run(MAKE_LIB).await;
        while !large.went_by_changes() {
            large.run("true").await;
        }
        large
    }

    /// Runs `command` in a prompt of its own and returns what was found in Git repositories.
    async fn run(&mut self, command: &str) -> Option<GitFindings> {
        let next = self.scratch.0.join("work/next");
        fs::write(next, command).expect("it is writable");
        let earlier = self.findings().len();
        send(&self.session, Command::Message("go on".to_owned())).await;
        let ended = within_3_seconds(prompt_end(&mut self.session.events)).await;
        assert_eq!(ended, EndReason::Completed);
        self.findings().into_iter().nth(earlier)
    }

    fn findings(&self) -> Vec<GitFindings> {
        let lines = self.scratch.lines().into_iter();
        lines
            .filter_map(|line| match line.entry {
                Entry::GitChecked { findings, .. } => Some(findings),
                _ => None,
            })
            .collect()
    }

    /// Whether the last look went only by what changed.
    fn went_by_changes(&self) -> bool {
        let log = fs::read_to_string(self.scratch.0.join("requests")).expect("it was written");
        let last = log.lines().last().expect("there was a look");
        let request: serde_json::Value = serde_json::from_str(last).expect("it is plain data");
        !request["since"].is_null()
    }

    async fn close(self) {
        send(&self.session, Command::Close).await;
        let ended = self.session.finish().await;
        ended.expect("the session ends cleanly");
    }
}

fn found(folder: &str, name: &str) -> GitFinding {
    GitFinding {
        folder: folder.to_owned(),
        names: vec![name.to_owned()],
    }
}

const NEW_REPOSITORY: &str = "mkdir -p folders/7/new/.git/objects folders/7/new/.git/refs && \
     echo 'ref: refs/heads/main' > folders/7/new/.git/HEAD && \
     printf '[core]\\n\\tfsmonitor = ./planted\\n' > folders/7/new/.git/config";

#[tokio::test]
async fn what_a_command_plants_is_gone_after_a_look_at_what_changed() {
    let mut large = Large::new().await;
    // The watch says nothing about the folder with the hooks.
    let hook = "echo planted > lib/.git/hooks/pre-commit";
    let findings = large.run(hook).await.expect("the hook is found");
    assert!(large.went_by_changes());
    assert_eq!(findings.undone, [found("lib", "hooks/pre-commit")]);
    let findings = large.run(NEW_REPOSITORY).await;
    let findings = findings.expect("the new repository is found");
    assert!(large.went_by_changes());
    assert_eq!(findings.undone, [found("folders/7/new", "core.fsmonitor")]);
    assert_eq!(large.run("true").await, None);
    let work = large.scratch.0.join("work");
    assert!(!work.join("lib/.git/hooks/pre-commit").exists());
    large.close().await;
}

#[tokio::test]
async fn everything_is_looked_at_after_more_changes_than_a_look_goes_by() {
    let mut large = Large::new().await;
    // The files of a folder that is not watched yet can all be told as one change, the folder.
    large.run("mkdir many").await;
    let many = "for file in $(seq 2100); do : > many/$file; done";
    let findings = large.run(&format!("{NEW_REPOSITORY} && {many}")).await;
    assert!(!large.went_by_changes());
    let findings = findings.expect("the new repository is found");
    assert_eq!(findings.undone, [found("folders/7/new", "core.fsmonitor")]);
    large.run("true").await;
    assert!(large.went_by_changes());
    large.close().await;
}
