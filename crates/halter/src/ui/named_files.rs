//! The files named with an `@` in the message being written, and what was read of each.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use halter_core::picked_file::{NotPicked, PickedFile};

/// What can end a sentence or close a bracket right after a name.
const CLOSING: [char; 11] = ['.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\''];

/// What can stand right before the `@` of a name.
pub(crate) const OPENING: [char; 5] = ['(', '[', '{', '"', '\''];

/// A file that the message names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamedFile {
    /// Its name as it stands in the message, without what follows it in the sentence.
    pub(crate) name: String,
    /// Where it is, when a link leads there from the place the name says.
    pub(crate) leads_to: Option<PathBuf>,
    /// The file, or why only its name goes with the message.
    pub(crate) read: Result<PickedFile, NotPicked>,
}

/// The files of the message being written.
#[derive(Debug, Default)]
pub(crate) struct NamedFiles {
    /// Names that were picked whole. One can hold spaces, where a typed one ends.
    whole: BTreeSet<String>,
    /// Folders that were picked, each with the slash at its end. A name in one goes on past the
    /// spaces of the folder.
    folders: BTreeSet<String>,
    /// What was read of each name, as it stands in the text, or none while it is read.
    read: BTreeMap<String, Option<Answer>>,
}

/// What came of reading what follows an `@`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    /// It names no file.
    NoFile,
    /// The user wants it left out.
    LeftOut,
    /// It names this file.
    File(Box<NamedFile>),
}

impl NamedFiles {
    /// None read yet, where these names were picked whole.
    pub(crate) fn picked(whole: impl IntoIterator<Item = String>) -> NamedFiles {
        NamedFiles {
            whole: whole.into_iter().collect(),
            folders: BTreeSet::new(),
            read: BTreeMap::new(),
        }
    }

    /// The same names with nothing read, as for a session that may hide other files.
    pub(crate) fn unread(self) -> NamedFiles {
        NamedFiles {
            read: BTreeMap::new(),
            ..self
        }
    }

    /// Takes in that the user picked `name`.
    pub(crate) fn pick(&mut self, name: String) {
        self.whole.insert(name);
    }

    /// Takes in that the user picked the folder `name`, to go on in it.
    pub(crate) fn pick_folder(&mut self, name: String) {
        self.folders.insert(name);
    }

    /// Whether the user picked `name` whole.
    pub(crate) fn is_picked(&self, name: &str) -> bool {
        self.whole.contains(name)
    }

    /// Whether `name` is known to name a file.
    pub(crate) fn is_known(&self, name: &str) -> bool {
        self.whole.contains(name) || matches!(self.read.get(name), Some(Some(Answer::File(_))))
    }

    /// The next name in `text` to read, which counts as being read from now on. Names are read one
    /// after the other. The one at the byte `writing_at` may not be finished, so it waits.
    ///
    /// What was read of a name that is gone from the text is forgotten.
    pub(crate) fn next_to_read(&mut self, text: &str, writing_at: Option<usize>) -> Option<String> {
        let named = self.named_in(text);
        self.read
            .retain(|name, _| named.iter().any(|(_, named)| named == name));
        if self.reading(text).is_some() {
            return None;
        }
        let (_, next) = named.into_iter().find(|(start, name)| {
            let is_finished = self.whole.contains(name)
                || writing_at.is_none_or(|at| at < *start || at > start + name.len());
            is_finished && !self.read.contains_key(name)
        })?;
        self.read.insert(next.clone(), None);
        Some(next)
    }

    /// Takes in what came of reading `name`, unless nobody waits for it any more.
    pub(crate) fn answered(&mut self, name: &str, answer: Answer) {
        if let Some(waiting @ None) = self.read.get_mut(name) {
            *waiting = Some(answer);
        }
    }

