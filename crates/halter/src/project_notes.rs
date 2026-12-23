//! The user's notes about one project: listing them, and what the user does with them.

use std::path::{Path, PathBuf};

use halter_core::added_tool::CallEnding;
use halter_core::grant::GrantedValues;
use halter_core::notes::{
    NewNote, Note, NoteAnswer, NoteText, Notes, NotesError, NotesFile, Proposal, Sending, Writer,
};
use jiff::Timestamp;

use crate::halter_home::halter_home;
use crate::os_sandbox::project_name;

/// The notes of the project in one workspace.
#[derive(Debug)]
pub(crate) struct ProjectNotes {
    file: NotesFile,
    workspace: PathBuf,
    /// The credentials the session was granted, or none outside one. No new note may hold one,
    /// and a kept note that does is not sent.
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
    /// It is kept, and new sessions are sent it or not, as this says.
    Kept(Sending),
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
        let notes = self.read().map_err(|error| error.to_string())?;
        let waiting = notes.waiting.iter().map(|note| ListedNote {
            note: note.clone(),
            standing: Standing::Waiting,
        });
        let kept = notes.kept_and_whether_sent(&self.workspace, &self.granted);
        let kept = kept.into_iter().map(|(note, sending)| ListedNote {
            note: note.clone(),
            standing: Standing::Kept(sending),
        });
        Ok(waiting.chain(kept).collect())
    }

    /// Keeps `text`, which the user typed at `now`, or says in a sentence why not.
    pub(crate) fn remember(&self, text: &NoteText, now: Timestamp) -> Result<(), String> {
        self.refuse_a_credential(text.as_str(), NOT_KEPT)?;
        let note = NewNote {
            text: text.clone(),
            writer: Writer::User,
            about: Vec::new(),
        };
        self.file
            .write(note, now)
            .map(drop)
            .map_err(|error| undone(NOT_KEPT, &error))
    }

    /// Writes `proposal`, a note that the model of `session` proposes at `now`. It waits for the
    /// user's yes. One that was not written comes back as why, in a sentence for the model.
    pub(crate) fn propose(
        &self,
        proposal: Proposal,
        session: &str,
        now: Timestamp,
    ) -> Result<(), CallEnding> {
        let not_sent = |why: String| CallEnding::NotSent { why };
        let Proposal { text, about } = proposal;
        // The user reads the paths in /notes too, so they are held to the same.
        let paths = about.iter().map(ToString::to_string);
        for shown in std::iter::once(text.as_str().to_owned()).chain(paths) {
            self.refuse_a_credential(&shown, NOT_PROPOSED)
                .map_err(not_sent)?;
        }
        let failed = |error: &NotesError| not_sent(format!("{NOT_PROPOSED}: {error}."));
        let notes = self.read().map_err(|error| failed(&error))?;
        let mut others = notes.waiting.iter().chain(&notes.kept);
        if others.any(|note| note.text == text) {
            return Err(not_sent(format!("{NOT_PROPOSED}: it is there already.")));
        }
        let note = NewNote {
            text,
            writer: Writer::Model {
                session: session.to_owned(),
            },
            about,
        };
        if let Some(path) = note.gone(&self.workspace) {
            return Err(not_sent(format!(
                "{NOT_PROPOSED}: nothing is at {path} in the workspace."
            )));
        }
        match self.file.write_unless_busy(note, now) {
            Ok(_) => Ok(()),
            Err(error @ NotesError::MayBeWritten { .. }) => Err(CallEnding::NoAnswer {
                why: undone(NOT_PROPOSED, &error),
            }),
            Err(error) => Err(failed(&error)),
        }
    }

    /// Writes what the user said about `note` at `now`. A note that holds a granted credential
    /// can't be kept, since a later session may not know to leave it out. An answer that was not
    /// written comes back as a sentence on why.
    pub(crate) fn answer(
        &self,
        note: &Note,
        answer: NoteAnswer,
        now: Timestamp,
    ) -> Result<(), String> {
        let not_done = match answer {
            NoteAnswer::Keep => {
                self.refuse_a_credential(note.text.as_str(), NOT_KEPT)?;
                NOT_KEPT
            }
            NoteAnswer::Drop => "The note was not discarded",
            NoteAnswer::Delete => "The note was not deleted",
        };
        self.file
            .answer(note, answer, now)
            .map_err(|error| undone(not_done, &error))
    }

    /// Keeps `edited`, what the user made of `note` at `now`, in its place. Returns whether it
    /// says something else than before; when it does not, the note stays as it was. An edit that
    /// was not kept comes back as a sentence on why.
    pub(crate) fn reword(&self, note: &Note, edited: &str, now: Timestamp) -> Result<bool, String> {
        let text = NoteText::new(edited).map_err(|why| format!("{NOT_CHANGED}: {why}."))?;
        if text == note.text {
            return Ok(false);
        }
        self.refuse_a_credential(text.as_str(), NOT_CHANGED)?;
        self.file
            .reword(note, text, now)
            .map_err(|error| undone(NOT_CHANGED, &error))?;
        Ok(true)
    }

    fn refuse_a_credential(&self, text: &str, not_done: &str) -> Result<(), String> {
        if self.granted.are_in(text) {
            return Err(format!(
                "{not_done}: it holds a credential this session was granted."
            ));
        }
        Ok(())
    }
}

