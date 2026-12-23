//! Writes notes to a project's file, answers them and reads the file back, whole and damaged.

#![expect(
    clippy::unwrap_used,
    reason = "the scratch folder's helpers belong to the tests, where a panic is a failed test"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use halter_core::notes::{
    NewNote, Note, NoteAnswer, NoteText, Notes, NotesError, NotesFile, Writer,
};
use halter_core::workspace_path::WorkspacePath;
use jiff::Timestamp;

/// A temporary folder that stands for Halter's home, removed when the test ends.
struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "halter-notes-file-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Home(path)
    }

    fn path(&self) -> PathBuf {
        self.0.join("notes/shop-1/notes.jsonl")
    }

    fn file(&self) -> NotesFile {
        NotesFile::new(self.path())
    }

    fn text(&self) -> String {
        fs::read_to_string(self.path()).unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        // A drop can't report an error, and a folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn at() -> Timestamp {
    "2027-01-10T09:00:00Z".parse().unwrap()
}

fn from_user(text: &str) -> NewNote {
    NewNote {
        text: NoteText::new(text).unwrap(),
        writer: Writer::User,
        about: Vec::new(),
    }
}

fn from_model(text: &str) -> NewNote {
    NewNote {
        writer: Writer::Model {
            session: "example-session".to_owned(),
        },
        about: vec![WorkspacePath::new("tests/conftest.py").unwrap()],
        ..from_user(text)
    }
}

/// The numbers of the notes that wait, and of those that are kept.
fn numbers(notes: &Notes) -> (Vec<u64>, Vec<u64>) {
    let of = |notes: &[Note]| notes.iter().map(|note| note.number).collect();
    (of(&notes.waiting), of(&notes.kept))
}

/// The note `number` as someone who read the file now sees it.
fn seen(file: &NotesFile, number: u64) -> Note {
    let Notes { waiting, kept } = file.read().unwrap();
    let mut notes = waiting.into_iter().chain(kept);
    notes.find(|note| note.number == number).unwrap()
}

#[test]
fn a_project_with_no_file_has_no_notes_and_reading_makes_none() {
    let home = Home::new();
    assert_eq!(home.file().read().unwrap(), Notes::default());
    assert!(!home.0.join("notes").exists());
}

#[test]
fn a_note_of_the_user_is_kept_at_once_and_one_of_a_model_waits() {
    let home = Home::new();
    let file = home.file();
    assert_eq!(file.write(from_user("Use tabs."), at()).unwrap(), 1);
    assert_eq!(
        file.write(from_model("Tests need a database."), at())
            .unwrap(),
        2
    );

    let notes = file.read().unwrap();

    assert_eq!(numbers(&notes), (vec![2], vec![1]));
    let waiting = &notes.waiting[0];
    assert_eq!(waiting.text.as_str(), "Tests need a database.");
    assert_eq!(waiting.at, at());
    assert_eq!(waiting.writer, from_model("x").writer);
    assert_eq!(waiting.about, from_model("x").about);
    assert_eq!(
        home.text(),
        concat!(
            r#"{"type":"written","note":1,"at":"2027-01-10T09:00:00.000Z","text":"Use tabs.","#,
            r#""writer":{"by":"user"}}"#,
            "\n",
            r#"{"type":"written","note":2,"at":"2027-01-10T09:00:00.000Z","#,
            r#""text":"Tests need a database.","#,
            r#""writer":{"by":"model","session":"example-session"},"#,
            r#""about":["tests/conftest.py"]}"#,
            "\n",
        )
    );
}

#[test]
fn only_the_user_can_read_the_file_and_its_folder() {
    let home = Home::new();
    home.file().write(from_user("Use tabs."), at()).unwrap();
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(home.path()), 0o600);
    assert_eq!(mode(home.0.join("notes/shop-1")), 0o700);
}

#[test]
fn notes_that_are_there_but_cannot_be_read_are_not_taken_for_none() {
    let home = Home::new();
    fs::create_dir_all(home.path()).unwrap();
    let error = home.file().read().unwrap_err();
    assert!(error.to_string().starts_with("cannot read the notes in "));
}

