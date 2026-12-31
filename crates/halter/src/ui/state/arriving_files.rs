//! Files that come into the message without being named: dropped on the terminal, which pastes their
//! paths, or taken from the clipboard as a picture.

use std::path::PathBuf;

use halter_core::picked_file::PickedFile;
use ratatui_textarea::{CursorMove, TextArea};

use super::{Action, State};
use crate::ui::dropped_files::dropped;
use crate::ui::named_files::{Answer, NamedFile, OPENING};

/// What is on its way into the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Arriving {
    /// Its number, which the answer brings back. An answer with another number came too late.
    number: u64,
    /// Whether it belongs to what was being written, and not to an earlier message that Up brought
    /// back.
    is_for_the_draft: bool,
    source: Source,
}

/// Where something that is on its way comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// The files whose paths were pasted, once it is known that they are there.
    Dropped {
        /// The byte of the text where the paste started.
        at: usize,
        /// The paste, as it stands in the text.
        pasted: String,
        /// The paths that each way to read the paste gives.
        readings: Vec<Vec<PathBuf>>,
        /// Whether it looks like pictures or PDFs that were dropped.
        looks_like_pictures: bool,
    },
    /// The picture on the clipboard.
    Clipboard,
}

/// What was on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Taken {
    /// A picture. Boxed, since it is large.
    Picture(Box<PickedFile>),
    /// A copied file, which goes by this name in a message.
    File(String),
}

impl State {
    /// Puts pasted text at the cursor. When it is nothing but full paths, Halter looks whether they
    /// lead to files, which then take the place of the text.
    pub(super) fn paste(&mut self, pasted: &str) {
        let (at, before) = (self.cursor_byte(), self.text());
        self.writing.insert_str(pasted);
        self.long_pastes.take(pasted);
        if !self.may_name_files(&before) {
            return;
        }
        if let Some(dropped) = dropped(pasted) {
            let arriving = self.expect(Source::Dropped {
                at,
                pasted: pasted.to_owned(),
                readings: dropped.readings,
                looks_like_pictures: dropped.looks_like_pictures,
            });
            self.asked.push_back(arriving);
        }
    }

    /// Keeps in mind that something comes from `source`, and gives what asks for it.
    fn expect(&mut self, source: Source) -> Action {
        self.arrivals += 1;
        let arriving = Arriving {
            number: self.arrivals,
            is_for_the_draft: self.recall.is_none(),
            source,
        };
        let asks = self.asks_for(&arriving);
        self.arriving.push(arriving);
        asks
    }

    fn asks_for(&self, arriving: &Arriving) -> Action {
        let arrival = arriving.number;
        match &arriving.source {
            Source::Dropped { readings, .. } => Action::FindDropped {
                arrival,
                readings: readings.clone(),
            },
            Source::Clipboard => Action::TakePicture {
                arrival,
                taken: self.picked_names.clone(),
            },
        }
    }

    /// Asks again for everything that is on its way, since the session that was asked is gone.
    pub(super) fn ask_again_for_arrivals(&mut self) {
        let asks = self.arriving.iter().map(|arriving| self.asks_for(arriving));
        self.asked = asks.collect();
    }

    /// Takes the arrival with this number off the list, or gives none when nobody waits for it any
    /// more.
    fn arrived(&mut self, number: u64) -> Option<Arriving> {
        let place = self
            .arriving
            .iter()
            .position(|arriving| arriving.number == number)?;
        Some(self.arriving.remove(place))
    }

