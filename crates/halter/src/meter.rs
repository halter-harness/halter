//! `halter meter`: prints the meter's line for every model call in a session, and the totals.

use std::io::{self, Write};

use halter_core::meter::{MeterRow, meter_rows};
use halter_core::record::read_lines;

use crate::MeterArgs;
use crate::exit::Outcome;
use crate::meter_line::{meter_line, totals_line};
use crate::sessions_dir::sessions_dir;

/// Reads the session's record without locking it, so it works on a running session too, and
/// prints its meter to standard output.
pub(crate) fn meter(args: MeterArgs) -> Outcome {
    let sessions_dir = match sessions_dir(args.session_dir) {
        Ok(folder) => folder,
        Err(problem) => return Outcome::CannotRun(problem),
    };
    let lines = match read_lines(&sessions_dir, &args.session_id) {
        Ok(lines) => lines,
        Err(error) => return error.into(),
    };
    let rows = meter_rows(&lines);
    match print_meter(&mut io::stdout().lock(), &rows) {
        Ok(()) => Outcome::Shown(format!(
            "{} model calls in session {}",
            rows.len(),
            args.session_id
        )),
        Err(error) => Outcome::CannotRun(format!("cannot write to standard output: {error}")),
    }
}

fn print_meter(out: &mut impl Write, rows: &[MeterRow]) -> io::Result<()> {
    let mut prompt = None;
    for row in rows {
        // Turn numbers start again with each prompt, so each prompt gets a heading.
        if prompt != Some(row.prompt) {
            prompt = Some(row.prompt);
            writeln!(out, "prompt {}", row.prompt)?;
        }
        out.write_all(meter_line(row).as_bytes())?;
    }
    out.write_all(totals_line(rows).as_bytes())?;
    out.flush()
}
