//! Naming files in the message being written: the list behind an `@`, reading what is named, and
//! holding a message back until its files are read.

use halter_core::attached_files::own_words;
use halter_core::message_file::{MessageFile, MessageFileKind};
use halter_core::picked_file::{NotPicked, PickedFile};
use halter_core::picture::SavedPicture;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui_textarea::{CursorMove, DataCursor};

use super::{Action, State};
use crate::ui::file_list::{ListedFile, best, outer_folder};
use crate::ui::named_files::{Answer, NamedFile, NamedFiles};
use crate::ui::slash_command;

/// The files for the list behind an `@`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Listed {
    /// The folder they are in as it is typed, or none for the whole project.
    folder: Option<String>,
    /// The files, or none while they are being found.
    files: Option<Vec<ListedFile>>,
}

/// A file that came with a message, as the conversation shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SentFile {
    /// Its name in the message.
    pub(crate) name: String,
    /// What the model got of it.
    pub(crate) sent: String,
    /// The picture that it got, if it got one.
    pub(crate) picture: Option<SavedPicture>,
}

/// What the conversation shows of the files that came with a message.
pub(super) fn sent_files(attached: &[MessageFile]) -> Vec<SentFile> {
    let sent = |file: &MessageFile| match &file.kind {
        MessageFileKind::Picture {
            picture: Some(picture),
        } => format!("sent at {}", picture.size),
        MessageFileKind::Picture { picture: None } => "only its path".to_owned(),
        MessageFileKind::Pdf { pages: 1, .. } => "1 page".to_owned(),
        MessageFileKind::Pdf { pages, .. } => format!("{pages} pages"),
    };
    attached
        .iter()
        .map(|file| SentFile {
            name: file.path.clone(),
            sent: sent(file),
            picture: match &file.kind {
                MessageFileKind::Picture { picture } => picture.clone(),
                MessageFileKind::Pdf { .. } => None,
            },
        })
        .collect()
}

/// Whether the message that was sent as `sent` is the one recorded as `recorded`, which holds what
/// was said of the files `attached` to it too.
pub(super) fn is_the_same_message(sent: &str, recorded: &str, attached: &[MessageFile]) -> bool {
    sent == recorded || (!attached.is_empty() && own_words(sent) == own_words(recorded))
}

impl State {
    /// What reading and listing files needs next, or the message that waited for its files.
    pub(super) fn due_for_files(&mut self) -> Option<Action> {
        if self.cut_off.is_some() {
            return None;
        }
        let text = self.text();
        if self.may_name_files(&text) {
            let writing_at = (!self.send_held).then(|| self.cursor_byte());
            while let Some(name) = self.named.next_to_read(&text, writing_at) {
                let Some(picture) = self.picture_from_clipboard(&name) else {
                    return Some(Action::ReadFile(name));
                };
                self.named.answered(&name, picture);
            }
            let is_complete =
                self.waits_for_an_arrival().is_none() && self.named.unread_in(&text).is_none();
            if self.send_held && is_complete {
                self.send_held = false;
                self.note = None;
                return if slash_command::is_command(&text) {
                    self.run_typed(&text, &[])
                } else {
                    self.send()
                };
            }
        }
        self.list_due()
    }

    /// Asks for the files of the list when it opens, and when what is typed leads to another folder.
    fn list_due(&mut self) -> Option<Action> {
        let Some((_, typed)) = self.typed_name() else {
            // Found again the next time, since the files can change.
            self.listed = None;
            return None;
        };
        let folder = outer_folder(&typed).map(str::to_owned);
        if self
            .listed
            .as_ref()
            .is_some_and(|listed| listed.folder == folder)
        {
            return None;
        }
        self.listed = Some(Listed {
            folder: folder.clone(),
            files: None,
        });
        Some(Action::ListFiles(folder))
    }