#[test]
fn an_answer_moves_a_note_and_the_kept_ones_stay_in_the_order_they_were_written() {
    let home = Home::new();
    let file = home.file();
    for text in ["First.", "Second.", "Third."] {
        file.write(from_model(text), at()).unwrap();
    }
    file.write(from_user("Fourth."), at()).unwrap();
    file.write(from_model("Fifth."), at()).unwrap();

    file.answer(&seen(&file, 3), NoteAnswer::Keep, at())
        .unwrap();
    file.answer(&seen(&file, 1), NoteAnswer::Keep, at())
        .unwrap();
    file.answer(&seen(&file, 5), NoteAnswer::Keep, at())
        .unwrap();
    file.answer(&seen(&file, 2), NoteAnswer::Drop, at())
        .unwrap();
    assert_eq!(numbers(&file.read().unwrap()), (vec![], vec![1, 3, 4, 5]));

    file.answer(&seen(&file, 3), NoteAnswer::Delete, at())
        .unwrap();
    assert_eq!(numbers(&file.read().unwrap()), (vec![], vec![1, 4, 5]));
    // The number of a note that is gone is not given again.
    assert_eq!(file.write(from_user("Sixth."), at()).unwrap(), 6);
}

#[test]
fn a_reworded_note_is_the_users_and_kept_and_the_old_one_goes() {
    let home = Home::new();
    let file = home.file();
    file.write(from_model("Waits."), at()).unwrap();
    file.write(from_user("Kept."), at()).unwrap();
    let later = "2027-01-11T09:00:00Z".parse().unwrap();

    for (number, text) in [(1, "Waited."), (2, "Kept, and right.")] {
        let new = NoteText::new(text).unwrap();
        file.reword(&seen(&file, number), new, later).unwrap();
    }

    let notes = file.read().unwrap();
    assert_eq!(numbers(&notes), (vec![], vec![3, 4]));
    assert_eq!(notes.kept[0].text.as_str(), "Waited.");
    assert_eq!(notes.kept[0].writer, Writer::User);
    assert_eq!(notes.kept[0].about, from_model("Waits.").about);
    assert_eq!(notes.kept[0].at, later);
    assert_eq!(notes.kept[1].text.as_str(), "Kept, and right.");
}

#[test]
fn a_crash_as_a_note_is_reworded_never_loses_both() {
    let home = Home::new();
    let file = home.file();
    file.write(from_model("Waits."), at()).unwrap();
    let before = home.text();
    let new = NoteText::new("Waited.").unwrap();
    file.reword(&seen(&file, 1), new, at()).unwrap();
    let after = home.text();

    let mut states = Vec::new();
    for end in before.len()..=after.len() {
        fs::write(home.path(), &after[..end]).unwrap();
        states.push(numbers(&file.read().unwrap()));
    }

    states.dedup();
    let both = (vec![1], vec![2]);
    assert_eq!(states, [(vec![1], vec![]), both, (vec![], vec![2])]);
}

#[test]
fn an_answer_to_a_note_that_is_not_there_for_it_writes_nothing() {
    let home = Home::new();
    let file = home.file();
    file.write(from_user("Kept."), at()).unwrap();
    file.write(from_model("Waits."), at()).unwrap();
    file.write(from_model("Dropped."), at()).unwrap();
    let [kept, waits, dropped] = [1, 2, 3].map(|number| seen(&file, number));
    file.answer(&dropped, NoteAnswer::Drop, at()).unwrap();
    let before = home.text();

    let other_text = Note {
        text: NoteText::new("Not what the file says.").unwrap(),
        ..waits.clone()
    };
    for (note, answer, problem) in [
        (&kept, NoteAnswer::Keep, "note 1 is no longer there to keep"),
        (
            &dropped,
            NoteAnswer::Keep,
            "note 3 is no longer there to keep",
        ),
        (
            &dropped,
            NoteAnswer::Drop,
            "note 3 is no longer there to drop",
        ),
        (
            &waits,
            NoteAnswer::Delete,
            "note 2 is no longer there to delete",
        ),
        (
            &other_text,
            NoteAnswer::Keep,
            "note 2 is no longer there to keep",
        ),
    ] {
        let error = file.answer(note, answer, at()).unwrap_err();
        assert_eq!(error.to_string(), problem);
    }
    let new = NoteText::new("Dropped, then reworded.").unwrap();
    let error = file.reword(&dropped, new, at()).unwrap_err();
    assert_eq!(error.to_string(), "note 3 is no longer there to edit");

    assert_eq!(home.text(), before);
}

