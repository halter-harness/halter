//! Runs the built `halter` binary the way a user would.

use std::process::Command;

fn halter(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_halter"))
        .args(args)
        .output()
        .expect("the test build always contains the halter binary")
}

#[test]
fn version_flag_prints_the_crate_version() {
    let output = halter(&["--version"]);
    assert!(output.status.success());
    let expected = format!("halter {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn unknown_argument_fails_with_usage_error() {
    let output = halter(&["run"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown argument"));
}