    /// Takes in what came of reading what is typed as `name`.
    pub(crate) fn file_read(&mut self, name: &str, answer: Answer) {
        let answer = match answer {
            // The user picked a file, so they are told that it doesn't go with the message.
            Answer::NoFile if self.named.is_picked(name) => Answer::File(Box::new(NamedFile {
                name: name.to_owned(),
                leads_to: None,
                read: Err(NotPicked::NotRead(
                    "there is no file with this name any more".to_owned(),
                )),
            })),
            answer => answer,
        };
        self.named.answered(name, answer);
    }

    /// Takes in the files of the project, or of the `folder` that was asked for.
    pub(crate) fn files_listed(&mut self, folder: Option<&str>, files: Vec<ListedFile>) {
        if let Some(listed) = &mut self.listed
            && listed.folder.as_deref() == folder
        {
            listed.files = Some(files);
        }
    }

    /// The rows of the list behind an `@` and which one is chosen, or none when it is closed. It has
    /// no rows while the files are found, and when none fits.
    pub(crate) fn file_list(&self) -> Option<(Vec<&ListedFile>, usize)> {
        let (_, typed) = self.typed_name()?;
        let rows = self
            .found_for(&typed)
            .map_or_else(Vec::new, |files| best(files, &typed));
        let chosen = self.chosen.min(rows.len().saturating_sub(1));
        Some((rows, chosen))
    }

    /// Whether a list with a row or more is open above the writing area.
    pub(crate) fn has_a_list(&self) -> bool {
        let files = self.file_list().is_some_and(|(rows, _)| !rows.is_empty());
        files || !self.command_list().0.is_empty()
    }

    /// The files among which `typed` can be, or none while they are being found.
    fn found_for(&self, typed: &str) -> Option<&[ListedFile]> {
        let listed = self.listed.as_ref()?;
        if listed.folder.as_deref() != outer_folder(typed) {
            return None;
        }
        listed.files.as_deref()
    }

    /// Whether the list is open and its files are not found yet.
    fn is_listing(&self) -> bool {
        self.typed_name()
            .is_some_and(|(_, typed)| self.found_for(&typed).is_none())
    }

    /// Takes a key while the list is open, and says whether it was one of the list's.
    pub(super) fn key_in_file_list(&mut self, key: KeyEvent) -> bool {
        if !key.modifiers.is_empty() {
            return false;
        }
        let Some((rows, chosen)) = self.file_list() else {
            return false;
        };
        let (last, picked) = (
            rows.len().saturating_sub(1),
            rows.get(chosen).map(|&file| file.clone()),
        );
        match (key.code, picked) {
            (KeyCode::Esc, _) => self.list_closed = self.naming_at.take(),
            (KeyCode::Up, Some(_)) => self.chosen = chosen.saturating_sub(1),
            (KeyCode::Down, Some(_)) => self.chosen = (chosen + 1).min(last),
            (KeyCode::Enter | KeyCode::Tab, Some(file)) => self.put_name(file),
            // Sent now, the message would hold half a name.
            (KeyCode::Enter | KeyCode::Tab, None) if self.is_listing() => {
                self.note = Some(
                    "Halter is still looking for files. Press it again in a moment.".to_owned(),
                );
            }
            _ => return false,
        }
        true
    }

    /// Takes in that a key changed the text. The list of the name that it changed then opens, unless
    /// the user closed that.
    pub(super) fn name_typed(&mut self) {
        let text = self.text();
        self.list_closed = self
            .list_closed
            .filter(|at| text.as_bytes().get(*at) == Some(&b'@'));
        self.naming_at = self
            .named
            .typed_at(&text, self.cursor_byte())
            .map(|(at, _)| at)
            .filter(|at| self.list_closed != Some(*at));
    }

