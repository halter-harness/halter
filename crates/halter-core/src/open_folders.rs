//! The folders outside the project that the user opened to commands for a session, as its record tells,
//! and the lines about them that a result gains.

use crate::active_path::active_path;
use crate::approval::{Decision, Question, still_opens};
use crate::event::{Entry, Line};
use crate::when_asked::WhenAsked;

/// The line added to a call's result when a folder was opened that its command could not write
/// in. `{folder}` is filled in.
pub(crate) const OPENED_FOLDER_LINE: &str = "Halter then opened {folder} for the rest of this \
    session, so a command can write in it now. Halter did not run this command again.";

/// The line added to a call's result when its command could not write in a folder that the user kept
/// closed earlier in the session. `{folder}` is filled in.
pub(crate) const KEPT_CLOSED_FOLDER_LINE: &str = "The user already said no to commands writing in \
    {folder} in this session, so Halter did not ask again.";

/// The line added to a call's result when the user opened a folder that Halter can't open. `{folder}`
/// is filled in.
pub(crate) const COULD_NOT_OPEN_LINE: &str = "Commands may write in {folder} now, but Halter \
    could not open it: it is gone, its disk does not answer, or it holds too many files to look \
    after the Git repositories in it.";

/// The line added to a call's result when the reviewer's table kept what its command came up against
/// closed. `{what}` is filled in with the folder or the hosts.
pub(crate) const NOT_OPENED_LINE: &str = "Halter kept {what} closed, since nothing the user wrote \
    asks for it. Do not try another way. Go on without it, or tell the user what you need and why.";

/// The line added to a call's result when its command could not write in a folder that the user can't
/// be asked about yet. `{folder}` is filled in.
pub(crate) const ASKED_WITHOUT_JOBS_LINE: &str = "Halter asks the user about writing in {folder} \
    only while no job runs.";

/// The line added to a call's result when its command could not write in a folder that the mode bypass
/// can't open yet. `{folder}` is filled in.
pub(crate) const OPENED_WITHOUT_JOBS_LINE: &str = "Halter opens {folder} for commands to write in \
    only while no job runs.";

/// The folders that the user opened in the session of `lines`, in the order they did, each named
/// once. One opened on a branch that they rewound away from is asked about again. One that the mode
/// bypass opened counts only while the session, which `when_asked` answers now, is in it.
pub fn recorded_open_folders(lines: &[Line], when_asked: WhenAsked) -> Vec<String> {
    // The question a decision answers: the last one asked, which is about a folder or not.
    let mut open: Option<(&str, Option<&String>)> = None;
    let mut opened: Vec<String> = Vec::new();
    for line in active_path(lines) {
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
                decided_by,
                ..
            } => {
                if let Some((asked_id, Some(folder))) = open.take()
                    && asked_id == call_id
                    && still_opens(*decided_by, when_asked)
                    && !opened.contains(folder)
                {
                    opened.push(folder.clone());
                }
            }
            Entry::SessionChanged(change) => {
                if let Some(folder) = &change.opened_folder
                    && !opened.contains(folder)
                {
                    opened.push(folder.clone());
                }
            }
            _ => {}
        }
    }
    opened
}