    /// Takes in the names of the files that were dropped, or that the paste is no list of files.
    pub(crate) fn dropped_found(&mut self, arrival: u64, names: Option<Vec<String>>) {
        let Some(arriving) = self.arrived(arrival) else {
            return;
        };
        let Source::Dropped {
            at,
            pasted,
            looks_like_pictures,
            readings: _,
        } = &arriving.source
        else {
            return;
        };
        let Some(names) = names else {
            if *looks_like_pictures {
                // Sent now, the message would not bring what the user dropped.
                self.send_held = false;
                self.note = Some(
                    "That file isn't on this machine. Copy it here first, for example with scp."
                        .to_owned(),
                );
            }
            return;
        };
        // The user may have changed it in the meantime, or written something above it.
        let text = self.text_for(&arriving);
        let is_no_name = |at: usize| !text[..at].ends_with('@');
        let place = text
            .match_indices(pasted)
            .map(|(place, _)| place)
            .filter(|place| is_no_name(*place))
            .min_by_key(|place| place.abs_diff(*at));
        if let Some(place) = place {
            self.put_names(&arriving, place, pasted.len(), names);
        }
    }

    /// Asks for the picture on the clipboard.
    pub(super) fn paste_picture(&mut self) -> Option<Action> {
        if !self.may_name_files(&self.text()) {
            self.note = Some("A picture can't go with this command.".to_owned());
            return None;
        }
        let is_taken = |arriving: &Arriving| arriving.source == Source::Clipboard;
        if self.arriving.iter().any(is_taken) {
            return None;
        }
        Some(self.expect(Source::Clipboard))
    }

    /// Takes in what was on the clipboard, or what the user is told of why there is no picture.
    pub(crate) fn picture_taken(&mut self, arrival: u64, taken: Result<Taken, String>) {
        let Some(arriving) = self.arrived(arrival) else {
            return;
        };
        let name = match taken {
            Ok(Taken::Picture(picture)) => {
                let name = picture.name().to_owned();
                self.from_clipboard.insert(name.clone(), *picture);
                name
            }
            Ok(Taken::File(name)) => name,
            Err(why) => {
                // Sent now, the message would lack what the user wanted to add.
                self.send_held = false;
                self.note = Some(why);
                return;
            }
        };
        let at = if self.is_for_another_text(&arriving) {
            self.text_for(&arriving).len()
        } else {
            self.cursor_byte()
        };
        self.put_names(&arriving, at, 0, vec![name]);
    }

    /// Whether `arriving` belongs to what was being written while an earlier message is shown.
    fn is_for_another_text(&self, arriving: &Arriving) -> bool {
        arriving.is_for_the_draft && self.recall.is_some()
    }

    /// Whether `text` starts with a paste that may turn out to be dropped files.
    pub(super) fn starts_with_a_drop(&self, text: &str) -> bool {
        self.arriving.iter().any(|arriving| {
            matches!(&arriving.source, Source::Dropped { pasted, .. } if text.starts_with(pasted))
        })
    }

    /// The text that `arriving` goes into.
    fn text_for(&self, arriving: &Arriving) -> String {
        match &self.recall {
            Some(recall) if arriving.is_for_the_draft => recall.draft.clone(),
            Some(_) | None => self.text(),
        }
    }

    /// Puts an `@` name for each of `names` in place of the `length` bytes at `at` of the text that
    /// `arriving` belongs to.
    fn put_names(&mut self, arriving: &Arriving, at: usize, length: usize, names: Vec<String>) {
        let text = self.text_for(arriving);
        let (before, after) = (&text[..at], &text[at + length..]);
        let added = set_off(before, &names, after);
        let text = format!("{before}{added}{after}");
        if self.is_for_another_text(arriving) {
            if let Some(recall) = &mut self.recall {
                recall.draft = text;
            }
        } else {
            let cursor = match self.cursor_byte() {
                cursor if cursor > at + length => cursor - length + added.len(),
                // Past the space that is there already.
                _ if after.starts_with(' ') => at + added.len() + 1,
                _ => at + added.len(),
            };
            self.write_with_cursor(&text, cursor);
            self.naming_at = None;
            self.recall = None;
        }
        for name in names {
            self.picked_names.insert(name.clone());
            self.named.pick(name);
        }
    }

    /// Has `text` in the writing area, with the cursor at the byte `cursor` of it.
    fn write_with_cursor(&mut self, text: &str, cursor: usize) {
        self.writing = TextArea::new(text.split('\n').map(str::to_owned).collect());
        let above = &text[..cursor];
        let row = above.matches('\n').count();
        let column = above.chars().rev().take_while(|letter| *letter != '\n');
        // A place past the last one that this can name is the last one.
        let place = |count: usize| u16::try_from(count).unwrap_or(u16::MAX);
        self.writing
            .move_cursor(CursorMove::Jump(place(row), place(column.count())));
    }

