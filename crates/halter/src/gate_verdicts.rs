//! `halter gate-verdicts`, a hidden command for measuring the gate: reads one command per line
//! as a JSON string and prints the gate's verdict on each as one JSON object per line.

use std::io::{self, BufRead, Write};

use halter_core::gate::read_command;

use crate::exit::Outcome;

/// Reads commands from standard input until it ends and prints a verdict line for each, with
/// no policy rules and the variables of this process's environment.
pub(crate) fn gate_verdicts() -> Outcome {
    let environment = |name: &str| std::env::var(name).ok();
    let mut out = io::stdout().lock();
    let mut count = 0_usize;
    for (index, line) in io::stdin().lock().lines().enumerate() {
        let line = match line {
            Ok(line) => line,
            Err(error) => {
                return Outcome::CannotRun(format!("cannot read standard input: {error}"));
            }
        };
        let Ok(command) = serde_json::from_str::<String>(&line) else {
            return Outcome::CannotRun(format!("line {} is not a JSON string", index + 1));
        };
        let verdict = read_command(&command, &[], &environment);
        let written = serde_json::to_string(&verdict)
            .map_err(|error| error.to_string())
            .and_then(|text| writeln!(out, "{text}").map_err(|error| error.to_string()));
        if let Err(problem) = written {
            return Outcome::CannotRun(format!("cannot write a verdict: {problem}"));
        }
        count += 1;
    }
    if let Err(error) = out.flush() {
        return Outcome::CannotRun(format!("cannot write to standard output: {error}"));
    }
    Outcome::Shown(format!("{count} commands read"))
}
