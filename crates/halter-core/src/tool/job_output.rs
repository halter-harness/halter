//! What a job prints: masked, saved to its files, and kept for the next time somebody asks.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::watch;

use crate::clock::Clock;
use crate::grant::Mask;
use crate::tool::job_file::{FileNews, JobFile, SavedOutput};
use crate::tool::kept_ends::{KeptEnds, Shown, whole_chars_end};
use crate::tool::output_file::{NotSaved, OutputFolder};
use crate::tool::recent_output::RecentOutput;
use crate::tool::shell::OutputSink;

/// How long an ended job waits for its last output to reach a slow disk.
const LAST_WRITES: Duration = Duration::from_secs(2);

/// The output of one job, for those who read it while the job goes on printing.
///
/// Clones read the same output. It can be read after the job has ended too.
#[derive(Debug, Clone)]
pub struct JobOutput {
    printed: Arc<watch::Sender<Printed>>,
}

/// What a job has printed so far.
#[derive(Debug, Default)]
struct Printed {
    /// What nobody has taken yet.
    unseen: KeptEnds,
    recent: RecentOutput,
    bytes: u64,
    /// How many of the bytes somebody has taken.
    seen: u64,
    saved: SavedOutput,
    incomplete: Option<Incomplete>,
}

/// Where a text is in what a job printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    /// In output that nobody had taken yet.
    New,
    /// Only in the last 1 MB that somebody had taken already.
    Earlier,
    /// In neither.
    Nowhere,
}

/// From when a job's file lacks some of its output, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incomplete {
    /// When the saving stopped.
    pub since: Timestamp,
    /// Why, in words for the model.
    pub why: String,
}

/// The output that a job printed since somebody last took it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unseen {
    /// All of it, or its first 8 KB when it is long.
    pub text: String,
    /// How many bytes are left out after `text`, or missing from the long lines in it when
    /// nothing else is left out.
    pub left_out: u64,
    /// How many more bytes are missing from long lines that are shown, each with a note there.
    pub in_long_lines: u64,
    /// The first lines of what is left out that name an error.
    pub error_lines: Vec<String>,
    /// Its last 8 KB, after what is left out. Empty when that is only in long lines, or nothing.
    pub end: String,
}

impl JobOutput {
    /// Takes what the job printed since the last call. Granted credentials in it are masked.
    ///
    /// The end of an output that could be the start of a credential is held back until the job
    /// prints more or ends.
    pub fn take_unseen(&self) -> Unseen {
        self.take_and_look(|_| ()).0
    }

    /// Takes the same, and says where `text` was just before.
    pub(crate) fn take_and_find(&self, text: &str) -> (Unseen, Found) {
        let (unseen, found) = self.take_and_look(|printed| {
            if printed.recent.holds_after(text, printed.seen) {
                Found::New
            } else if printed.recent.holds_after(text, 0) {
                Found::Earlier
            } else {
                Found::Nowhere
            }
        });
        (unseen, found.unwrap_or(Found::Nowhere))
    }

    /// Takes what nobody has taken yet, with what `look` sees at the same moment.
    fn take_and_look<T>(&self, look: impl FnOnce(&Printed) -> T) -> (Unseen, Option<T>) {
        let mut unseen = KeptEnds::default();
        let mut seen = None;
        self.printed.send_modify(|printed| {
            seen = Some(look(printed));
            unseen = std::mem::take(&mut printed.unseen);
            printed.seen = printed.bytes;
        });
        let Shown {
            text,
            left_out,
            in_long_lines,
            error_lines,
            end,
        } = unseen.shown_as_lines();
        let unseen = Unseen {
            text,
            left_out,
            in_long_lines,
            error_lines,
            end,
        };
        (unseen, seen)
    }

    /// How many bytes the job has printed, as they are shown.
    pub fn bytes(&self) -> u64 {
        self.printed.borrow().bytes
    }

    /// Which of the output the job's files hold.
    pub(crate) fn saved(&self) -> SavedOutput {
        self.printed.borrow().saved
    }

    /// From when the job's file is incomplete, or none while it has everything.
    pub fn incomplete(&self) -> Option<Incomplete> {
        self.printed.borrow().incomplete.clone()
    }