#[test]
fn a_line_that_was_cut_off_is_not_read_and_the_next_write_takes_it_off() {
    let home = Home::new();
    let file = home.file();
    file.write(from_user("Whole."), at()).unwrap();
    let whole = home.text();
    file.write(from_user("Cut off."), at()).unwrap();
    let both = home.text();

    for end in whole.len()..both.len() {
        fs::write(home.path(), &both[..end]).unwrap();
        assert_eq!(numbers(&file.read().unwrap()).1, [1], "cut at {end}");
        assert_eq!(file.write(from_user("Cut off."), at()).unwrap(), 2);
        assert_eq!(home.text(), both, "cut at {end}");
    }
}

#[test]
fn a_damaged_line_is_reported_with_its_place_and_nothing_is_written_after_it() {
    let written = |number: u64, text: &str| {
        format!(
            r#"{{"type":"written","note":{number},"at":"2027-01-10T09:00:00.000Z","text":"{text}","writer":{{"by":"user"}}}}"#
        )
    };
    let first = written(1, "Use tabs.");
    let newer = first.replace(r#""note""#, r#""colour":"red","note""#);
    for (second, problem) in [
        ("not a line", "expected ident"),
        (r#"{"type":"merged","note":1}"#, "unknown variant `merged`"),
        (newer.as_str(), "unknown field `colour`"),
        (&written(2, r"a\u202eb"), "U+202E"),
        (&written(1, "Again."), "it writes note 1 after note 1"),
        (&written(3, "Gap."), "it writes note 3 after note 1"),
        (
            r#"{"type":"kept","note":1,"at":"2027-01-10T09:00:00.000Z"}"#,
            "it answers note 1, which is not there to answer",
        ),
    ] {
        let home = Home::new();
        fs::create_dir_all(home.path().parent().unwrap()).unwrap();
        let text = format!("{first}\n{second}\n");
        fs::write(home.path(), &text).unwrap();

        for error in [
            home.file().read().unwrap_err(),
            home.file().write(from_user("More."), at()).unwrap_err(),
        ] {
            let NotesError::Damaged {
                line: 2,
                problem: said,
                ..
            } = &error
            else {
                panic!("{second}: {error:?}");
            };
            assert!(said.contains(problem), "{second}: {said}");
        }
        assert_eq!(home.text(), text);
    }
}

#[test]
fn a_write_that_is_not_to_wait_says_so_while_another_process_writes() {
    let home = Home::new();
    let file = home.file();
    file.write(from_user("The first."), at()).unwrap();
    let other = std::fs::File::open(home.path()).unwrap();
    other.lock().unwrap();

    let busy = file.write_unless_busy(from_user("The second."), at());

    assert!(matches!(busy, Err(NotesError::Busy { .. })), "{busy:?}");
    other.unlock().unwrap();
    let number = file.write_unless_busy(from_user("The second."), at());
    assert_eq!(number.unwrap(), 2);
    assert_eq!(file.read().unwrap().kept.len(), 2);
}

#[test]
fn many_writers_at_once_lose_no_note_and_give_each_its_own_number() {
    let home = Home::new();
    let file = home.file();
    let mut given: Vec<u64> = std::thread::scope(|scope| {
        let writers: Vec<_> = (0..8)
            .map(|writer| {
                let file = &file;
                scope.spawn(move || {
                    let write = |note| {
                        let text = format!("Note {note} of writer {writer}.");
                        file.write(from_user(&text), at()).unwrap()
                    };
                    (0..5).map(write).collect::<Vec<u64>>()
                })
            })
            .collect();
        let numbers = writers.into_iter().map(|writer| writer.join().unwrap());
        numbers.flatten().collect()
    });

    given.sort_unstable();
    assert_eq!(given, (1..=40).collect::<Vec<u64>>());
    assert_eq!(numbers(&file.read().unwrap()).1, given);
}