    /// The first name in `text` that is still to be read or being read.
    pub(crate) fn unread_in(&self, text: &str) -> Option<String> {
        let mut named = self.named_in(text).into_iter().map(|(_, name)| name);
        named.find(|name| !matches!(self.read.get(name), Some(Some(_))))
    }

    /// Leaves out of the message the first file in `text` that is not read yet, and gives its name.
    pub(crate) fn leave_out_unread(&mut self, text: &str) -> Option<String> {
        let name = self.unread_in(text)?;
        self.read.insert(name.clone(), Some(Answer::LeftOut));
        Some(name)
    }

    /// The files that `text` names and that were read, each once, in the order of the text.
    pub(crate) fn files(&self, text: &str) -> Vec<&NamedFile> {
        let mut files: Vec<&NamedFile> = Vec::new();
        for (_, name) in self.named_in(text) {
            if let Some(Some(Answer::File(file))) = self.read.get(&name)
                && files.iter().all(|other| other.name != file.name)
            {
                files.push(file);
            }
        }
        files
    }

    fn reading(&self, text: &str) -> Option<String> {
        let mut named = self.named_in(text).into_iter().map(|(_, name)| name);
        named.find(|name| self.read.get(name) == Some(&None))
    }

    /// What follows each `@` in `text` that starts a word, with the byte it starts at: a name that
    /// was picked whole, or else all up to the next space.
    fn named_in(&self, text: &str) -> Vec<(usize, String)> {
        let mut named = Vec::new();
        let mut from = 0;
        while let Some(at) = text[from..].find('@').map(|at| from + at) {
            from = at + 1;
            if !starts_a_word(text, at) {
                continue;
            }
            let rest = &text[from..];
            let whole = self
                .whole
                .iter()
                .filter(|name| rest.strip_prefix(name.as_str()).is_some_and(ends_a_name))
                .max_by_key(|name| name.len());
            let name = whole.map_or_else(|| self.word_of(rest), String::as_str);
            if !name.is_empty() {
                named.push((from, name.to_owned()));
                from += name.len();
            }
        }
        named
    }

    /// What is typed at the start of `rest`: all up to the next space after the folder that it starts
    /// with, if one was picked.
    fn word_of<'a>(&self, rest: &'a str) -> &'a str {
        let folders = self.folders.iter();
        let folder = folders
            .filter(|folder| rest.starts_with(folder.as_str()))
            .map(String::len)
            .max()
            .unwrap_or_default();
        let end = rest[folder..].find(char::is_whitespace);
        end.map_or(rest, |end| &rest[..folder + end])
    }

    /// What was typed so far of the name that the cursor is in, at the byte `cursor` of `text`, with
    /// the byte of its `@`. None when the cursor is in no word that starts with one.
    pub(crate) fn typed_at<'a>(&self, text: &'a str, cursor: usize) -> Option<(usize, &'a str)> {
        let before = &text[..cursor];
        let mut starts = before.match_indices('@').map(|(at, _)| at);
        let at = starts.find(|at| {
            starts_a_word(before, *at) && at + 1 + self.word_of(&before[at + 1..]).len() == cursor
        })?;
        Some((at, &before[at + 1..]))
    }
}

/// Whether the `@` at the byte `at` of `text` starts a word, and is no part of an address.
fn starts_a_word(text: &str, at: usize) -> bool {
    let before = text[..at].chars().next_back();
    before.is_none_or(|before| before.is_whitespace() || OPENING.contains(&before))
}

/// Whether a name can end where `rest` goes on.
fn ends_a_name(rest: &str) -> bool {
    let rest = rest.trim_start_matches(CLOSING);
    rest.is_empty() || rest.starts_with(char::is_whitespace)
}

/// The names that what follows an `@` can mean, the likeliest first: all of it, and it without the
/// end of the sentence around it.
pub(crate) fn meant_by(typed: &str) -> impl Iterator<Item = &str> {
    let without = typed.trim_end_matches(CLOSING);
    [typed, without]
        .into_iter()
        .take(if without == typed { 1 } else { 2 })
}