    /// Puts the name of `file` in place of the word that is typed of it. A folder's leads on to its
    /// files.
    fn put_name(&mut self, file: ListedFile) {
        let Some((_, typed)) = self.typed_name() else {
            return;
        };
        for _ in typed.chars() {
            self.writing.delete_char();
        }
        while self.is_inside_a_word() {
            self.writing.delete_next_char();
        }
        self.writing.insert_str(&file.name);
        self.recall = None;
        self.chosen = 0;
        if file.size.is_some() {
            let text = self.text();
            if text[self.cursor_byte()..].starts_with(' ') {
                self.writing.move_cursor(CursorMove::Forward);
            } else {
                self.writing.insert_char(' ');
            }
            // The user means the file that is listed, and no picture of the same name.
            self.from_clipboard.remove(&file.name);
            self.picked_names.insert(file.name.clone());
            self.named.pick(file.name);
        } else {
            self.named.pick_folder(file.name);
        }
    }

    /// Whether the word at the cursor goes on after it.
    fn is_inside_a_word(&self) -> bool {
        let text = self.text();
        let after = text[self.cursor_byte()..].chars().next();
        after.is_some_and(|after| !after.is_whitespace())
    }

    /// What is typed of the name that the cursor is in, and the byte of the text where its `@` is.
    /// None when no list belongs there: the last key changed no name, the name is known already, or
    /// the user closed the list.
    fn typed_name(&self) -> Option<(usize, String)> {
        let text = self.text();
        if !self.may_name_files(&text) || self.question.is_some() || self.cut_off.is_some() {
            return None;
        }
        let (at, typed) = self.named.typed_at(&text, self.cursor_byte())?;
        let is_open = self.naming_at == Some(at) && !self.named.is_known(typed);
        is_open.then(|| (at, typed.to_owned()))
    }

    /// Whether `text` is a command, and not the path of a file that was dropped a moment ago.
    pub(super) fn is_typed_command(&self, text: &str) -> bool {
        slash_command::is_command(text) && !self.starts_with_a_drop(text)
    }

    /// Whether a name in `text` brings a file. One in a command of Halter's own does not.
    pub(super) fn may_name_files(&self, text: &str) -> bool {
        !self.is_typed_command(text) || slash_command::calls_a_skill(text, &self.skills)
    }

    /// Where the cursor is, as a byte of the text.
    pub(super) fn cursor_byte(&self) -> usize {
        let DataCursor(row, column) = self.writing.cursor();
        let lines = self.writing.lines();
        let above: usize = lines[..row].iter().map(|line| line.len() + 1).sum();
        let before: usize = lines[row].chars().take(column).map(char::len_utf8).sum();
        above + before
    }

    /// Whether the message `text` has to wait for a file that is not read yet. It is then sent once
    /// they all are, unless a key comes before that.
    pub(super) fn waits_for_files(&mut self, text: &str) -> bool {
        let why = if let Some(why) = self.waits_for_an_arrival() {
            why.to_owned()
        } else if let Some(name) = self.named.unread_in(text) {
            format!("Halter sends this once it has read {name}. Press esc to leave that out.")
        } else {
            return false;
        };
        self.send_held = true;
        self.note = Some(why);
        true
    }

    /// Esc while a message waits for a file: the one that the note named stays out of it, and it
    /// stays written.
    pub(super) fn leave_out_awaited(&mut self) {
        let said = self.leave_out_an_arrival().map_or_else(
            || {
                let text = self.text();
                self.named
                    .leave_out_unread(&text)
                    .map(|name| format!("Only the path of {name} goes with your message now."))
            },
            |said| Some(said.to_owned()),
        );
        self.note = said;
    }

    /// The files that go with the message `text`, in its order.
    pub(super) fn files_for(&self, text: &str) -> Vec<PickedFile> {
        let files = self.named.files(text).into_iter();
        files.filter_map(|file| file.read.clone().ok()).collect()
    }

    /// The files that the message being written names, with what was read of each.
    pub(crate) fn named_files(&self) -> Vec<&NamedFile> {
        let text = self.text();
        if !self.may_name_files(&text) || self.question.is_some() || self.cut_off.is_some() {
            return Vec::new();
        }
        self.named.files(&text)
    }

