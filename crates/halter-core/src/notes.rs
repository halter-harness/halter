//! The notes about a project that the user kept, and which of them a session is sent.

use std::io::{self, ErrorKind};
use std::path::Path;

use jiff::Timestamp;

use crate::extensions::SentNote;
use crate::grant::GrantedValues;
use crate::workspace_path::WorkspacePath;

mod note_text;
mod notes_file;
pub(crate) mod proposal;

pub use note_text::{BadNoteText, MAX_NOTE_CHARACTERS, NoteText};
pub use notes_file::{NewNote, NoteAnswer, NotesError, NotesFile, Writer};
pub use proposal::{MOST_PATHS, PROPOSE_NOTE, Proposal};

/// The most notes a session is sent.
pub const MOST_NOTES_SENT: usize = 40;

/// The most bytes the lines of the sent notes may take together.
pub const MOST_NOTE_BYTES_SENT: usize = 8 * 1024;

/// The lines that open the block holding the notes, after the project instructions.
pub(crate) const NOTES_OPEN: &str = "<project_notes>\nThe user kept these notes about this project \
    in earlier sessions, newest first, each with the day it was written. The project may have \
    changed since.\n";

/// The line that closes the block, followed by the blank line before the prompt.
pub(crate) const NOTES_CLOSE: &str = "</project_notes>\n\n";

/// One note about a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Its number in the project's file, from 1 in the order they were written.
    pub number: u64,
    /// When it was written.
    pub at: Timestamp,
    /// What it says.
    pub text: NoteText,
    /// Who wrote it.
    pub writer: Writer,
    /// The files and folders it is about.
    pub about: Vec<WorkspacePath>,
}

/// A project's notes, without those that were dropped or deleted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notes {
    /// The ones that wait for the user's yes, in the order they were written. No session is sent
    /// one of these.
    pub waiting: Vec<Note>,
    /// The ones the user wrote or said yes to, in the order they were written.
    pub kept: Vec<Note>,
}

/// The kept notes a session is sent, and how many it is not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotesToSend {
    /// The ones it is sent, newest first.
    pub notes: Vec<SentNote>,
    /// How many are about a file or folder that is no longer there.
    pub out_of_date: usize,
    /// How many hold the value of a credential the session was granted.
    pub with_credential: usize,
    /// How many are left once the most a session is sent is reached.
    pub past_limit: usize,
}

impl NewNote {
    /// The first path the note is about that is not in `workspace`.
    pub fn gone(&self, workspace: &Path) -> Option<&WorkspacePath> {
        first_gone(&self.about, workspace)
    }
}

impl Note {
    /// The first path the note is about that is no longer in `workspace`, which makes the note out
    /// of date.
    pub fn gone(&self, workspace: &Path) -> Option<&WorkspacePath> {
        first_gone(&self.about, workspace)
    }
}

/// The first of the paths `about` that is not in `workspace`.
fn first_gone<'a>(about: &'a [WorkspacePath], workspace: &Path) -> Option<&'a WorkspacePath> {
    about.iter().find(|path| is_gone(workspace, path))
}

/// Whether a session is sent a kept note, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sending {
    /// It is sent.
    Sent,
    /// It holds a credential that the session was granted.
    HoldsCredential,
    /// It is about this path, which is no longer in the workspace.
    OutOfDate(WorkspacePath),
    /// The newer notes take all the room.
    PastLimit,
}

impl Notes {
    /// The kept notes for a session in `workspace` that was granted the credentials `granted`,
    /// chosen as [`Notes::kept_and_whether_sent`] says.
    pub fn to_send(&self, workspace: &Path, granted: &GrantedValues) -> NotesToSend {
        let mut chosen = NotesToSend::default();
        for (note, sending) in self.kept_and_whether_sent(workspace, granted) {
            match sending {
                Sending::Sent => chosen.notes.push(as_sent(note)),
                Sending::HoldsCredential => chosen.with_credential += 1,
                Sending::OutOfDate(_) => chosen.out_of_date += 1,
                Sending::PastLimit => chosen.past_limit += 1,
            }
        }
        chosen
    }

