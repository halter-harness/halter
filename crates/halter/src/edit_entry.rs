//! The hidden mode that takes one step of an edit, or reads files, inside the session's sandbox.
//! Halter starts it there, writes the request as JSON on its standard input and reads the reply on
//! its standard output.

use std::io::{self, Read, Write};
use std::process::ExitCode;

use halter_core::tool::edit_step::{EntryRequest, answer};
use halter_core::tool::file_read::read_file;
use halter_core::tool::files_beside::beside_sha256;
use halter_core::tool::script_read::read_scripts;

/// Reads one request, takes its step and writes the reply. A request that cannot be read gets
/// no reply, and the reason goes to standard error, which Halter shows when no reply comes.
pub(crate) fn edit_entry() -> ExitCode {
    match take_step() {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            // There is nowhere else to say it if standard error is gone too.
            let _ = writeln!(io::stderr(), "{problem}");
            ExitCode::FAILURE
        }
    }
}

fn take_step() -> Result<(), String> {
    let mut bytes = Vec::new();
    io::stdin()
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read the edit request: {error}"))?;
    let request: EntryRequest = serde_json::from_slice(&bytes)
        .map_err(|error| format!("the edit request cannot be read: {error}"))?;
    let reply = match &request {
        EntryRequest::Edit(edit) => serde_json::to_vec(&answer(edit)),
        EntryRequest::Scripts(scripts) => serde_json::to_vec(&read_scripts(scripts)),
        EntryRequest::Beside(scripts) => serde_json::to_vec(&beside_sha256(scripts)),
        EntryRequest::File(file) => with_bytes(read_file(file)),
    }
    .map_err(|error| format!("the edit reply cannot be written: {error}"))?;
    io::stdout()
        .write_all(&reply)
        .map_err(|error| format!("the edit reply cannot be sent: {error}"))
}

/// The line that says how many bytes a file has, or why it was not read, and the bytes after it.
fn with_bytes(read: Result<Vec<u8>, String>) -> serde_json::Result<Vec<u8>> {
    let (said, bytes) = match read {
        Ok(bytes) => (Ok(bytes.len()), bytes),
        Err(problem) => (Err(problem), Vec::new()),
    };
    let mut reply = serde_json::to_vec::<Result<usize, String>>(&said)?;
    reply.push(b'\n');
    reply.extend(bytes);
    Ok(reply)
}