    /// Has the files that the text now names read again, as when an earlier message comes back.
    pub(super) fn read_files_again(&mut self) {
        self.named = NamedFiles::picked(self.picked_names.iter().cloned());
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use halter_core::file_reader::request::{FileKind, PictureFormat, PixelSize, WrittenPicture};
    use ratatui::crossterm::event::{KeyEventKind, KeyEventState, KeyModifiers};
    use serde_json::{Value, json};

    use super::*;
    use crate::skill_commands::SkillCommand;
    use crate::ui::sample::{line, prompt_ended, prompt_started, session_started, turn_started};
    use crate::ui::state::{Item, Waiting};

    fn press(state: &mut State, code: KeyCode) -> Option<Action> {
        state.take_key(KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        })
    }

    fn typed(state: &mut State, text: &str) {
        for character in text.chars() {
            press(state, KeyCode::Char(character));
        }
    }

    fn opened() -> State {
        let mut state = State::new();
        state.take_event(session_started());
        state
    }

    fn listed(names: &[(&str, Option<u64>)]) -> Vec<ListedFile> {
        names
            .iter()
            .map(|(name, size)| ListedFile::new((*name).to_owned(), *size))
            .collect()
    }

    fn picture(name: &str) -> PickedFile {
        let size = PixelSize {
            width: 1385,
            height: 866,
        };
        let picture = WrittenPicture {
            format: PictureFormat::Png,
            size,
            original: size,
            is_flawed: false,
        };
        PickedFile::picture(name, &Path::new("/work").join(name), picture, vec![1, 2])
    }

    fn read_as(file: PickedFile) -> Answer {
        Answer::File(Box::new(NamedFile {
            name: file.name().to_owned(),
            leads_to: None,
            read: Ok(file),
        }))
    }

    /// A state whose list of the project's files is open.
    fn with_the_list() -> State {
        let mut state = opened();
        typed(&mut state, "see @");
        assert_eq!(state.due(), Some(Action::ListFiles(None)));
        let files = [("src/main.rs", Some(12)), ("shots/bar.png", Some(900))];
        state.files_listed(None, listed(&files));
        state
    }

    fn rows(state: &State) -> Option<(Vec<&str>, usize)> {
        let (rows, chosen) = state.file_list()?;
        Some((rows.into_iter().map(|file| &*file.name).collect(), chosen))
    }

    #[test]
    fn an_at_sign_opens_a_list_that_narrows_as_a_name_is_typed() {
        let mut state = with_the_list();
        assert_eq!(
            rows(&state),
            Some((vec!["src/main.rs", "shots/bar.png"], 0))
        );

        typed(&mut state, "bar");

        assert_eq!(state.due(), None);
        assert_eq!(rows(&state), Some((vec!["shots/bar.png"], 0)));
        typed(&mut state, "xx");
        assert_eq!(rows(&state), Some((vec![], 0)));
    }

    #[test]
    fn enter_puts_the_chosen_name_in_the_message_and_has_it_read() {
        for pick in [KeyCode::Enter, KeyCode::Tab] {
            let mut state = with_the_list();

            press(&mut state, KeyCode::Down);
            press(&mut state, KeyCode::Down);
            assert_eq!(rows(&state).map(|(_, chosen)| chosen), Some(1));
            assert_eq!(press(&mut state, pick), None);

            assert_eq!(state.text(), "see @shots/bar.png ");
            assert_eq!(rows(&state), None);
            let read = Action::ReadFile("shots/bar.png".to_owned());
            assert_eq!(state.due(), Some(read));
        }
    }

    #[test]
    fn up_goes_back_to_the_first_file_and_stays_there() {
        let mut state = with_the_list();

        press(&mut state, KeyCode::Down);
        press(&mut state, KeyCode::Up);
        press(&mut state, KeyCode::Up);

        assert_eq!(rows(&state).map(|(_, chosen)| chosen), Some(0));
    }