    /// Where the first thing that is on its way into the shown text is among all that are.
    fn first_awaited(&self) -> Option<usize> {
        self.arriving
            .iter()
            .position(|arriving| !self.is_for_another_text(arriving))
    }

    /// What the user is told when they send a message that something is still on its way into.
    pub(super) fn waits_for_an_arrival(&self) -> Option<&'static str> {
        let arriving = &self.arriving[self.first_awaited()?];
        Some(match arriving.source {
            Source::Dropped { .. } => {
                "Halter sends this once it has found what you dropped. Press esc to leave it as text."
            }
            Source::Clipboard => {
                "Halter sends this once it has the picture. Press esc to leave that out."
            }
        })
    }

    /// Gives up the first thing that is on its way into the shown text, and gives what the user is
    /// told of that, or none when nothing is.
    pub(super) fn leave_out_an_arrival(&mut self) -> Option<&'static str> {
        let arriving = self.arriving.remove(self.first_awaited()?);
        Some(match arriving.source {
            Source::Dropped { .. } => "Only the path goes with your message now.",
            Source::Clipboard => "The picture stays out of your message.",
        })
    }

    /// The picture from the clipboard that goes by `name` in a message, if one does.
    pub(super) fn picture_from_clipboard(&self, name: &str) -> Option<Answer> {
        let picture = self.from_clipboard.get(name)?;
        Some(Answer::File(Box::new(NamedFile {
            name: name.to_owned(),
            leads_to: None,
            read: Ok(picture.clone()),
        })))
    }
}