const NOT_PROPOSED: &str = "The note was not proposed";
const NOT_KEPT: &str = "The note was not kept";
const NOT_CHANGED: &str = "The note was not changed";

/// A sentence that says `not_done` and why, or that nobody can tell when a write failed half-way.
fn undone(not_done: &str, error: &NotesError) -> String {
    match error {
        NotesError::MayBeWritten { path, source } => format!(
            "Halter can't tell whether that was saved, because writing to {} failed: {source}.",
            path.display()
        ),
        NotesError::Io { .. }
        | NotesError::Busy { .. }
        | NotesError::Damaged { .. }
        | NotesError::NoSuchNote { .. } => {
            format!("{not_done}: {error}.")
        }
    }
}

#[cfg(test)]
mod tests {
    use halter_core::workspace_path::WorkspacePath;

    use super::*;

    /// The credential a made-up session was granted, too short to be masked.
    const PIN: &str = "4711";

    /// The notes in a file of the test's own, removed when the test ends.
    struct Scratch(ProjectNotes, PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let name = format!("halter-project-notes-{}-{name}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let notes = ProjectNotes {
                file: NotesFile::new(folder.join("notes.jsonl")),
                workspace: folder.clone(),
                granted: sandbox_values(),
            };
            Scratch(notes, folder)
        }

        /// Writes a note of a model's, and returns the notes as they are then.
        fn proposed(&self, text: &str) -> Vec<ListedNote> {
            let note = NewNote {
                text: NoteText::new(text).unwrap(),
                writer: Writer::Model {
                    session: "example-session".to_owned(),
                },
                about: Vec::new(),
            };
            self.0.file.write(note, at()).unwrap();
            self.0.list().unwrap()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A drop can't report an error, and a folder left in the temporary folder is
            // harmless.
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }

    fn sandbox_values() -> GrantedValues {
        GrantedValues::new(&["PIN".to_owned()], &[("PIN".into(), PIN.into())])
    }

    fn at() -> Timestamp {
        "2027-01-10T09:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_kept_note_with_a_credential_is_listed_as_one_this_session_does_not_get() {
        let Scratch(notes, _) = &Scratch::new("holds");
        // Kept by a session that was not granted the credential.
        let note = NewNote {
            text: NoteText::new("The door opens with 4711.").unwrap(),
            writer: Writer::User,
            about: Vec::new(),
        };
        notes.file.write(note, at()).unwrap();

        let listed = notes.list().unwrap();

        assert_eq!(listed[0].standing, Standing::Kept(Sending::HoldsCredential));
    }

    #[test]
    fn a_kept_note_past_the_limit_is_listed_as_one_no_session_gets() {
        let Scratch(notes, _) = &Scratch::new("limit");
        for number in 1..=41 {
            let text = NoteText::new(&format!("Note {number}.")).unwrap();
            notes.remember(&text, at()).unwrap();
        }

        let listed = notes.list().unwrap();

        let sent = Standing::Kept(Sending::Sent);
        assert!(listed[..40].iter().all(|listed| listed.standing == sent));
        assert_eq!(listed[40].note.number, 1);
        assert_eq!(listed[40].standing, Standing::Kept(Sending::PastLimit));
    }

    #[test]
    fn a_write_that_failed_half_way_is_never_said_to_have_done_nothing() {
        let half_way = NotesError::MayBeWritten {
            path: "notes.jsonl".into(),
            source: std::io::Error::other("the disk is full"),
        };
        assert_eq!(
            undone(NOT_KEPT, &half_way),
            "Halter can't tell whether that was saved, because writing to notes.jsonl failed: \
             the disk is full."
        );
        let answered = NotesError::NoSuchNote {
            number: 3,
            to: "keep",
        };
        assert_eq!(
            undone(NOT_KEPT, &answered),
            "The note was not kept: note 3 is no longer there to keep."
        );
    }

    fn proposal(text: &str, about: &[&str]) -> Proposal {
        let about = about.iter().map(|path| WorkspacePath::new(*path).unwrap());
        Proposal {
            text: NoteText::new(text).unwrap(),
            about: about.collect(),
        }
    }