    #[test]
    fn a_picked_folder_leads_on_to_its_files() {
        let mut state = opened();
        typed(&mut state, "@~/Down");
        assert_eq!(state.due(), Some(Action::ListFiles(Some("~/".to_owned()))));
        state.files_listed(Some("~/"), listed(&[("~/Downloads/", None)]));

        press(&mut state, KeyCode::Enter);

        assert_eq!(state.text(), "@~/Downloads/");
        let folder = Some("~/Downloads/".to_owned());
        assert_eq!(state.due(), Some(Action::ListFiles(folder)));
        // What was found for another folder in the meantime is not for this list.
        state.files_listed(None, listed(&[("src/main.rs", Some(12))]));
        assert_eq!(rows(&state), Some((vec![], 0)));
    }

    #[test]
    fn a_file_in_a_picked_folder_with_a_space_in_its_name_is_found_and_read() {
        let mut state = opened();
        typed(&mut state, "@~/My");
        state.due();
        state.files_listed(Some("~/"), listed(&[("~/My Files/", None)]));
        press(&mut state, KeyCode::Enter);
        let folder = "~/My Files/".to_owned();
        assert_eq!(state.due(), Some(Action::ListFiles(Some(folder))));
        let files = [
            ("~/My Files/a scan.pdf", Some(3)),
            ("~/My Files/b.pdf", Some(3)),
        ];
        state.files_listed(Some("~/My Files/"), listed(&files));

        typed(&mut state, "sc");
        press(&mut state, KeyCode::Enter);

        assert_eq!(state.text(), "@~/My Files/a scan.pdf ");
        let read = Action::ReadFile("~/My Files/a scan.pdf".to_owned());
        assert_eq!(state.due(), Some(read));
    }

    #[test]
    fn a_picked_name_takes_the_place_of_the_whole_word() {
        let mut state = opened();
        typed(&mut state, "see @shots now");
        for _ in 0.." now".len() + 2 {
            press(&mut state, KeyCode::Left);
        }
        assert_eq!(state.file_list(), None, "a move opens no list");
        typed(&mut state, "r");
        state.due();
        state.files_listed(None, listed(&[("a/shore.png", Some(3))]));

        press(&mut state, KeyCode::Enter);

        assert_eq!(state.text(), "see @a/shore.png now");
    }

    #[test]
    fn an_earlier_message_that_ends_in_a_name_opens_no_list() {
        let mut state = opened();
        state.sent = vec!["first".to_owned(), "ask @sam".to_owned()];

        press(&mut state, KeyCode::Up);
        assert_eq!(state.text(), "ask @sam");
        assert_eq!(state.due(), None);
        assert_eq!(state.file_list(), None);

        press(&mut state, KeyCode::Up);
        assert_eq!(state.text(), "first");
    }

    #[test]
    fn a_paste_calls_off_a_held_message_and_what_was_said_of_it() {
        let mut state = opened();
        typed(&mut state, "see @a.png");
        press(&mut state, KeyCode::Esc);
        press(&mut state, KeyCode::Enter);
        assert!(state.note.is_some());

        state.take_paste(" and more");

        assert_eq!(state.note, None);
        assert!(!state.send_held);
    }

    #[test]
    fn enter_waits_while_the_files_are_being_found() {
        let mut state = opened();
        typed(&mut state, "see @b");
        state.due();

        assert_eq!(press(&mut state, KeyCode::Enter), None);

        assert_eq!(state.text(), "see @b");
        assert!(!state.send_held);
        let note = state.note.unwrap_or_default();
        assert!(note.starts_with("Halter is still looking for files."));
    }

    #[test]
    fn esc_closes_the_list_for_this_name_alone() {
        let mut state = with_the_list();

        press(&mut state, KeyCode::Esc);

        assert_eq!(rows(&state), None);
        typed(&mut state, "ba");
        assert_eq!(rows(&state), None);
        typed(&mut state, " @");
        assert_eq!(state.due(), Some(Action::ReadFile("ba".to_owned())));
        assert!(rows(&state).is_some());
    }