/// An `@` name for each of `names`, with the spaces that set them off from the text `before` and
/// `after` them.
fn set_off(before: &str, names: &[String], after: &str) -> String {
    let mut added = String::new();
    let starts_a_word = before.chars().next_back().is_none_or(|letter| {
        // The `@` right after a letter would be taken for a part of an address.
        letter.is_whitespace() || OPENING.contains(&letter)
    });
    if !starts_a_word {
        added.push(' ');
    }
    for (index, name) in names.iter().enumerate() {
        if index > 0 {
            added.push(' ');
        }
        added.push('@');
        added.push_str(name);
    }
    if !after.starts_with(' ') {
        added.push(' ');
    }
    added
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use halter_core::event::Line;
    use halter_core::file_reader::request::{PictureFormat, PixelSize, WrittenPicture};
    use halter_core::session::Event;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use serde_json::json;

    use super::*;
    use crate::ui::file_list::ListedFile;
    use crate::ui::sample::{line, prompt_ended, session_started};

    const NOT_HERE: &str =
        "That file isn't on this machine. Copy it here first, for example with scp.";

    fn press(state: &mut State, code: KeyCode) -> Option<Action> {
        state.take_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn control(state: &mut State, letter: char) -> Option<Action> {
        state.take_key(KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL))
    }

    /// A session whose message starts with `text`.
    fn writing(text: &str) -> State {
        let mut state = State::new();
        state.take_event(session_started());
        for letter in text.chars() {
            press(&mut state, KeyCode::Char(letter));
        }
        assert_eq!(state.due(), None);
        state
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn picture(name: &str) -> PickedFile {
        let size = PixelSize {
            width: 2,
            height: 1,
        };
        let picture = WrittenPicture {
            format: PictureFormat::Png,
            size,
            original: size,
            is_flawed: false,
        };
        PickedFile::picture(name, Path::new(name), picture, vec![1, 2])
    }

    fn clipboard_1() -> Taken {
        Taken::Picture(Box::new(picture("clipboard-1.png")))
    }

    fn take(arrival: u64, taken: &[&str]) -> Action {
        let taken = names(taken).into_iter().collect();
        Action::TakePicture { arrival, taken }
    }

    fn find(arrival: u64, readings: Vec<Vec<PathBuf>>) -> Action {
        Action::FindDropped { arrival, readings }
    }

    fn find_one(arrival: u64, path: &str) -> Action {
        find(arrival, vec![vec![path.into()]])
    }

    #[test]
    fn a_dropped_file_takes_the_place_of_its_path_and_is_read() {
        let mut state = writing("see ");
        state.take_paste("/work/my\\ shot.png ");
        assert_eq!(state.text(), "see /work/my\\ shot.png ");
        let readings = [r"/work/my\ shot.png", "/work/my shot.png"];
        let readings = readings.map(|path| vec![path.into()]).to_vec();
        assert_eq!(state.due(), Some(find(1, readings)));
        press(&mut state, KeyCode::Char('n'));

        state.dropped_found(1, Some(names(&["my shot.png"])));

        press(&mut state, KeyCode::Char('o'));
        assert_eq!(state.text(), "see @my shot.png no");
        let read = Action::ReadFile("my shot.png".to_owned());
        assert_eq!(state.due(), Some(read));
    }

    #[test]
    fn dropped_files_get_the_spaces_that_set_them_off() {
        for (before, after, shown) in [
            ("", "", "@a.png @b c.pdf |"),
            ("see", "", "see @a.png @b c.pdf |"),
            ("(", ")", "(@a.png @b c.pdf |)"),
            ("one ", " two", "one @a.png @b c.pdf |two"),
            ("one\n", "\ntwo", "one\n@a.png @b c.pdf |\ntwo"),
        ] {
            let mut state = writing("");
            state.set_text(&format!("{before}{after}"));
            for _ in after.chars() {
                state.writing.move_cursor(CursorMove::Back);
            }
            state.take_paste("/a.png '/b c.pdf'");
            state.due();

            state.dropped_found(1, Some(names(&["a.png", "b c.pdf"])));

            press(&mut state, KeyCode::Char('|'));
            assert_eq!(state.text(), shown);
        }
    }

    #[test]
    fn a_paste_that_leads_to_no_file_stays_and_only_a_picture_that_is_elsewhere_is_told_of() {
        for (paste, note) in [
            ("/Users/ada/a.png", Some(NOT_HERE)),
            ("/usr/no/such/thing", None),
        ] {
            let mut state = writing("");
            state.take_paste(paste);
            state.due();

            state.dropped_found(1, None);

            assert_eq!(state.text(), paste);
            assert_eq!(state.note.as_deref(), note);
            assert_eq!(state.due(), None);
        }
    }

    #[test]
    fn a_paste_with_words_in_it_or_in_a_command_of_halters_is_looked_for_nowhere() {
        for (before, paste) in [
            ("", "see /work/a.png"),
            ("", "ask @a.png"),
            ("/remember ", "/work/a.png"),
        ] {
            let mut state = writing(before);
            state.take_paste(paste);
            assert_eq!(state.text(), format!("{before}{paste}"));
            assert_eq!(state.due(), None, "{paste}");
        }
    }

    #[test]
    fn a_dropped_path_that_was_changed_in_the_meantime_stays_as_it_is_now() {
        let mut state = writing("");
        state.take_paste("/work/a.png");
        state.due();
        press(&mut state, KeyCode::Backspace);

        state.dropped_found(1, Some(names(&["a.png"])));

        assert_eq!(state.text(), "/work/a.pn");
    }

    #[test]
    fn the_send_key_waits_for_what_was_dropped_unless_it_is_not_here() {
        let mut state = writing("see ");
        state.take_paste("/work/notes");
        state.due();
        assert_eq!(press(&mut state, KeyCode::Enter), None);
        let note = state.note.clone().unwrap_or_default();
        assert!(note.contains("what you dropped"), "{note}");
        assert_eq!(state.due(), None);
        state.dropped_found(1, None);
        let sent = Action::Send("see /work/notes".to_owned());
        assert_eq!(state.due(), Some(sent));

        let mut state = writing("see ");
        state.take_paste("/Users/ada/a.png");
        state.due();
        press(&mut state, KeyCode::Enter);
        state.dropped_found(1, None);
        assert_eq!(state.due(), None);
        assert_eq!(state.note.as_deref(), Some(NOT_HERE));
    }

    #[test]
    fn esc_leaves_what_was_dropped_as_text() {
        let mut state = writing("see ");
        state.take_paste("/work/a.png");
        state.due();
        press(&mut state, KeyCode::Enter);
        press(&mut state, KeyCode::Esc);

        state.dropped_found(1, Some(names(&["a.png"])));

        assert_eq!(state.text(), "see /work/a.png");
        let sent = press(&mut state, KeyCode::Enter);
        assert_eq!(sent, Some(Action::Send("see /work/a.png".to_owned())));
    }

    #[test]
    fn control_v_adds_the_picture_on_the_clipboard_which_no_file_is_read_for() {
        let mut state = writing("fix");
        let taken = control(&mut state, 'v');
        assert_eq!(taken, Some(take(1, &[])));
        assert_eq!(control(&mut state, 'v'), None, "one is on its way");
        assert_eq!(press(&mut state, KeyCode::Enter), None);
        let note = state.note.clone().unwrap_or_default();
        assert!(note.contains("once it has the picture"), "{note}");

        state.picture_taken(1, Ok(clipboard_1()));

        let text = "fix @clipboard-1.png ".to_owned();
        let files = vec![picture("clipboard-1.png")];
        assert_eq!(
            state.due(),
            Some(Action::SendWithFiles(text, files, Vec::new()))
        );
        // The next one gets another name.
        let next = take(2, &["clipboard-1.png"]);
        assert_eq!(control(&mut state, 'v'), Some(next));
    }

    #[test]
    fn a_picture_from_the_clipboard_comes_back_with_its_message() {
        let mut state = writing("");
        control(&mut state, 'v');
        state.picture_taken(1, Ok(clipboard_1()));
        state.due();
        press(&mut state, KeyCode::Enter);
        let mut state = state.for_the_next_session();
        state.take_event(session_started());

        press(&mut state, KeyCode::Up);

        assert_eq!(state.due(), None);
        let named: Vec<&str> = state.named_files().iter().map(|file| &*file.name).collect();
        assert_eq!(named, ["clipboard-1.png"]);
    }

    #[test]
    fn a_clipboard_without_a_picture_says_so_and_the_message_stays_written() {
        let mut state = writing("fix");
        control(&mut state, 'v');
        press(&mut state, KeyCode::Enter);

        state.picture_taken(1, Err("The clipboard has no picture.".to_owned()));

        assert_eq!(state.due(), None);
        assert_eq!(state.text(), "fix");
        assert_eq!(state.note.as_deref(), Some("The clipboard has no picture."));
    }

    #[test]
    fn a_picture_that_nobody_waits_for_any_more_stays_out() {
        let mut state = writing("fix");
        control(&mut state, 'v');
        press(&mut state, KeyCode::Enter);
        press(&mut state, KeyCode::Esc);
        let note = "The picture stays out of your message.";
        assert_eq!(state.note.as_deref(), Some(note));
        state.picture_taken(1, Ok(clipboard_1()));
        assert_eq!(state.text(), "fix");

        control(&mut state, 'v');
        control(&mut state, 'c');
        state.picture_taken(2, Ok(clipboard_1()));
        assert_eq!(state.text(), "", "the text was cleared");
    }

    #[test]
    fn a_command_of_halters_takes_no_picture() {
        let mut state = writing("/remember ");

        assert_eq!(control(&mut state, 'v'), None);

        let note = "A picture can't go with this command.";
        assert_eq!(state.note.as_deref(), Some(note));
    }

    #[test]
    fn a_picked_file_that_is_gone_is_told_of() {
        let mut state = writing("");
        state.set_text("@a.png");
        state.named.pick("a.png".to_owned());
        assert_eq!(state.due(), Some(Action::ReadFile("a.png".to_owned())));

        state.file_read("a.png", Answer::NoFile);

        let [file] = state.named_files()[..] else {
            panic!("{:?}", state.named_files());
        };
        assert!(file.read.is_err());
    }

    #[test]
    fn an_answer_for_what_was_cleared_goes_into_no_later_message() {
        let mut state = writing("");
        state.take_paste("/slow/a.png");
        state.due();
        control(&mut state, 'c');
        state.take_paste("/work/b.png");
        assert_eq!(state.due(), Some(find_one(2, "/work/b.png")));

        state.dropped_found(1, Some(names(&["/slow/a.png"])));
        assert_eq!(state.text(), "/work/b.png");
        state.dropped_found(2, Some(names(&["b.png"])));
        assert_eq!(state.text(), "@b.png ");
    }

    #[test]
    fn each_file_of_several_drops_and_the_clipboard_goes_in_whichever_comes_first() {
        let mut state = writing("");
        assert_eq!(control(&mut state, 'v'), Some(take(1, &[])));
        state.take_paste("/work/b.png ");
        state.take_paste("/work/b.png ");
        state.take_paste("/work/c.png");
        for arrival in 2..=4 {
            let asked = state.due();
            let is_this = matches!(asked, Some(Action::FindDropped { arrival: number, .. }) if number == arrival);
            assert!(is_this, "{asked:?}");
        }
        press(&mut state, KeyCode::Enter);

        state.dropped_found(4, Some(names(&["c.png"])));
        state.dropped_found(2, Some(names(&["b.png"])));
        state.dropped_found(3, Some(names(&["b.png"])));
        assert_eq!(state.due(), Some(Action::ReadFile("b.png".to_owned())));
        state.picture_taken(1, Ok(clipboard_1()));

        assert_eq!(state.text(), "@b.png @b.png @c.png @clipboard-1.png ");
    }

    #[test]
    fn a_message_that_starts_with_a_dropped_path_waits_and_is_no_command() {
        let mut state = writing("");
        state.take_paste("/work/b.png");
        state.due();

        assert_eq!(press(&mut state, KeyCode::Enter), None);

        let note = state.note.clone().unwrap_or_default();
        assert!(note.contains("what you dropped"), "{note}");
        state.dropped_found(1, Some(names(&["b.png"])));
        assert_eq!(state.due(), Some(Action::ReadFile("b.png".to_owned())));
    }

    #[test]
    fn a_dropped_path_is_found_again_below_what_was_written_above_it() {
        let mut state = writing("");
        state.take_paste("/work/a.png");
        state.due();
        press(&mut state, KeyCode::Home);
        for letter in "see ".chars() {
            press(&mut state, KeyCode::Char(letter));
        }

        state.dropped_found(1, Some(names(&["a.png"])));

        assert_eq!(state.text(), "see @a.png ");
    }

    #[test]
    fn esc_leaves_a_picture_out_of_a_message_with_nothing_else_in_it() {
        let mut state = writing("");
        control(&mut state, 'v');
        press(&mut state, KeyCode::Enter);
        press(&mut state, KeyCode::Esc);
        let note = "The picture stays out of your message.";
        assert_eq!(state.note.as_deref(), Some(note));

        state.picture_taken(1, Ok(clipboard_1()));

        assert_eq!(state.text(), "");
    }

    #[test]
    fn esc_leaves_out_only_what_the_note_named() {
        let mut state = writing("");
        state.take_paste("sum up @big.pdf ");
        assert_eq!(state.due(), Some(Action::ReadFile("big.pdf".to_owned())));
        control(&mut state, 'v');
        press(&mut state, KeyCode::Enter);
        press(&mut state, KeyCode::Esc);

        assert_eq!(press(&mut state, KeyCode::Enter), None);

        let note = state.note.clone().unwrap_or_default();
        assert!(note.contains("once it has read big.pdf"), "{note}");
        press(&mut state, KeyCode::Esc);
        let note = "Only the path of big.pdf goes with your message now.";
        assert_eq!(state.note.as_deref(), Some(note));
    }

    #[test]
    fn a_picture_goes_into_the_draft_it_was_asked_for_while_an_earlier_message_is_shown() {
        let mut state = writing("earlier");
        press(&mut state, KeyCode::Enter);
        let mut state = state.for_the_next_session();
        state.take_event(session_started());
        for letter in "draft".chars() {
            press(&mut state, KeyCode::Char(letter));
        }
        control(&mut state, 'v');
        press(&mut state, KeyCode::Up);
        assert_eq!(state.text(), "earlier");
        assert_eq!(state.waits_for_an_arrival(), None);

        state.picture_taken(1, Ok(clipboard_1()));

        assert_eq!(state.text(), "earlier");
        press(&mut state, KeyCode::Down);
        assert_eq!(state.text(), "draft @clipboard-1.png ");
        // One asked for while an earlier message is shown goes into that.
        press(&mut state, KeyCode::Up);
        control(&mut state, 'v');
        let copied = Ok(Taken::File("shots/bar.png".to_owned()));
        state.picture_taken(2, copied);
        assert_eq!(state.text(), "earlier @shots/bar.png ");
    }

    #[test]
    fn what_is_on_its_way_is_asked_for_again_in_the_session_that_takes_over() {
        let mut state = writing("");
        control(&mut state, 'v');
        state.take_paste("/work/a.png");
        state.due();

        let mut state = state.for_the_next_session();
        state.take_event(session_started());

        assert_eq!(state.due(), Some(take(1, &[])));
        assert_eq!(state.due(), Some(find_one(2, "/work/a.png")));
        state.dropped_found(2, Some(names(&["a.png"])));
        state.picture_taken(1, Ok(clipboard_1()));
        assert_eq!(state.text(), "@a.png @clipboard-1.png ");
        let next = take(3, &["a.png", "clipboard-1.png"]);
        assert_eq!(control(&mut state, 'v'), Some(next));
    }

    /// The record of a session with a message that brought the picture `clipboard-1.png`.
    fn with_a_picture_of_its_own() -> Vec<Line> {
        let file = json!({
            "path": "clipboard-1.png", "bytes": 900, "sha256": "0".repeat(64),
            "kind": "picture", "picture": null
        });
        let prompt = json!({"prompt": 1, "text": "mine @clipboard-1.png", "attached": [file]});
        [
            session_started(),
            line(1, "00:00.000", "prompt_started", prompt),
            prompt_ended(2, "00:01.000"),
        ]
        .into_iter()
        .map(|event| match event {
            Event::Recorded(line) => line,
            other => panic!("{other:?}"),
        })
        .collect()
    }

    #[test]
    fn a_picture_never_stands_in_for_one_of_the_same_name_in_another_session() {
        for (is_the_same_session, due) in [
            (true, None),
            (false, Some(Action::ReadFile("clipboard-1.png".to_owned()))),
        ] {
            let mut state = writing("");
            control(&mut state, 'v');
            state.picture_taken(1, Ok(clipboard_1()));
            state.due();
            press(&mut state, KeyCode::Enter);
            let mut state = state.for_the_next_session();
            let lines = with_a_picture_of_its_own();
            if is_the_same_session {
                state.show_again(&lines);
            } else {
                state.show_earlier(&lines);
            }

            press(&mut state, KeyCode::Up);

            assert!(state.text().contains("@clipboard-1.png"));
            assert_eq!(state.due(), due);
        }
    }

    #[test]
    fn a_file_picked_from_the_list_is_the_file_and_no_picture_of_the_same_name() {
        let mut state = writing("");
        control(&mut state, 'v');
        state.picture_taken(1, Ok(clipboard_1()));
        state.due();
        control(&mut state, 'c');
        press(&mut state, KeyCode::Char('@'));
        assert_eq!(state.due(), Some(Action::ListFiles(None)));
        let listed = ListedFile::new("clipboard-1.png".to_owned(), Some(900));
        state.files_listed(None, vec![listed]);

        press(&mut state, KeyCode::Tab);

        let read = Action::ReadFile("clipboard-1.png".to_owned());
        assert_eq!(state.due(), Some(read));
    }
}
