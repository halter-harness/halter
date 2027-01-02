//! The folders outside the project that the user opened to commands for a session, as its record tells,
//! and the lines about them that a result gains.

use crate::active_path::active_path;
use crate::approval::{Decision, Question};
use crate::event::{Entry, Line};

/// The line added to a call's result when the user opened a folder that its command could not write
/// in. `{folder}` is filled in.
pub(crate) const OPENED_FOLDER_LINE: &str = "The user then let commands write in {folder} for the \
    rest of this session. Halter did not run this command again.";

/// The line added to a call's result when its command could not write in a folder that the user kept
/// closed earlier in the session. `{folder}` is filled in.
pub(crate) const KEPT_CLOSED_FOLDER_LINE: &str = "The user already said no to commands writing in \
    {folder} in this session, so Halter did not ask again.";

/// The line added to a call's result when the user opened a folder that Halter can't open. `{folder}`
/// is filled in.
pub(crate) const COULD_NOT_OPEN_LINE: &str = "The user lets commands write in {folder}, but Halter \
    could not open it: it is gone, its disk does not answer, or it holds too many files to look \
    after the Git repositories in it.";

/// The line added to a call's result when Halter closes the folders that the user opened, since the
/// look at the Git repositories took too long with them.
pub(crate) const CLOSED_AS_TOO_SLOW_LINE: &str = "Halter closes the folders outside the project that \
    the user had opened, since looking at the Git repositories took too long with them. Commands can't \
    write there any more.";

/// The line added to a call's result when its command could not write in a folder that the user can't
/// be asked about yet. `{folder}` is filled in.
pub(crate) const ASKED_WITHOUT_JOBS_LINE: &str = "Halter asks the user about writing in {folder} \
    only while no job runs.";

/// A folder that the user opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenedFolder {
    pub(crate) folder: String,
    /// The place in the record of their first yes to it.
    pub(crate) first_yes: u64,
    /// The place of their last one.
    pub(crate) last_yes: u64,
}

/// The folders that the user opened in the session of `lines`, in the order they did, each named
/// once. One opened on a branch that they rewound away from is asked about again.
pub fn recorded_open_folders(lines: &[Line]) -> Vec<String> {
    let opened = opened_in(active_path(lines)).into_iter();
    opened.map(|opened| opened.folder).collect()
}

/// The folders that the user opened in `lines`, in the order they did.
pub(crate) fn opened_in<'a>(lines: impl IntoIterator<Item = &'a Line>) -> Vec<OpenedFolder> {
    // The question a decision answers: the last one asked, which is about a folder or not.
    let mut open: Option<(&str, Option<&String>)> = None;
    let mut opened: Vec<OpenedFolder> = Vec::new();
    let mut add =
        |folder: &String, yes: u64| match opened.iter_mut().find(|opened| opened.folder == *folder)
        {
            Some(opened) => opened.last_yes = yes,
            None => opened.push(OpenedFolder {
                folder: folder.clone(),
                first_yes: yes,
                last_yes: yes,
            }),
        };
    for line in lines {
        match &line.entry {
            Entry::ApprovalRequested {
                call_id, question, ..
            } => {
                let folder = match question {
                    Question::Folder { folder } => Some(folder),
                    Question::Command { .. }
                    | Question::Keys { .. }
                    | Question::Hosts { .. }
                    | Question::ToolCall { .. } => None,
                };
                open = Some((call_id, folder));
            }
            Entry::ApprovalDecided {
                call_id,
                decision: Decision::Allowed,
                ..
            } => {
                if let Some((asked_id, Some(folder))) = open.take()
                    && asked_id == call_id
                {
                    add(folder, line.seq);
                }
            }
            Entry::SessionChanged(change) => {
                if let Some(folder) = &change.opened_folder {
                    add(folder, line.seq);
                }
            }
            _ => {}
        }
    }
    opened
}