    #[test]
    fn a_name_deleted_after_esc_opens_a_list_again() {
        let mut state = with_the_list();
        press(&mut state, KeyCode::Esc);

        press(&mut state, KeyCode::Backspace);
        typed(&mut state, "@");

        assert!(rows(&state).is_some());
    }

    #[test]
    fn a_command_of_halters_own_names_no_file_and_a_skills_does() {
        let mut state = opened();
        typed(&mut state, "/model @a");
        assert_eq!(state.due(), None);

        let mut state = opened();
        state.skills = vec![SkillCommand::new("pdf", "Reads a PDF.", "Any.")];
        typed(&mut state, "/pdf @a");
        assert_eq!(state.due(), Some(Action::ListFiles(None)));
    }

    #[test]
    fn a_message_goes_with_the_files_it_names() {
        let mut state = opened();
        typed(&mut state, "compare @a.png with @notes.txt ");
        let read = Action::ReadFile("a.png".to_owned());
        assert_eq!(state.due(), Some(read));
        state.file_read("a.png", read_as(picture("a.png")));
        let read = Action::ReadFile("notes.txt".to_owned());
        assert_eq!(state.due(), Some(read));
        let text = NamedFile {
            name: "notes.txt".to_owned(),
            leads_to: None,
            read: Err(NotPicked::AnotherKind(FileKind::Text)),
        };
        state.file_read("notes.txt", Answer::File(Box::new(text)));

        let named: Vec<&str> = state.named_files().iter().map(|file| &*file.name).collect();
        assert_eq!(named, ["a.png", "notes.txt"]);
        let sent = press(&mut state, KeyCode::Enter);

        let words = "compare @a.png with @notes.txt ".to_owned();
        assert_eq!(
            sent,
            Some(Action::SendWithFiles(
                words,
                vec![picture("a.png")],
                Vec::new()
            ))
        );
        assert_eq!(state.text(), "");
        assert_eq!(state.named_files(), Vec::<&NamedFile>::new());
    }

    #[test]
    fn a_message_waits_for_a_file_and_then_goes_by_itself() {
        let mut state = opened();
        typed(&mut state, "see @a.png");
        press(&mut state, KeyCode::Esc);

        assert_eq!(press(&mut state, KeyCode::Enter), None);

        assert_eq!(state.text(), "see @a.png");
        let note = state.note.clone().unwrap_or_default();
        assert_eq!(
            note,
            "Halter sends this once it has read a.png. Press esc to leave that out."
        );
        assert_eq!(state.due(), Some(Action::ReadFile("a.png".to_owned())));
        assert_eq!(state.due(), None);
        state.file_read("a.png", read_as(picture("a.png")));
        let words = "see @a.png".to_owned();
        assert_eq!(
            state.due(),
            Some(Action::SendWithFiles(
                words,
                vec![picture("a.png")],
                Vec::new()
            ))
        );
        assert_eq!(state.note, None);
        assert_eq!(state.due(), None);
    }

    #[test]
    fn esc_leaves_out_the_file_that_a_message_waits_for() {
        let mut state = opened();
        typed(&mut state, "see @a.png");
        press(&mut state, KeyCode::Esc);
        press(&mut state, KeyCode::Enter);
        state.due();

        assert_eq!(press(&mut state, KeyCode::Esc), None);

        assert_eq!(state.text(), "see @a.png");
        state.file_read("a.png", read_as(picture("a.png")));
        assert_eq!(state.due(), None);
        let sent = press(&mut state, KeyCode::Enter);
        assert_eq!(sent, Some(Action::Send("see @a.png".to_owned())));
    }

    #[test]
    fn another_key_stops_a_held_message_from_going_by_itself() {
        let mut state = opened();
        typed(&mut state, "see @a.png");
        press(&mut state, KeyCode::Esc);
        press(&mut state, KeyCode::Enter);
        state.due();

        typed(&mut state, " and");
        state.file_read("a.png", read_as(picture("a.png")));

        assert_eq!(state.due(), None);
        assert_eq!(state.text(), "see @a.png and");
    }