    #[test]
    fn a_proposed_note_waits_and_names_its_session_and_what_it_is_about() {
        let Scratch(notes, folder) = &Scratch::new("proposed");
        std::fs::create_dir_all(folder.join("tests")).unwrap();

        let text = "Tests need the database first.";
        notes
            .propose(proposal(text, &["tests"]), "example-session", at())
            .unwrap();

        let all = notes.read().unwrap();
        assert_eq!(all.kept, []);
        let [note] = all.waiting.as_slice() else {
            panic!("{:?}", all.waiting);
        };
        assert_eq!(note.text.as_str(), text);
        assert_eq!(note.about, [WorkspacePath::new("tests").unwrap()]);
        let writer = Writer::Model {
            session: "example-session".to_owned(),
        };
        assert_eq!(note.writer, writer);
    }

    #[test]
    fn a_proposal_that_no_note_should_come_of_is_not_written_and_says_why() {
        let scratch = Scratch::new("not-proposed");
        scratch.proposed("Dates are in UTC.");
        let Scratch(notes, _) = &scratch;
        for (proposal, why) in [
            (
                proposal("The door opens with 4711.", &[]),
                "The note was not proposed: it holds a credential this session was granted.",
            ),
            (
                proposal("The door has a PIN.", &["door-4711.txt"]),
                "The note was not proposed: it holds a credential this session was granted.",
            ),
            (
                proposal("Dates are in UTC.", &[]),
                "The note was not proposed: it is there already.",
            ),
            (
                proposal("The client is generated.", &["src/client.py"]),
                "The note was not proposed: nothing is at src/client.py in the workspace.",
            ),
        ] {
            let not_written = notes.propose(proposal, "example-session", at());
            let why = why.to_owned();
            assert_eq!(not_written, Err(CallEnding::NotSent { why }));
        }
        assert_eq!(notes.list().unwrap().len(), 1);
    }

    #[test]
    fn a_typed_note_with_a_credential_is_not_written() {
        let Scratch(notes, _) = &Scratch::new("credential");
        let text = NoteText::new("The door opens with 4711.").unwrap();
        let refused = "The note was not kept: it holds a credential this session was granted.";
        assert_eq!(notes.remember(&text, at()), Err(refused.to_owned()));
        assert_eq!(notes.list(), Ok(Vec::new()));
    }

    #[test]
    fn an_answer_or_an_edit_that_is_refused_leaves_the_note_as_it_was() {
        let scratch = Scratch::new("refused");
        let before = scratch.proposed("The door opens with 4711.");
        let Scratch(notes, _) = &scratch;
        let note = &before[0].note;

        let kept = notes.answer(note, NoteAnswer::Keep, at());
        let because = "it holds a credential this session was granted.";
        assert_eq!(kept, Err(format!("The note was not kept: {because}")));
        let edited = notes.reword(note, "It opens with 4711.", at());
        assert_eq!(edited, Err(format!("The note was not changed: {because}")));
        let long = notes.reword(note, &"a".repeat(301), at());
        assert!(long.unwrap_err().contains("the most is 300"));
        assert_eq!(
            notes.reword(note, "The door opens with 4711.\n", at()),
            Ok(false)
        );
        assert_eq!(notes.list().as_ref(), Ok(&before));

        assert_eq!(notes.answer(note, NoteAnswer::Drop, at()), Ok(()));
        assert_eq!(notes.list(), Ok(Vec::new()));

        let dropped = notes.answer(note, NoteAnswer::Drop, at()).unwrap_err();
        assert!(
            dropped.starts_with("The note was not discarded: "),
            "{dropped}"
        );
        let deleted = notes.answer(note, NoteAnswer::Delete, at()).unwrap_err();
        assert!(
            deleted.starts_with("The note was not deleted: "),
            "{deleted}"
        );
    }

    #[test]
    fn the_newest_kept_note_is_listed_first_and_one_about_a_gone_file_is_out_of_date() {
        let scratch = Scratch::new("listed");
        scratch.proposed("Waits.");
        let Scratch(notes, folder) = &scratch;
        std::fs::write(folder.join("here.py"), "").unwrap();
        for (text, about) in [("Here.", "here.py"), ("Gone.", "gone.py")] {
            let note = NewNote {
                text: NoteText::new(text).unwrap(),
                writer: Writer::User,
                about: vec![WorkspacePath::new(about).unwrap()],
            };
            notes.file.write(note, at()).unwrap();
        }

        let listed = notes.list().unwrap();

        let listed: Vec<(u64, Standing)> = listed
            .into_iter()
            .map(|listed| (listed.note.number, listed.standing))
            .collect();
        let gone = WorkspacePath::new("gone.py").unwrap();
        assert_eq!(
            listed,
            [
                (1, Standing::Waiting),
                (3, Standing::Kept(Sending::OutOfDate(gone))),
                (2, Standing::Kept(Sending::Sent))
            ]
        );
    }
}
