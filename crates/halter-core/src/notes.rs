//! The notes about a project that the user kept, and which of them a session is sent.

use std::io::ErrorKind;
use std::path::Path;

use jiff::Timestamp;

use crate::extensions::SentNote;
use crate::grant::GrantedValues;
use crate::workspace_path::WorkspacePath;

mod note_text;
mod notes_file;

pub use note_text::{BadNoteText, MAX_NOTE_CHARACTERS, NoteText};
pub use notes_file::{NewNote, NoteAnswer, NotesError, NotesFile, Writer};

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

impl Note {
    /// The first path the note is about that is no longer in `workspace`, which makes the note out
    /// of date.
    pub fn gone(&self, workspace: &Path) -> Option<&WorkspacePath> {
        self.about.iter().find(|path| is_gone(workspace, path))
    }
}

impl Notes {
    /// The kept notes for a session in `workspace` that was granted the credentials `granted`.
    ///
    /// The newest go first, until the next one would pass [`MOST_NOTES_SENT`] or
    /// [`MOST_NOTE_BYTES_SENT`]. One that holds a granted credential, or is about something that is
    /// no longer in the workspace, takes no place among them.
    pub fn to_send(&self, workspace: &Path, granted: &GrantedValues) -> NotesToSend {
        let mut chosen = NotesToSend::default();
        let mut bytes = 0;
        for note in self.kept.iter().rev() {
            let text = note.text.as_str();
            if granted.are_in(text) {
                chosen.with_credential += 1;
            } else if note.gone(workspace).is_some() {
                chosen.out_of_date += 1;
            } else if chosen.past_limit > 0 {
                chosen.past_limit += 1;
            } else {
                let sent = SentNote {
                    date: note.at.strftime("%Y-%m-%d").to_string(),
                    text: text.to_owned(),
                };
                bytes += note_line(&sent).len();
                if chosen.notes.len() == MOST_NOTES_SENT || bytes > MOST_NOTE_BYTES_SENT {
                    chosen.past_limit = 1;
                } else {
                    chosen.notes.push(sent);
                }
            }
        }
        chosen
    }
}

/// Whether nothing is at `path` any more. A path that can't be looked at counts as there, since a
/// note is better sent than lost for a reason that has nothing to do with it.
fn is_gone(workspace: &Path, path: &WorkspacePath) -> bool {
    match workspace.join(path.as_path()).symlink_metadata() {
        Ok(_) => false,
        Err(error) => matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    }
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
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::grant::{Grants, mask_for};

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
        let notes = kept(vec![
            note(1, "Both are there.", &["here.py", "link"]),
            note(2, "One is gone.", &["here.py", "gone.py"]),
            note(3, "Its folder is a file now.", &["here.py/inside.py"]),
            note(4, "Log in with made-up-token.", &[]),
            note(5, "The door opens with 4711.", &[]),
        ]);
        let current = [("CI_TOKEN", "made-up-token"), ("PIN", "4711")]
            .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let names = ["CI_TOKEN", "PIN"].map(str::to_owned);
        let mask = mask_for(&names, &current);
        let grants = Grants::new(&names, current, &BTreeMap::new(), &[], &[]).unwrap();
        let granted = GrantedValues::new(grants, mask);

        let chosen = notes.to_send(&workspace.0, &granted);

        assert_eq!(texts(&chosen), ["Both are there."]);
        assert_eq!(chosen.out_of_date, 2);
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