    #[test]
    fn a_word_that_names_no_file_goes_as_it_is() {
        let mut state = opened();
        typed(&mut state, "ask @sam ");
        assert_eq!(state.due(), Some(Action::ReadFile("sam".to_owned())));
        state.file_read("sam", Answer::NoFile);

        assert_eq!(state.named_files(), Vec::<&NamedFile>::new());
        let sent = press(&mut state, KeyCode::Enter);
        assert_eq!(sent, Some(Action::Send("ask @sam ".to_owned())));
    }

    /// What the record says of a message that brought a picture and a PDF.
    fn attached() -> Value {
        json!([
            {
                "path": "a.png", "bytes": 900, "sha256": "0".repeat(64),
                "kind": "picture",
                "picture": {
                    "file": "pictures/1.png", "sha256": "0".repeat(64), "bytes": 900,
                    "format": "png", "size": {"width": 1385, "height": 866},
                    "source_sha256": "0".repeat(64)
                }
            },
            {
                "path": "b c.pdf", "bytes": 900, "sha256": "0".repeat(64),
                "kind": "pdf", "pages": 3, "text_file": "files/b.txt"
            }
        ])
    }

    const RECORDED: &str =
        "see @a.png and @b c.pdf\n\n<attached_files>\n[1] \"a.png\"\n</attached_files>";

    fn shown_files() -> Vec<SentFile> {
        [("a.png", "sent at 1385x866"), ("b c.pdf", "3 pages")]
            .into_iter()
            .map(|(name, sent)| SentFile {
                name: name.to_owned(),
                sent: sent.to_owned(),
                picture: (name == "a.png").then(|| {
                    let picture = attached()[0]["picture"].clone();
                    serde_json::from_value(picture).expect("a picture as the record has it")
                }),
            })
            .collect()
    }

    #[test]
    fn the_conversation_shows_the_users_words_and_the_files_that_came_with_them() {
        let mut state = opened();
        let prompt = json!({"prompt": 1, "text": RECORDED, "attached": attached()});

        state.take_event(line(1, "00:00.000", "prompt_started", prompt));

        assert_eq!(
            state.items.last(),
            Some(&Item::Prompt {
                text: "see @a.png and @b c.pdf".to_owned(),
                files: shown_files(),
            })
        );
    }

    #[test]
    fn a_waiting_message_is_known_again_with_what_was_said_of_its_files() {
        let mut state = opened();
        state.take_event(prompt_started(1, "00:00.000", "fix the test"));
        state.take_event(turn_started(2, "00:00.010"));
        state.waiting = vec![Waiting {
            text: "see @a.png and @b c.pdf".to_owned(),
            files: Vec::new(),
            recorded: false,
        }];
        let message = json!({"prompt": 1, "text": RECORDED, "attached": attached()});

        state.take_event(line(3, "00:01.000", "user_message", message));

        assert_eq!(
            state.waiting,
            [Waiting {
                text: "see @a.png and @b c.pdf".to_owned(),
                files: shown_files(),
                recorded: true,
            }]
        );
    }

    #[test]
    fn an_earlier_message_that_comes_back_has_its_files_read_again() {
        let mut state = opened();
        let prompt = json!({"prompt": 1, "text": RECORDED, "attached": attached()});
        state.take_event(line(1, "00:00.000", "prompt_started", prompt));
        state.take_event(turn_started(2, "00:00.010"));
        state.take_event(prompt_ended(3, "00:02.000"));
        state.sent.push(super::super::words_that_come_back(
            "see @a.png and @b c.pdf",
            &[],
        ));
        state
            .picked_names
            .extend(["a.png", "b c.pdf"].map(str::to_owned));

        press(&mut state, KeyCode::Up);

        assert_eq!(state.text(), "see @a.png and @b c.pdf");
        assert_eq!(state.due(), Some(Action::ReadFile("a.png".to_owned())));
        state.file_read("a.png", Answer::NoFile);
        assert_eq!(state.due(), Some(Action::ReadFile("b c.pdf".to_owned())));
    }