#[cfg(test)]
mod tests {
    use halter_core::file_reader::request::FileKind;

    use super::*;

    fn text_file(name: &str) -> Answer {
        Answer::File(Box::new(NamedFile {
            name: name.to_owned(),
            leads_to: None,
            read: Err(NotPicked::AnotherKind(FileKind::Text)),
        }))
    }

    /// The names that are read of `text`, one after the other, where each names a file.
    fn read_of(files: &mut NamedFiles, text: &str) -> Vec<String> {
        let mut read = Vec::new();
        while let Some(name) = files.next_to_read(text, None) {
            files.answered(&name, text_file(&name));
            read.push(name);
        }
        read
    }

    #[test]
    fn a_name_starts_at_an_at_sign_that_starts_a_word() {
        let mut files = NamedFiles::default();

        let text = "@a.png and (@b.png) but not dev@example.com or @ alone,\n\"@c d\"";

        assert_eq!(read_of(&mut files, text), ["a.png", "b.png)", "c"]);
    }

    #[test]
    fn a_picked_name_keeps_its_spaces_and_the_longest_one_counts() {
        let picked = ["a bar.png", "a bar.png copy.png"].map(str::to_owned);
        let mut files = NamedFiles::picked(picked);

        let text = "@a bar.png copy.png, then @a bar.png.";

        assert_eq!(
            read_of(&mut files, text),
            ["a bar.png copy.png", "a bar.png"]
        );
        // Where it goes on as another word, it is not the picked name.
        assert_eq!(read_of(&mut files, "@a bar.pngs"), ["a"]);
    }

    #[test]
    fn a_name_is_read_once_the_cursor_has_left_it() {
        let mut files = NamedFiles::default();
        let text = "see @a.png";

        assert_eq!(files.next_to_read(text, Some(text.len())), None);
        assert_eq!(files.next_to_read(text, Some(5)), None);
        let left = files.next_to_read(text, Some(3));
        assert_eq!(left.as_deref(), Some("a.png"));
    }

    #[test]
    fn a_picked_name_is_read_with_the_cursor_still_at_it() {
        let mut files = NamedFiles::default();
        files.pick("a.png".to_owned());

        let next = files.next_to_read("@a.png", Some(6));

        assert_eq!(next.as_deref(), Some("a.png"));
    }

    #[test]
    fn names_are_read_one_after_the_other_and_each_once() {
        let mut files = NamedFiles::default();
        let text = "@a.png @b.png @a.png";

        assert_eq!(files.next_to_read(text, None).as_deref(), Some("a.png"));
        assert_eq!(files.next_to_read(text, None), None);
        files.answered("a.png", text_file("a.png"));
        assert_eq!(files.next_to_read(text, None).as_deref(), Some("b.png"));
        assert_eq!(files.unread_in(text).as_deref(), Some("b.png"));
        files.answered("b.png", Answer::NoFile);
        assert_eq!(files.unread_in(text), None);

        let named: Vec<&str> = files.files(text).iter().map(|file| &*file.name).collect();
        assert_eq!(named, ["a.png"]);
    }

    #[test]
    fn a_name_that_left_the_text_is_read_again_when_it_comes_back() {
        let mut files = NamedFiles::default();
        assert_eq!(read_of(&mut files, "@a.png"), ["a.png"]);

        assert_eq!(read_of(&mut files, "nothing"), [] as [&str; 0]);

        assert_eq!(read_of(&mut files, "@a.png"), ["a.png"]);
    }

    #[test]
    fn an_answer_that_comes_after_a_file_was_left_out_changes_nothing() {
        let mut files = NamedFiles::default();
        let text = "@a.png @b.png";
        assert_eq!(files.next_to_read(text, None).as_deref(), Some("a.png"));

        assert_eq!(files.leave_out_unread(text).as_deref(), Some("a.png"));
        files.answered("a.png", text_file("a.png"));

        assert_eq!(files.unread_in(text).as_deref(), Some("b.png"));
        assert_eq!(files.files(text), Vec::<&NamedFile>::new());
    }

