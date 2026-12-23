//! What line 0 of a new session says of its skills and notes.

use std::path::Path;

use halter_core::extensions::Extensions;
use halter_core::sandbox::session_sandbox::SessionSandbox;

use crate::notes_setup::notes_setup;
use crate::skills_setup::{FoundAndApproved, skills_setup};

/// What session `session_id` in `workspace` gets of the `skills` that were found and of the
/// user's notes, or none when it gets neither, and a sentence for each thing the user should know.
/// The session's copy of the skills is made here.
pub(crate) fn extensions_setup(
    workspace: &Path,
    skills: &FoundAndApproved,
    sandbox: Option<&SessionSandbox>,
    sessions_dir: &Path,
    session_id: &str,
) -> (Option<Extensions>, Vec<String>) {
    let (skills, mut notices) = skills_setup(skills, sandbox, sessions_dir, session_id);
    let (notes, about_notes) = notes_setup(workspace, sandbox);
    notices.extend(about_notes);
    let extensions = Extensions {
        skills,
        notes,
        ..Extensions::default()
    };
    (extensions.if_any(), notices)
}