    #[test]
    fn a_message_with_other_words_or_no_files_is_not_taken_for_another() {
        let attached: Vec<MessageFile> = serde_json::from_value(attached()).unwrap();

        assert!(is_the_same_message(
            "see @a.png and @b c.pdf",
            RECORDED,
            &attached
        ));
        assert!(!is_the_same_message("see @a.png", RECORDED, &attached));
        assert!(!is_the_same_message(
            "see @a.png and @b c.pdf",
            RECORDED,
            &[]
        ));
    }

    #[test]
    fn enter_on_a_name_that_no_file_has_is_not_said_to_be_too_early() {
        let mut state = with_the_list();
        typed(&mut state, "nobody");
        assert_eq!(rows(&state), Some((vec![], 0)));

        press(&mut state, KeyCode::Enter);

        assert_eq!(state.due(), Some(Action::ReadFile("nobody".to_owned())));
        state.file_read("nobody", Answer::NoFile);
        assert_eq!(state.due(), Some(Action::Send("see @nobody".to_owned())));
    }

    #[test]
    fn a_name_is_picked_on_a_later_line_of_the_message() {
        let mut state = opened();
        state.take_paste("one\ntwo\n");
        typed(&mut state, "@");
        state.due();
        state.files_listed(None, listed(&[("a.png", Some(9))]));

        press(&mut state, KeyCode::Enter);

        assert_eq!(state.text(), "one\ntwo\n@a.png ");
    }

    #[test]
    fn a_command_of_halters_own_goes_without_files_that_were_read() {
        let mut state = opened();
        typed(&mut state, "@a.png ");
        state.due();
        state.file_read("a.png", read_as(picture("a.png")));
        assert_eq!(state.named_files().len(), 1);

        press(&mut state, KeyCode::Home);
        typed(&mut state, "/model ");

        assert_eq!(state.named_files(), Vec::<&NamedFile>::new());
    }

    #[test]
    fn the_next_session_knows_the_picked_names_and_reads_the_files_again() {
        let mut state = opened();
        typed(&mut state, "@");
        state.due();
        // Only a name that was picked is known to go on after its space.
        state.files_listed(None, listed(&[("bar at night.png", Some(9))]));
        press(&mut state, KeyCode::Enter);
        let read = Some(Action::ReadFile("bar at night.png".to_owned()));
        assert_eq!(state.due(), read);
        state.file_read("bar at night.png", read_as(picture("bar at night.png")));
        assert_eq!(state.due(), None);

        let mut next = state.for_the_next_session();

        assert_eq!(next.due(), read);
        let picked: Vec<_> = next.picked_names.iter().collect();
        assert_eq!(picked, ["bar at night.png"]);
    }

    #[test]
    fn a_message_from_an_editor_says_what_its_numbers_stand_for() {
        let text = "Fix [1] so it looks like [2]\n\n<attached_files>\n[1] \"main.rs\" at \
                    \"file:///w/main.rs\"\n[2] \"picture-2\" at \"$HALTER_OUTPUTS/a.png\"\n\
                    <file number=\"1\">\nfn main() {}\n</file>\n</attached_files>";
        let attached: Vec<MessageFile> = serde_json::from_value(attached()).unwrap();

        assert_eq!(
            super::super::shown_words(text, &attached[..1]),
            "Fix [1] so it looks like [2]\n\n[1] \"main.rs\" at \"file:///w/main.rs\"\n\
             [2] \"picture-2\" at \"$HALTER_OUTPUTS/a.png\""
        );
        assert_eq!(
            super::super::words_that_come_back(text, &attached[..1]),
            "Fix [file 1, no longer attached] so it looks like [file 2, no longer attached]"
        );
        // One from the terminal names its files as they were typed.
        let shown = super::super::shown_words(RECORDED, &attached);
        assert_eq!(shown, "see @a.png and @b c.pdf");
    }
}