    #[test]
    fn two_ways_to_write_one_name_bring_one_file() {
        let mut files = NamedFiles::default();
        let text = "@a.png, @a.png";
        while let Some(name) = files.next_to_read(text, None) {
            files.answered(&name, text_file("a.png"));
        }

        assert_eq!(files.files(text).len(), 1);
    }

    #[test]
    fn the_end_of_a_sentence_can_be_part_of_a_name() {
        let meant: Vec<&str> = meant_by("a.png).").collect();
        assert_eq!(meant, ["a.png).", "a.png"]);

        let meant: Vec<&str> = meant_by("a.png").collect();
        assert_eq!(meant, ["a.png"]);
        for around in ["a.png]", "a.png}.", "a.png)", "a.png\"?"] {
            assert_eq!(meant_by(around).last(), Some("a.png"), "{around}");
        }
    }

    #[test]
    fn a_name_in_a_picked_folder_goes_on_past_the_folders_spaces() {
        let mut files = NamedFiles::default();
        files.pick_folder("~/My Files/".to_owned());
        files.pick_folder("~/My Files/two old/".to_owned());

        let text = "see @~/My Files/scan.pdf and @~/My Files/two old/b.pdf now";

        assert_eq!(
            read_of(&mut files, text),
            ["~/My Files/scan.pdf", "~/My Files/two old/b.pdf"]
        );
        assert_eq!(files.typed_at(text, 24), Some((4, "~/My Files/scan.pdf")));
        assert_eq!(files.typed_at(text, 28), None);
    }

    #[test]
    fn a_picked_name_is_known_again_after_a_slip_is_put_right() {
        let mut files = NamedFiles::default();
        files.pick("a bar.png".to_owned());

        assert_eq!(read_of(&mut files, "@a bar.pngx"), ["a"]);

        assert_eq!(read_of(&mut files, "@a bar.png"), ["a bar.png"]);
    }

    #[test]
    fn a_name_is_known_once_it_was_picked_or_read_as_a_file() {
        let mut files = NamedFiles::picked(["a bar.png".to_owned()]);
        let text = "@b.png @c.png";
        files.next_to_read(text, None);
        assert!(!files.is_known("b.png"));

        files.answered("b.png", text_file("b.png"));
        files.next_to_read(text, None);
        files.answered("c.png", Answer::NoFile);

        assert!(files.is_known("a bar.png"));
        assert!(files.is_known("b.png"));
        assert!(!files.is_known("c.png"));
    }

    #[test]
    fn another_session_reads_each_file_again_and_keeps_what_was_picked() {
        let mut files = NamedFiles::picked(["a bar.png".to_owned()]);
        assert_eq!(read_of(&mut files, "@a bar.png"), ["a bar.png"]);

        let mut files = files.unread();

        assert_eq!(files.unread_in("@a bar.png").as_deref(), Some("a bar.png"));
        assert_eq!(read_of(&mut files, "@a bar.png"), ["a bar.png"]);
    }

    #[test]
    fn the_word_at_the_cursor_is_what_is_typed_of_a_name() {
        for (line, cursor, typed) in [
            ("see @sho", 8, Some((4, "sho"))),
            ("see @sho", 6, Some((4, "s"))),
            ("see @", 5, Some((4, ""))),
            ("see @sho", 4, None),
            ("see @sho now", 12, None),
            ("dev@example", 11, None),
            ("(@sho", 5, Some((1, "sho"))),
            ("a\u{a0}@sho", 7, Some((3, "sho"))),
        ] {
            assert_eq!(
                NamedFiles::default().typed_at(line, cursor),
                typed,
                "{line}"
            );
        }
    }
}