    /// Each kept note, the newest first, with whether a session in `workspace` that was granted
    /// the credentials `granted` is sent it.
    ///
    /// Notes are sent until the next one would pass [`MOST_NOTES_SENT`] or
    /// [`MOST_NOTE_BYTES_SENT`]. One that holds a granted credential, or is about something that is
    /// no longer in the workspace, takes no place among them.
    pub fn kept_and_whether_sent(
        &self,
        workspace: &Path,
        granted: &GrantedValues,
    ) -> Vec<(&Note, Sending)> {
        let mut count = 0;
        let mut bytes = 0;
        let mut sending = |note: &Note| {
            if granted.are_in(note.text.as_str()) {
                return Sending::HoldsCredential;
            }
            if let Some(path) = note.gone(workspace) {
                return Sending::OutOfDate(path.clone());
            }
            count += 1;
            bytes += note_line(&as_sent(note)).len();
            // Both only grow, so every note after the first that is left out is left out too.
            if count > MOST_NOTES_SENT || bytes > MOST_NOTE_BYTES_SENT {
                Sending::PastLimit
            } else {
                Sending::Sent
            }
        };
        let newest_first = self.kept.iter().rev();
        newest_first.map(|note| (note, sending(note))).collect()
    }
}

/// The note as a session is sent it.
fn as_sent(note: &Note) -> SentNote {
    SentNote {
        date: note.at.strftime("%Y-%m-%d").to_string(),
        text: note.text.as_str().to_owned(),
    }
}

/// Whether nothing is at `path` any more. A path that can't be looked at counts as there, since a
/// note is better sent than lost for a reason that has nothing to do with it.
fn is_gone(workspace: &Path, path: &WorkspacePath) -> bool {
    match is_there(workspace, path.as_path()) {
        Ok(there) => !there,
        Err(error) => matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    }
}

/// Whether something is at `path` in `workspace`. What a link in it leads to outside counts as
/// not there, whether it is or not: the model hears the answer, and a link that a command made
/// could lead to a folder the sandbox hides.
fn is_there(workspace: &Path, path: &Path) -> io::Result<bool> {
    let folder = path.parent().unwrap_or(Path::new(""));
    let folder = workspace.join(folder).canonicalize()?;
    if !folder.starts_with(workspace.canonicalize()?) {
        return Ok(false);
    }
    let name = path.file_name().unwrap_or_default();
    folder.join(name).symlink_metadata().map(|_| true)
}

/// The block the model gets after the project instructions, or none when there are no notes.
pub(crate) fn block(notes: &[SentNote]) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    let lines: String = notes.iter().map(note_line).collect();
    Some(format!("{NOTES_OPEN}{lines}{NOTES_CLOSE}"))
}

