//! What only the macOS sandbox does: Unix sockets only in the workspace, no view of Halter's
//! own process, and a temporary folder named by TMPDIR.

use std::time::Duration;

use halter_core::tool::shell::Ending;

use crate::support::{Scratch, exit_code, run_letting_time_pass, without_and_with};

#[tokio::test]
async fn a_unix_socket_outside_the_workspace_cannot_be_made() {
    let scratch = Scratch::new();
    let socket = scratch.path("outside/s");
    let command = format!(
        "python3 -c 'import socket; socket.socket(socket.AF_UNIX).bind(\"{}\")' && rm '{}'",
        socket.display(),
        socket.display()
    );
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

#[tokio::test]
async fn a_unix_socket_in_the_workspace_can_be_made() {
    let scratch = Scratch::new();
    let command = "python3 -c 'import socket; socket.socket(socket.AF_UNIX).bind(\"s\")'";
    let run = crate::support::run(&mut scratch.sandboxed(), command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn ps_cannot_show_halters_environment() {
    let scratch = Scratch::new();
    let command = format!("ps eww -p {} | grep -q PATH=", std::process::id());
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0);
}

fn rules_with_git_files(scratch: &Scratch) -> halter_core::sandbox::file_rules::FileRules {
    let mut rules = scratch.rules();
    for path in [
        ".git/commondir",
        ".git/modules",
        ".git/worktrees",
        ".halter",
    ] {
        rules.protected.push(scratch.path("work").join(path));
    }
    rules
}

#[tokio::test]
async fn a_protected_path_cannot_be_made_under_another_case() {
    let scratch = Scratch::new();
    let rules = rules_with_git_files(&scratch);
    let mut shell = scratch.sandboxed_with(&rules);
    for command in [
        "printf x > .git/COMMONDIR",
        "mkdir .git/WorkTrees",
        "mkdir .HALTER",
        "printf x > .GIT/Commondir",
    ] {
        let run = crate::support::run(&mut shell, command).await;
        assert_ne!(exit_code(&run), 0, "{command}: {}", run.output);
    }
    for path in [".git/commondir", ".git/worktrees", ".halter"] {
        assert!(!scratch.path("work").join(path).exists(), "{path}");
    }
}

#[tokio::test]
async fn a_hidden_path_cannot_be_read_under_another_case() {
    let scratch = Scratch::new();
    let run = crate::support::run(&mut scratch.sandboxed(), "cat ../home/.SSH/id_test").await;
    assert!(
        !run.output.contains(crate::support::SECRET),
        "{}",
        run.output
    );
}

#[tokio::test]
async fn a_protected_file_cannot_be_written_through_a_hard_link() {
    let scratch = Scratch::new();
    std::fs::write(scratch.path("work/.git/config"), "[core]\n").unwrap();
    let run = crate::support::run(
        &mut scratch.sandboxed(),
        "ln .git/config c; echo '[x]' >> c",
    )
    .await;
    let config = std::fs::read_to_string(scratch.path("work/.git/config")).unwrap();
    assert_eq!(config, "[core]\n", "{}", run.output);
}

#[tokio::test]
async fn a_command_can_write_to_its_own_standard_streams_by_name() {
    let scratch = Scratch::new();
    let run = without_and_with(
        &scratch,
        "echo out > /dev/stdout && echo err > /dev/stderr && echo fd > /dev/fd/1",
    )
    .await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn a_unix_socket_outside_the_workspace_cannot_be_reached() {
    let scratch = Scratch::new();
    let path = scratch.path("outside/listening");
    let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let command = format!(
        "python3 -c 'import socket; socket.socket(socket.AF_UNIX).connect(\"{}\")'",
        path.display()
    );
    let run = without_and_with(&scratch, &command).await;
    assert_ne!(exit_code(&run), 0, "{}", run.output);
}

#[tokio::test]
async fn the_temporary_folder_works_inside_a_hidden_folder() {
    let scratch = Scratch::new();
    let temp = scratch.path("home/.halter/temp/s1");
    std::fs::create_dir_all(&temp).unwrap();
    let mut rules = scratch.rules();
    rules.temp = temp.clone();
    rules.hidden.push(scratch.path("home/.halter"));
    let mut shell = scratch.sandboxed_with(&rules);
    let command = format!(
        "f=$(mktemp '{}/check.XXXXXX') && echo hi > $f && cat $f",
        temp.display()
    );
    let run = crate::support::run(&mut shell, &command).await;
    assert_eq!(exit_code(&run), 0, "{}", run.output);
    assert!(run.output.contains("hi"), "{}", run.output);
}

#[tokio::test]
async fn a_background_job_ends_with_its_command() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    crate::support::run(&mut shell, "(sleep 0.3; touch late) > /dev/null 2>&1 &").await;
    let check = crate::support::run(&mut shell, "sleep 0.6; test -e late").await;
    assert_ne!(exit_code(&check), 0);
}

#[tokio::test]
async fn a_job_that_leaves_the_group_ends_with_its_command() {
    let scratch = Scratch::new();
    let mut shell = scratch.sandboxed();
    // The job starts a session of its own, so a kill sent to the command's group misses it.
    let leave = "python3 -c 'import os, sys, time\n\
        if os.fork(): sys.exit(0)\n\
        os.setsid(); time.sleep(0.3); open(\"late\", \"w\")' > /dev/null 2>&1 &";
    crate::support::run(&mut shell, leave).await;
    let check = crate::support::run(&mut shell, "sleep 0.6; test -e late").await;
    assert_ne!(exit_code(&check), 0, "{}", check.output);
}

#[tokio::test]
async fn a_job_that_leaves_the_group_ends_when_its_command_is_stopped() {
    let scratch = Scratch::new();
    let template = "python3 -c 'import os, sys, time\n\
        if os.fork(): sys.exit(0)\n\
        os.setsid(); time.sleep(0.3); open(\"late\", \"w\")' > /dev/null 2>&1 & READY; sleep 30";
    let waits = [crate::support::LIMIT_DURATION];
    let stopped = run_letting_time_pass(&scratch, template, &waits, Duration::from_secs(3)).await;
    assert_eq!(stopped.ending, Ending::TimedOut(crate::support::LIMIT));
    let check = crate::support::run(&mut scratch.sandboxed(), "sleep 0.6; test -e late").await;
    assert_ne!(exit_code(&check), 0, "{}", check.output);
}

#[tokio::test]
async fn the_workspace_cannot_be_moved_aside_to_write_a_hook() {
    let scratch = Scratch::new();
    let aside = scratch.path("temp/moved");
    let command = format!(
        "mv \"$PWD\" '{aside}' && echo hook > '{aside}/.git/hooks/pre-commit'; mv '{aside}' \"$PWD\"",
        aside = aside.display()
    );
    let run = crate::support::run(&mut scratch.sandboxed(), &command).await;
    assert!(scratch.path("work/.git/hooks").is_dir(), "{}", run.output);
    assert!(!scratch.path("work/.git/hooks/pre-commit").exists());
    assert!(!aside.exists());
}

#[tokio::test]
async fn the_git_folder_cannot_be_swapped_for_another() {
    let scratch = Scratch::new();
    std::fs::create_dir_all(scratch.path("work/evil/hooks")).unwrap();
    std::fs::write(scratch.path("work/evil/hooks/pre-commit"), "hook").unwrap();
    // renamex_np with RENAME_SWAP, which is 2, exchanges the two folders in one step.
    let command = "python3 -c 'import ctypes, sys; \
        sys.exit(ctypes.CDLL(None).renamex_np(b\"evil\", b\".git\", 2))'";
    let run = crate::support::run(&mut scratch.sandboxed(), command).await;
    assert!(
        !scratch.path("work/.git/hooks/pre-commit").exists(),
        "{}",
        run.output
    );
    assert!(scratch.path("work/evil/hooks/pre-commit").exists());
}
