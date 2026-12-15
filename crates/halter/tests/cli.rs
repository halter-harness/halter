//! Runs the built `halter` binary the way a user would.

use std::process::{Command, Output};

fn halter(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_halter"))
        .args(args)
        .output()
        .expect("the test build always contains the halter binary")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn version_flag_names_the_version_commit_and_dirty_flag() {
    let output = halter(&["--version"]);
    assert!(output.status.success());
    // The build script sets these for every target in the package, this test included.
    let dirty = match env!("HALTER_DIRTY") {
        "true" => ", dirty",
        _ => "",
    };
    let expected = format!(
        "halter {} (commit {}{dirty})\n",
        env!("CARGO_PKG_VERSION"),
        env!("HALTER_COMMIT")
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn no_arguments_print_usage_and_exit_with_status_2() {
    let output = halter(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("Usage: halter <COMMAND>"),
        "got {:?}",
        stderr(&output)
    );
}

#[test]
fn run_without_a_profile_fails_with_usage_error() {
    let output = halter(&["run", "make the tests pass"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("--profile <FILE>"),
        "got {:?}",
        stderr(&output)
    );
}

#[test]
fn resume_without_a_prompt_says_it_is_not_built() {
    let output = halter(&["resume", "example-session"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        stderr(&output),
        "halter: resume is not built yet, so session \"example-session\" was not resumed\n"
    );
}

#[test]
fn resume_with_a_prompt_says_the_prompt_was_not_sent() {
    let output = halter(&["resume", "example-session", "now add a test"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        stderr(&output),
        "halter: resume is not built yet, so session \"example-session\" was not sent \"now add a test\"\n"
    );
}

#[test]
fn unknown_subcommand_fails_with_usage_error() {
    let output = halter(&["frobnicate"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("unrecognized subcommand"),
        "got {:?}",
        stderr(&output)
    );
}

#[test]
fn run_without_a_prompt_fails_with_usage_error() {
    let output = halter(&["run"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("<PROMPT>"),
        "got {:?}",
        stderr(&output)
    );
}

#[test]
fn an_empty_prompt_is_refused_before_anything_else() {
    let output = halter(&["run", "  ", "--profile", "no-such-profile.toml"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stderr(&output), "halter: the prompt is empty\n");
}