    /// Waits until the job has printed something that nobody has taken yet.
    pub async fn printed(&self) {
        let mut printed = self.printed.subscribe();
        // `self` holds the sender, so the wait cannot fail.
        let _ = printed.wait_for(|printed| !printed.unseen.is_empty()).await;
    }

    /// Waits until the job has printed `text` in output that nobody has taken yet. One that was
    /// printed more than 1 MB ago doesn't count.
    pub async fn printed_text(&self, text: &str) {
        let mut printed = self.printed.subscribe();
        let mut looked_through = printed.borrow().seen;
        loop {
            {
                let printed = printed.borrow_and_update();
                if printed.recent.holds_after(text, looked_through) {
                    return;
                }
                looked_through = printed.bytes;
            }
            // `self` holds the sender, so the wait cannot fail.
            let _ = printed.changed().await;
        }
    }
}

/// Where a running job's output goes.
pub(crate) struct JobPrinter<C> {
    mask: Mask,
    output: JobOutput,
    /// The start of a character whose other bytes have not arrived.
    partial: Vec<u8>,
    file: Option<JobFile>,
    /// Whether bytes were lost on the way to the file.
    lost: bool,
    clock: C,
}

impl<C: Clock + Clone + 'static> JobPrinter<C> {
    /// The place for the output of the job with the number `job`, with the values of `mask` hidden
    /// and its files in `folder`.
    pub(crate) fn new(job: u32, folder: OutputFolder, mask: Mask, clock: C) -> JobPrinter<C> {
        let output = JobOutput {
            printed: Arc::new(watch::Sender::new(Printed::default())),
        };
        let (told, stamp) = (output.clone(), clock.clone());
        let file = JobFile::start(folder, job, move |news| match news {
            FileNews::Saved(saved) => told.printed.send_modify(|printed| printed.saved = saved),
            FileNews::Ended(why) => told.stops_saving(&why, &stamp),
        });
        if let Err(error) = &file {
            output.stops_saving(&NotSaved::WriteFailed(error.to_string()), &clock);
        }
        JobPrinter {
            mask,
            output,
            partial: Vec::new(),
            file: file.ok(),
            lost: false,
            clock,
        }
    }

    /// The output, for those who read it.
    pub(crate) fn output(&self) -> JobOutput {
        self.output.clone()
    }

    /// Lets the readers see `bytes`, up to the last whole character.
    fn show(&mut self, bytes: &[u8]) {
        self.partial.extend_from_slice(bytes);
        let end = whole_chars_end(&self.partial);
        self.output.take(&self.partial[..end]);
        self.partial.drain(..end);
    }

    /// Ends the output: passes on what was held back, and waits for the files.
    pub(crate) async fn finish(mut self) {
        let held = self.mask.end();
        self.partial.extend_from_slice(&held);
        self.output.take(&self.partial);
        let Some(file) = self.file.take() else {
            return;
        };
        let written = async {
            if !held.is_empty() {
                file.push(held).await;
            }
            file.finish().await;
        };
        let in_time = tokio::select! {
            biased;
            () = written => true,
            () = self.clock.sleep(LAST_WRITES) => false,
        };
        if self.lost || !in_time {
            self.output
                .stops_saving(&NotSaved::DiskTooSlow, &self.clock);
        }
    }
}

impl JobOutput {
    fn take(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.printed.send_modify(|printed| {
            printed.unseen.push(bytes);
            printed.recent.push(bytes);
            printed.bytes += bytes.len() as u64;
        });
    }

    /// Notes why the file has nothing from now on. The first reason stays.
    fn stops_saving(&self, why: &NotSaved, clock: &impl Clock) {
        let now = clock.now();
        self.printed.send_modify(|printed| {
            printed.incomplete.get_or_insert_with(|| Incomplete {
                since: now,
                why: why.reason().to_owned(),
            });
        });
    }
}

