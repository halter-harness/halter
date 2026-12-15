//! The `halter` command. For now it only reports its version: the harness itself is not built yet.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the command writes its answer and its errors straight to the terminal"
)]

use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("halter {VERSION}");
            ExitCode::SUCCESS
        }
        None => {
            println!("halter {VERSION}: being built, nothing works yet.");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("halter: unknown argument {other:?}. Only --version works so far.");
            ExitCode::from(2)
        }
    }
}
