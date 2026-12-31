//! Looks at a push in the sandbox, through the process that Halter starts for it.

use std::path::Path;
use std::process::Command;

use halter_core::checkpoint_store::git_program::find_git;
use halter_core::policy::Policy;

use crate::host_question::{Scratch, clock, program};
use crate::support::within_3_seconds;

fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(folder)
        .args(["-c", "user.name=Sam", "-c", "user.email=sam@example.com"])
        .args(arguments)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[tokio::test]
async fn a_look_in_the_sandbox_brings_back_the_pack_and_leaves_nothing_behind() {
    let scratch = Scratch::new();
    let work = scratch.0.join("work");
    git(&work, &["init", "-q", "-b", "feature-x"]);
    let address = "https://github.com/acme/shop.git";
    git(&work, &["remote", "add", "origin", address]);
    std::fs::write(work.join("shop.txt"), "one\n").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "Start the shop"]);
    let commit = git(&work, &["rev-parse", "HEAD"]);

    let sandbox = scratch.sandbox_of(program(), &Policy::default());
    let job = sandbox.push_look(&find_git().unwrap()).unwrap();
    let clock = clock();
    let found = within_3_seconds(job.remote("origin", &clock)).await;
    assert_eq!(found.unwrap().address, address);
    let looked_at = within_3_seconds(job.commits("feature-x", Vec::new(), &clock)).await;
    let looked_at = looked_at.unwrap();
    assert_eq!(looked_at.look.commit, commit);
    assert_eq!(looked_at.look.titles, ["Start the shop"]);

    // The bytes that came back hold the whole branch: another repository can take them alone.
    let other = scratch.0.join("other");
    std::fs::create_dir(&other).unwrap();
    git(&other, &["init", "-q"]);
    let pack = other.join("sent.pack");
    std::fs::write(&pack, &looked_at.pack).unwrap();
    git(&other, &["index-pack", "--strict", "sent.pack"]);

    let gone = within_3_seconds(job.commits("gone", Vec::new(), &clock)).await;
    assert!(gone.unwrap_err().contains("gone"));
    let left = std::fs::read_dir(scratch.0.join("halter/temp")).unwrap();
    let mut names = left.map(|entry| entry.unwrap().file_name());
    assert!(names.all(|name| !name.to_string_lossy().ends_with(".push")));
}