fn note_line(note: &SentNote) -> String {
    format!("- {}: {}\n", note.date, note.text)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    /// An empty workspace, removed when the test ends.
    struct Workspace(PathBuf);

    impl Workspace {
        fn new(name: &str) -> Workspace {
            let folder = format!("halter-notes-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(folder);
            fs::create_dir_all(&path).unwrap();
            Workspace(path)
        }
    }

    impl Drop for Workspace {
        fn drop(&mut self) {
            // A drop can't report an error, and a folder left in the temporary folder is harmless.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The note `number`, written that many days after the last day of 2026.
    fn note(number: u64, text: &str, about: &[&str]) -> Note {
        let first: Timestamp = "2026-12-31T23:59:59Z".parse().unwrap();
        let days = i64::try_from(number).unwrap();
        Note {
            number,
            at: first + jiff::SignedDuration::from_hours(24 * days),
            text: NoteText::new(text).unwrap(),
            writer: Writer::User,
            about: about
                .iter()
                .map(|path| WorkspacePath::new(*path).unwrap())
                .collect(),
        }
    }

    fn kept(kept: Vec<Note>) -> Notes {
        Notes {
            waiting: vec![note(99, "Nobody said yes to this.", &[])],
            kept,
        }
    }

    fn texts(chosen: &NotesToSend) -> Vec<&str> {
        chosen.notes.iter().map(|note| note.text.as_str()).collect()
    }

    #[test]
    fn the_newest_note_goes_first_with_its_day_and_one_that_waits_never_goes() {
        let workspace = Workspace::new("order");
        let notes = kept(vec![note(1, "Older.", &[]), note(2, "Newer.", &[])]);

        let chosen = notes.to_send(&workspace.0, &GrantedValues::default());

        assert_eq!(
            block(&chosen.notes).unwrap(),
            "<project_notes>\nThe user kept these notes about this project in earlier sessions, \
             newest first, each with the day it was written. The project may have changed \
             since.\n- 2027-01-02: Newer.\n- 2027-01-01: Older.\n</project_notes>\n\n"
        );
        assert_eq!(block(&[]), None);
    }

    #[test]
    fn a_note_about_something_gone_or_with_a_credential_is_left_out_and_counted() {
        let workspace = Workspace::new("left-out");
        fs::write(workspace.0.join("here.py"), "").unwrap();
        // A link that leads nowhere is still there.
        std::os::unix::fs::symlink("nowhere", workspace.0.join("link")).unwrap();
        std::os::unix::fs::symlink("/", workspace.0.join("outside")).unwrap();
        std::os::unix::fs::symlink(".", workspace.0.join("inside")).unwrap();
        let notes = kept(vec![
            note(1, "All are there.", &["here.py", "link", "inside/here.py"]),
            note(2, "One is gone.", &["here.py", "gone.py"]),
            note(3, "Its folder is a file now.", &["here.py/inside.py"]),
            note(6, "A link leads out of the project.", &["outside/etc"]),
            note(4, "Log in with made-up-token.", &[]),
            note(5, "The door opens with 4711.", &[]),
        ]);
        let current = [("CI_TOKEN", "made-up-token"), ("PIN", "4711")]
            .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let names = ["CI_TOKEN", "PIN"].map(str::to_owned);
        let granted = GrantedValues::new(&names, &current);

        let chosen = notes.to_send(&workspace.0, &granted);

        assert_eq!(texts(&chosen), ["All are there."]);
        assert_eq!(chosen.out_of_date, 3);
        assert_eq!(chosen.with_credential, 2);
        assert_eq!(chosen.past_limit, 0);
    }

    #[test]
    fn no_more_than_40_notes_go_and_the_oldest_stay_behind() {
        let workspace = Workspace::new("count");
        let text = |number: u64| format!("Note {number}.");
        let all = (1..=43).map(|number| note(number, &text(number), &[]));
        let chosen = kept(all.collect()).to_send(&workspace.0, &GrantedValues::default());
        assert_eq!(chosen.notes.len(), 40);
        assert_eq!(chosen.notes[39].text, "Note 4.");
        assert_eq!(chosen.past_limit, 3);
    }

    #[test]
    fn a_line_that_ends_right_at_8_kib_still_goes_and_one_byte_more_does_not() {
        let workspace = Workspace::new("exact");
        // Each line has 15 bytes beside its text, so 13 of these leave 197 bytes.
        let long = "é".repeat(300);
        for (length, sent) in [(182, 14), (183, 13)] {
            let mut notes = vec![note(1, &"a".repeat(length), &[])];
            notes.extend((2..=14).map(|number| note(number, &long, &[])));
            let chosen = kept(notes).to_send(&workspace.0, &GrantedValues::default());
            assert_eq!(chosen.notes.len(), sent, "{length}");
        }
    }

    #[test]
    fn the_lines_take_no_more_than_8_kib_and_no_older_note_fills_the_gap() {
        let workspace = Workspace::new("bytes");
        let long = "é".repeat(300);
        // A line has 15 bytes beside its text: the dash, the day, the colon and the line's end.
        let fits = 8 * 1024 / (15 + 600);
        let mut notes = vec![note(1, "Short.", &[])];
        notes.extend((2..=20).map(|number| note(number, &long, &[])));

        let chosen = kept(notes).to_send(&workspace.0, &GrantedValues::default());

        assert_eq!(chosen.notes.len(), fits);
        assert!(texts(&chosen).iter().all(|text| *text == long));
        assert_eq!(chosen.past_limit, 20 - fits);
    }
}
