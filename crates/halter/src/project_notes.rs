//! The user's notes about one project: listing them, and what the user does with them.

use std::path::{Path, PathBuf};

use halter_core::grant::GrantedValues;
use halter_core::notes::{
    NewNote, Note, NoteAnswer, NoteText, Notes, NotesError, NotesFile, Writer,
};
use halter_core::workspace_path::WorkspacePath;
use jiff::Timestamp;

use crate::halter_home::halter_home;
use crate::os_sandbox::project_name;

/// The notes of the project in one workspace.
pub(crate) struct ProjectNotes {
    file: NotesFile,
    workspace: PathBuf,
    /// What no new note may hold.
    granted: GrantedValues,
}

/// A note as the user is shown it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedNote {
    /// The note.
    pub(crate) note: Note,
    /// Whether it waits or is kept.
    pub(crate) standing: Standing,
}

/// Where a note stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Standing {
    /// It waits for the user's yes, and no session is sent it.
    Waiting,
    /// It is kept, and new sessions are sent it.
    Kept,
    /// It is kept, and no session is sent it since this path is gone from the workspace.
    OutOfDate(WorkspacePath),
}

impl ProjectNotes {
    /// The notes about the project in `workspace`, whose links are followed already, or why
    /// there is nowhere to keep them. No new one may hold one of the values `granted`.
    pub(crate) fn new(workspace: &Path, granted: GrantedValues) -> Result<ProjectNotes, String> {
        let folder = halter_home()?.join("notes").join(project_name(workspace));
        Ok(ProjectNotes {
            file: NotesFile::new(folder.join("notes.jsonl")),
            workspace: workspace.to_path_buf(),
            granted,
        })
    }

    /// The notes as the file has them.
    pub(crate) fn read(&self) -> Result<Notes, NotesError> {
        self.file.read()
    }

    /// The ones that wait, the oldest first, and then the kept ones, the newest first.
    pub(crate) fn list(&self) -> Result<Vec<ListedNote>, String> {
        let Notes { waiting, kept } = self.read().map_err(|error| error.to_string())?;
        let waiting = waiting.into_iter().map(|note| ListedNote {
            note,
            standing: Standing::Waiting,
        });
        let kept = kept.into_iter().rev().map(|note| ListedNote {
            standing: note
                .gone(&self.workspace)
                .map_or(Standing::Kept, |path| Standing::OutOfDate(path.clone())),
            note,
        });
        Ok(waiting.chain(kept).collect())
    }

    /// Keeps `text`, which the user typed at `now`.
    pub(crate) fn remember(&self, text: &NoteText, now: Timestamp) -> Result<(), String> {
        self.refuse_a_credential(text)?;
        let note = NewNote {
            text: text.clone(),
            writer: Writer::User,
            about: Vec::new(),
        };
        self.file
            .write(note, now)
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Writes what the user said about `note` at `now`.
    pub(crate) fn answer(
        &self,
        note: &Note,
        answer: NoteAnswer,
        now: Timestamp,
    ) -> Result<(), String> {
        self.file
            .answer(note, answer, now)
            .map_err(|error| error.to_string())
    }

    /// Keeps `edited`, what the user made of `note` at `now`, in its place. Returns whether it
    /// says something else than before; when it does not, the note stays as it was.
    pub(crate) fn reword(&self, note: &Note, edited: &str, now: Timestamp) -> Result<bool, String> {
        let text = NoteText::new(edited).map_err(|why| why.to_string())?;
        if text == note.text {
            return Ok(false);
        }
        self.refuse_a_credential(&text)?;
        self.file
            .reword(note, text, now)
            .map_err(|error| error.to_string())?;
        Ok(true)
    }

    fn refuse_a_credential(&self, text: &NoteText) -> Result<(), String> {
        if self.granted.are_in(text.as_str()) {
            return Err("the note holds a credential this session was granted".to_owned());
        }
        Ok(())
    }
}
