//! What line 0 of a new session says of its skills and notes.

use std::path::Path;

use halter_core::extensions::Extensions;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::skills::Skill;

use crate::notes_setup::notes_setup;
use crate::skills_setup::copied;

/// The skills and notes of the new session `session_id` in `workspace`, or none when it has
/// neither, and a sentence for each thing the user should know about them. The copy of the
/// `chosen` skills is made here.
pub(crate) fn extensions_setup(
    workspace: &Path,
    chosen: Vec<Skill>,
    sandbox: Option<&SessionSandbox>,
    sessions_dir: &Path,
    session_id: &str,
) -> (Option<Extensions>, Vec<String>) {
    let (notes, mut notices) = notes_setup(workspace, sandbox);
    let (skills, about_skills) = copied(chosen, sandbox, sessions_dir, session_id);
    notices.extend(about_skills);
    let extensions = Extensions {
        skills,
        notes,
        ..Extensions::default()
    };
    (extensions.if_any(), notices)
}
