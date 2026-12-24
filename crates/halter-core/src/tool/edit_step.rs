//! The steps of an edit as plain data, so that each can run in another process: inside the
//! sandbox in the `os` setting, where the operating system applies the session's file rules to
//! every read and write the edit makes.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::resume::{EditLanding, edit_landing};
use crate::tool::edit::{EditError, EditInput, apply_edit, plan_edit};
use crate::tool::file_read::FileRequest;
use crate::tool::script_read::ScriptRequest;

/// The halter binary's hidden mode that takes one step of an edit, reads script files or reads
/// one file, inside a sandbox. It reads an [`EntryRequest`] as JSON on standard input and writes
/// the reply as JSON on standard output: an [`EditReply`] for an edit, the files read for
/// script files, and the hash of what lies beside them. For one file, the reply is a line that says whether it was read, and its bytes
/// follow.
pub const EDIT_MODE: &str = "edit-entry";

/// What the edit mode is asked to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum EntryRequest {
    /// One step of an edit.
    Edit(EditRequest),
    /// Read the script files a questioned command runs.
    Scripts(ScriptRequest),
    /// Hash what lies beside those script files.
    Beside(ScriptRequest),
    /// Read one whole file.
    File(FileRequest),
}

/// One step of an edit, with what every step needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditRequest {
    /// The step to take.
    pub step: EditStep,
    /// The edit the model asked for.
    pub input: EditInput,
    /// The workspace a relative path is taken from.
    pub workspace: PathBuf,
    /// The session's id, which names the edit's temporary file with the call's id.
    pub session_id: String,
    /// The call's id.
    pub call_id: String,
}

/// What a step does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum EditStep {
    /// Works the edit out and gives its two hashes, writing nothing.
    Plan,
    /// Makes the edit, if working it out again gives the same two hashes.
    Apply {
        /// The file's hash before, or none for a new file.
        before_sha256: Option<String>,
        /// The file's hash once the edit is made.
        after_sha256: String,
    },
    /// Finds out whether an edit with these hashes, cut off part way, reached the file.
    Landing {
        /// The file's hash before, or none for a new file.
        before_sha256: Option<String>,
        /// The file's hash once the edit is made, if the intent line holds one.
        after_sha256: Option<String>,
    },
}

/// What a step found or did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum EditReply {
    /// The edit is worked out, with its two hashes.
    Planned {
        /// The file's hash before, or none for a new file.
        before_sha256: Option<String>,
        /// The file's hash once the edit is made.
        after_sha256: String,
    },
    /// The edit cannot be made, and nothing changed.
    Refused {
        /// Why, as the model is shown it.
        text: String,
    },
    /// The edit was made, perhaps without its folder flushed, as the text says.
    Made {
        /// What the model is shown.
        text: String,
    },
    /// The file holds what the edit wrote.
    Landed,
    /// The file is as it was before the edit, so the edit can be made now.
    NotLanded,
    /// Nobody can tell whether the edit was made.
    Unknown {
        /// Why, as part of a sentence.
        why: String,
    },
}

/// Takes the step `request` asks for, in this process.
///
/// A caller can rely on what `plan_edit`, `apply_edit` and the resume's landing check promise.
/// An `Apply` works the edit out again first, so it writes nothing when the file changed since
/// the plan: `Refused` then says so.
pub fn answer(request: &EditRequest) -> EditReply {
    let EditRequest {
        step,
        input,
        workspace,
        session_id,
        call_id,
    } = request;
    match step {
        EditStep::Plan => match plan_edit(input, workspace, session_id, call_id) {
            Ok(plan) => EditReply::Planned {
                before_sha256: plan.before_sha256,
                after_sha256: plan.after_sha256,
            },
            Err(error) => EditReply::Refused {
                text: error.to_string(),
            },
        },
        EditStep::Apply {
            before_sha256,
            after_sha256,
        } => {
            let changed = || EditReply::Refused {
                text: EditError::Changed {
                    path: input.path.clone(),
                }
                .to_string(),
            };
            let Ok(plan) = plan_edit(input, workspace, session_id, call_id) else {
                return changed();
            };
            if plan.before_sha256 != *before_sha256 || plan.after_sha256 != *after_sha256 {
                return changed();
            }
            match apply_edit(&plan) {
                Ok(text) => EditReply::Made { text },
                // The file was changed, so the edit did its job; the text says it may not last.
                Err(error @ EditError::NotFlushed { .. }) => EditReply::Made {
                    text: error.to_string(),
                },
                Err(error) => EditReply::Refused {
                    text: error.to_string(),
                },
            }
        }
        EditStep::Landing {
            before_sha256,
            after_sha256,
        } => match edit_landing(
            input,
            workspace,
            session_id,
            call_id,
            before_sha256.as_deref(),
            after_sha256.as_deref(),
        ) {
            EditLanding::NotLanded => EditReply::NotLanded,
            EditLanding::Landed => EditReply::Landed,
            EditLanding::Unknown(why) => EditReply::Unknown { why },
        },
    }
}
