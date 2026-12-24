//! What opens the files that the user sends with a message.

use std::path::Path;

use halter_core::clock::SystemClock;
use halter_core::picked_file::FilePicker;
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::exit::Outcome;

/// Opens files for the session in `session_folder` that works in `workspace`, in its `sandbox` when
/// it has one.
pub(crate) fn file_picker(
    sandbox: Option<&SessionSandbox>,
    workspace: &Path,
    session_folder: &Path,
) -> Result<FilePicker<SystemClock>, Outcome> {
    let Some(sandbox) = sandbox else {
        let entry = std::env::current_exe().map_err(|error| {
            Outcome::CannotRun(format!("cannot find the halter binary: {error}"))
        })?;
        return Ok(FilePicker::outside(
            &entry,
            workspace,
            session_folder,
            SystemClock,
        ));
    };
    Ok(FilePicker::sandboxed(sandbox, session_folder, SystemClock))
}