impl<C: Clock + Clone + 'static> OutputSink for JobPrinter<C> {
    async fn push(&mut self, bytes: &[u8]) {
        let shown = self.mask.push(bytes);
        self.show(&shown);
        if let Some(file) = &self.file
            && !shown.is_empty()
        {
            // The job's end can drop this wait, and the bytes with it.
            self.lost = true;
            file.push(shown).await;
            self.lost = false;
        }
    }

    fn push_last(&mut self, bytes: &[u8]) {
        let shown = self.mask.push(bytes);
        self.show(&shown);
        // The files are behind already, or the rest would not have been left in the pipe.
        self.lost |= !shown.is_empty();
    }

    fn note_read_error(&mut self, error: &io::Error) {
        let note = format!("\n[the rest of the output could not be read: {error}]");
        self.output.take(note.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use tokio::sync::{mpsc, oneshot};

    use super::*;
    use crate::clock::ManualClock;
    use crate::grant::mask_for;
    use crate::sandbox::pause_pipes::pause_pipes;
    use crate::tool::output_file::OutputLimits;
    use crate::tool::shell::Shell;

    /// A session folder, removed when the test ends.
    struct Session(PathBuf);

    impl Session {
        fn new() -> Session {
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("halter-job-output-{}-{count}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            fs::create_dir_all(&folder).unwrap();
            Session(folder)
        }

        /// What the file `name` holds, or none when there is no such file.
        fn file(&self, name: &str) -> Option<String> {
            fs::read_to_string(self.0.join("outputs").join(name)).ok()
        }

        fn printer(&self, limits: OutputLimits) -> JobPrinter<ManualClock> {
            let folder = OutputFolder::new(&self.0, limits);
            JobPrinter::new(1, folder, Mask::default(), clock())
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // A folder left in the temporary folder is harmless.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn clock() -> ManualClock {
        ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap())
    }

    fn limits(per_call: u64, per_session: u64) -> OutputLimits {
        OutputLimits {
            per_call,
            per_session,
        }
    }

    #[tokio::test]
    async fn a_credential_is_hidden_in_what_is_taken_and_in_the_file() {
        const TOKEN: &str = "made-up-ci-token-0123456789";
        let session = Session::new();
        let folder = OutputFolder::new(&session.0, OutputLimits::DEFAULT);
        let current = [(OsString::from("CI_TOKEN"), OsString::from(TOKEN))];
        let mask = mask_for(&["CI_TOKEN".to_owned()], &current);
        let mut printer = JobPrinter::new(1, folder, mask, clock());
        let output = printer.output();

        printer
            .push(format!("key {}", &TOKEN[..9]).as_bytes())
            .await;
        let first = output.take_unseen().text;
        printer.push(&TOKEN.as_bytes()[9..]).await;
        printer.push(b" and made").await;
        let second = output.take_unseen().text;
        printer.finish().await;

        assert_eq!(first, "key ");
        assert_eq!(second, "[CI_TOKEN] and ");
        assert_eq!(output.take_unseen().text, "made");
        let file = session.file("job-1.txt").unwrap();
        assert_eq!(file, "key [CI_TOKEN] and made");
        assert_eq!(output.bytes(), file.len() as u64);
        assert_eq!(output.incomplete(), None);
    }

    fn holds(has_older: bool, start_is_gone: bool) -> SavedOutput {
        SavedOutput {
            has_older,
            start_is_gone,
        }
    }

    #[tokio::test]
    async fn a_text_is_looked_for_in_what_is_taken_and_in_what_was_taken_before() {
        let session = Session::new();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        let output = printer.output();
        printer.push(b"rea").await;
        let (unseen, found) = output.take_and_find("ready");
        assert_eq!((&*unseen.text, found), ("rea", Found::Nowhere));
        printer.push(b"dy").await;
        let (unseen, found) = output.take_and_find("ready");
        assert_eq!((&*unseen.text, found), ("dy", Found::New));
        let (unseen, found) = output.take_and_find("ready");
        assert_eq!((&*unseen.text, found), ("", Found::Earlier));
        printer.finish().await;
    }

    #[tokio::test]
    async fn a_full_file_takes_the_place_of_the_older_one_and_a_new_one_begins() {
        let session = Session::new();
        // The room is for the two files that are there at a time, and not for a third.
        let mut printer = session.printer(limits(10, 20));
        for piece in ["0123", "456789abc", "defghij", "KLMNOPQRST", "u"] {
            printer.push(piece.as_bytes()).await;
        }
        let output = printer.output();
        printer.finish().await;

        assert_eq!(output.incomplete(), None);
        assert_eq!(session.file("job-1.not-saved.txt"), None);
        assert_eq!(output.saved(), holds(true, true));
        assert_eq!(session.file("job-1.old.txt").unwrap(), "KLMNOPQRST");
        assert_eq!(session.file("job-1.txt").unwrap(), "u");
    }

    #[tokio::test]
    async fn the_newest_output_keeps_its_name_when_no_new_file_can_begin() {
        let session = Session::new();
        let mut printer = session.printer(limits(4, 4));
        let output = printer.output();
        printer.push(b"1234").await;
        printer.push(b"5").await;
        printer.finish().await;

        assert_eq!(session.file("job-1.txt").unwrap(), "1234");
        assert_eq!(session.file("job-1.old.txt"), None);
        assert_eq!(output.saved(), holds(false, false));
        assert!(output.incomplete().is_some());
    }

    #[tokio::test]
    async fn both_files_keep_their_names_when_the_newest_one_can_take_no_more() {
        let session = Session::new();
        let mut printer = session.printer(limits(4, 6));
        let output = printer.output();
        for piece in ["1234", "56", "7"] {
            printer.push(piece.as_bytes()).await;
        }
        printer.finish().await;

        assert_eq!(output.saved(), holds(true, false));
        assert_eq!(session.file("job-1.txt").unwrap(), "56");
        assert_eq!(session.file("job-1.old.txt").unwrap(), "1234");
    }

    #[tokio::test]
    async fn a_job_prints_on_when_the_session_has_no_room_for_its_file() {
        let session = Session::new();
        let mut printer = session.printer(limits(100, 5));
        let output = printer.output();
        for piece in ["1234", "56", "7"] {
            printer.push(piece.as_bytes()).await;
        }
        printer.finish().await;

        assert_eq!(output.take_unseen().text, "1234567");
        assert_eq!(session.file("job-1.txt").unwrap(), "1234");
        let incomplete = output.incomplete().unwrap();
        assert_eq!(incomplete.since, clock().now());
        assert_eq!(
            incomplete.why,
            "the session's limit for saved output is reached"
        );
        assert_eq!(session.file("job-1.not-saved.txt").unwrap(), incomplete.why);
    }

    #[tokio::test]
    async fn a_file_that_is_there_already_is_left_alone() {
        let session = Session::new();
        fs::create_dir(session.0.join("outputs")).unwrap();
        fs::write(session.0.join("outputs/job-1.txt"), "not the job's").unwrap();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        printer.push(b"new").await;
        let output = printer.output();
        printer.finish().await;

        assert_eq!(session.file("job-1.txt").unwrap(), "not the job's");
        assert!(output.incomplete().unwrap().why.contains("exists"));
    }

    #[tokio::test]
    async fn output_dropped_on_its_way_to_the_file_is_told_of() {
        let session = Session::new();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        let output = printer.output();
        // Nothing takes from this queue, so the second piece waits until it is dropped.
        let (queue, _pieces) = mpsc::channel(1);
        let (_, ended) = oneshot::channel();
        printer.file = Some(JobFile { queue, ended });
        printer.push(b"first ").await;
        tokio::select! {
            biased;
            () = printer.push(b"second") => panic!("the queue has room for one piece"),
            () = std::future::ready(()) => {}
        }
        printer.finish().await;

        assert_eq!(output.take_unseen().text, "first second");
        assert_eq!(
            output.incomplete().unwrap().why,
            "the disk could not keep up with the output"
        );
    }

    #[tokio::test]
    async fn the_last_words_of_a_job_are_read_while_the_disk_hangs() {
        let session = Session::new();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        let (time, output) = (printer.clock.clone(), printer.output());
        // Nothing takes from this queue, so the second read of the pipe waits.
        let (queue, _pieces) = mpsc::channel(1);
        let (_, ended) = oneshot::channel();
        printer.file = Some(JobFile { queue, ended });
        let folder = OutputFolder::new(&session.0, OutputLimits::DEFAULT);
        let mut shell = Shell::new(session.0.clone(), Vec::new(), folder);
        // More than two reads and less than a pipe holds.
        let command = "printf '7\\n%.0s' {1..7500}; echo a fatal one; \
            printf '7\\n%.0s' {1..7500}; echo the error";

        let drained = time.advance_through_sleep(Duration::from_millis(250));
        let pause = pause_pipes().map(|(_, inside)| inside);
        let run = shell.run_job(command, &time, std::future::pending(), pause, &mut printer);
        tokio::join!(run, drained);
        printer.finish().await;

        let unseen = output.take_unseen();
        assert!(unseen.end.ends_with("7\nthe error\n"), "{unseen:?}");
        assert_eq!(unseen.error_lines, ["a fatal one"]);
        assert_eq!(output.take_unseen().error_lines, [] as [String; 0]);
        assert_eq!(output.bytes(), 2 * 15_000 + 12 + 10);
        assert!(output.incomplete().is_some());
    }

    #[tokio::test]
    async fn last_words_that_the_file_does_not_get_make_it_incomplete() {
        for (last, whole) in [("", true), ("the error\n", false)] {
            let session = Session::new();
            let mut printer = session.printer(OutputLimits::DEFAULT);
            let output = printer.output();
            printer.push(b"up\n").await;
            printer.push_last(last.as_bytes());
            printer.finish().await;
            assert_eq!(output.take_unseen().text, format!("up\n{last}"));
            assert_eq!(output.incomplete().is_none(), whole, "{last:?}");
        }
    }

    #[tokio::test]
    async fn a_character_that_arrives_in_two_parts_is_shown_whole() {
        let session = Session::new();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        let output = printer.output();
        printer.push(b"caf\xC3").await;
        assert_eq!(output.take_unseen().text, "caf");
        printer.push(b"\xA9 \xE2\x82").await;
        assert_eq!(output.take_unseen().text, "\u{e9} ");
        printer.finish().await;
        // The rest of the last one never came.
        assert_eq!(output.take_unseen().text, "\u{fffd}");
        assert_eq!(output.bytes(), 8);
    }

    #[tokio::test]
    async fn a_disk_that_hangs_holds_up_the_end_for_two_seconds() {
        let session = Session::new();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        let (time, output) = (printer.clock.clone(), printer.output());
        let (queue, _pieces) = mpsc::channel(1);
        let (_end, ended) = oneshot::channel();
        printer.file = Some(JobFile { queue, ended });

        tokio::join!(printer.finish(), time.advance_through_sleep(LAST_WRITES));

        assert!(output.incomplete().is_some());
    }

    #[tokio::test]
    async fn whoever_waits_hears_of_new_output_and_not_of_what_was_taken() {
        let session = Session::new();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        let output = printer.output();
        printer.push(b"old").await;
        output.printed().await;
        output.take_unseen();
        let waited = tokio::select! {
            biased;
            () = output.printed() => false,
            () = tokio::task::yield_now() => true,
        };
        assert!(waited, "nothing new was printed");
        tokio::join!(output.printed(), printer.push(b"new"));
        assert_eq!(output.take_unseen().text, "new");
        printer.finish().await;
    }

    #[tokio::test]
    async fn a_long_output_keeps_its_start_and_its_end() {
        let session = Session::new();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        printer.push(&vec![b'a'; 10_000]).await;
        printer.push(&vec![b'b'; 10_000]).await;
        let unseen = printer.output().take_unseen();
        assert_eq!(unseen.text, "a".repeat(8192));
        assert_eq!(unseen.end, "b".repeat(8192));
        assert_eq!(unseen.left_out, 20_000 - 2 * 8192);
        printer.finish().await;
    }

    #[tokio::test]
    async fn a_very_long_line_does_not_hide_the_others() {
        let session = Session::new();
        let mut printer = session.printer(OutputLimits::DEFAULT);
        let line = "x".repeat(20_000);
        printer
            .push(format!("before\n{line}\nafter\n").as_bytes())
            .await;
        let unseen = printer.output().take_unseen();
        assert!(unseen.text.starts_with("before\nxxx"), "{unseen:?}");
        assert!(unseen.text.ends_with("xxx\nafter\n"), "{unseen:?}");
        assert_eq!((unseen.left_out, unseen.end.as_str()), (18_500, ""));
        printer.finish().await;
    }
}
