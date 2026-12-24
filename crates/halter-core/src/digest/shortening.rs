//! Shortens digests once they take too much of a session's limit, the oldest first.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Deserializer;

use super::what_ran::{CHANGED, NOT_SAVED, ONLY_SHOWN, edited_file, is_quiet, worked};
use super::{
    FILES_LINE, INDENT, LIST_HEADING, NO_NOTES, NOTES_HEADING, SOME_FILES_LINE, STOOD_HEADING,
};
use crate::compacted_view::digests_in_view;
use crate::event::{Entry, Line, ShortenedDigest};
use crate::past_calls::{PastCall, past_calls};
use crate::request_estimate::BYTES_PER_TOKEN;

/// All digests together take at most one part in this many of the limit.
const MOST_PART: u64 = 5;

/// Once they take more, they are shortened to one part in this many, so that the compactions after
/// it can leave them as they are and the provider reads them from its cache.
const SHORTENED_PART: u64 = 10;

/// One step on the way from a whole digest to a single line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The commands and views that worked, with no change known of, become a count.
    CountQuietCalls,
    /// The model's notes go.
    LeaveOutNotes,
    /// The calls that worked and changed a file are listed under that file.
    GroupByFile,
    /// What the model said and what failed calls answered go.
    KeepOnlyEndings,
    /// All but the numbers of the lines and the calls goes.
    KeepOneLine,
}

/// The steps for an older digest, in order.
const OLDER_STEPS: [Step; 5] = [
    Step::CountQuietCalls,
    Step::LeaveOutNotes,
    Step::GroupByFile,
    Step::KeepOnlyEndings,
    Step::KeepOneLine,
];

/// The steps for the digest that has just been written. Its notes stay longer, since nothing newer
/// says what comes next.
const NEWEST_STEPS: [Step; 5] = [
    Step::CountQuietCalls,
    Step::GroupByFile,
    Step::KeepOnlyEndings,
    Step::LeaveOutNotes,
    Step::KeepOneLine,
];

/// A digest and the lines of the record that it is about.
struct Written<'a> {
    /// Its number in the session, from 1.
    number: usize,
    after_seq: u64,
    through_seq: u64,
    /// As it stands in the line of its compaction, which can have shortened it already.
    whole: &'a str,
    /// As the model reads it.
    now: String,
}

/// Shortens what has to be once `newest`, the digest of the lines up to `through_seq`, joins the
/// digests on `path`. Gives that digest, and each older one that got a shorter text.
///
/// All digests together may take a fifth of `limit` tokens. Over that, the older ones are shortened
/// to a tenth: each of them goes one step, the oldest first, before any goes on to the next step. The
/// newest one is shortened only if they still take more than a fifth after the last step.
pub(crate) fn fitting(
    path: &[&Line],
    limit: u64,
    newest: String,
    through_seq: u64,
) -> (String, Vec<ShortenedDigest>) {
    let in_view = digests_in_view(path);
    let size: usize = in_view.values().map(|digest| digest.len()).sum();
    let mut size = size + newest.len();
    let most = |part: u64| usize::try_from(limit * BYTES_PER_TOKEN / part).unwrap_or(usize::MAX);
    if size <= most(MOST_PART) {
        return (newest, Vec::new());
    }

    let record = Stretches::of(path);
    let mut older: Vec<(u64, Written<'_>)> = Vec::new();
    for line in path {
        if let Entry::Compacted {
            through_seq,
            digest,
            ..
        } = &line.entry
        {
            let written = Written {
                number: older.len() + 1,
                after_seq: older.last().map_or(0, |(_, before)| before.through_seq),
                through_seq: *through_seq,
                whole: digest,
                now: in_view[&line.seq].to_owned(),
            };
            older.push((line.seq, written));
        }
    }
    let mut shortened = BTreeSet::new();
    for steps in 1..=OLDER_STEPS.len() {
        for (seq, digest) in &mut older {
            if size > most(SHORTENED_PART) {
                let saved = record.shorten(digest, &OLDER_STEPS[..steps]);
                size -= saved;
                if saved > 0 {
                    shortened.insert(*seq);
                }
            }
        }
    }
    let mut last = Written {
        number: older.len() + 1,
        after_seq: older.last().map_or(0, |(_, before)| before.through_seq),
        through_seq,
        whole: &newest,
        now: newest.clone(),
    };
    for steps in 1..=NEWEST_STEPS.len() {
        if size > most(MOST_PART) {
            size -= record.shorten(&mut last, &NEWEST_STEPS[..steps]);
        }
    }
    let changed = older.into_iter().filter(|(seq, _)| shortened.contains(seq));
    let changed = changed.map(|(seq, digest)| ShortenedDigest {
        seq,
        digest: digest.now,
    });
    (last.now, changed.collect())
}

/// What the record says of the lines that digests are about.
struct Stretches<'a> {
    path: &'a [&'a Line],
    /// The calls by the `seq` of their results.
    calls: BTreeMap<u64, PastCall<'a>>,
}

impl<'a> Stretches<'a> {
    fn of(path: &'a [&'a Line]) -> Stretches<'a> {
        Stretches {
            path,
            calls: past_calls(path),
        }
    }

    /// Takes these steps from the text of its own compaction on, and gives how many bytes shorter that is than
    /// what the model reads now. A text that would be longer changes nothing.
    fn shorten(&self, digest: &mut Written<'_>, steps: &[Step]) -> usize {
        let shorter = if steps.contains(&Step::KeepOneLine) {
            self.one_line(digest)
        } else {
            let Some(mut parts) = Parts::of(digest.whole) else {
                return 0;
            };
            for step in steps {
                self.take(*step, &mut parts, digest);
            }
            parts.text(digest.number)
        };
        let saved = digest.now.len().saturating_sub(shorter.len());
        if saved > 0 {
            digest.now = shorter;
        }
        saved
    }

    fn calls_of(&self, digest: &Written<'_>) -> impl Iterator<Item = &PastCall<'a>> {
        self.calls
            .range(digest.after_seq + 1..=digest.through_seq)
            .map(|(_, call)| call)
    }

    fn one_line(&self, digest: &Written<'_>) -> String {
        let first = self.path.iter().map(|line| line.seq);
        let first = first.filter(|seq| *seq > digest.after_seq).min();
        let calls = self.calls_of(digest).count();
        let not_worked = self.calls_of(digest).filter(|call| !worked(call)).count();
        format!(
            "Digest {}, shortened to this line: #{} to #{}, {}, of which {not_worked} did not \
             work.\n",
            digest.number,
            first.unwrap_or(digest.through_seq),
            digest.through_seq,
            counted(calls),
        )
    }

    fn take(&self, step: Step, parts: &mut Parts<'_>, digest: &Written<'_>) {
        let calls = self.calls_of(digest);
        let calls: BTreeMap<u64, &PastCall<'_>> = calls.map(|call| (call.number, call)).collect();
        match step {
            Step::CountQuietCalls => parts.count_quiet_calls(&calls),
            Step::LeaveOutNotes => {
                if parts.notes.starts_with(NOTES_HEADING) {
                    NOTES_LEFT_OUT.clone_into(&mut parts.notes);
                }
            }
            Step::GroupByFile => parts.group_by_file(&calls, |call| edited_file(self.path, call)),
            Step::KeepOnlyEndings => {
                let replies = self.path.iter().filter(|line| {
                    line.seq > digest.after_seq
                        && matches!(line.entry, Entry::AssistantMessage { .. })
                });
                parts.keep_only_endings(&replies.map(|line| line.seq).collect());
            }
            // Nothing of the parts is in that line.
            Step::KeepOneLine => {}
        }
    }
}

/// What stands in place of the notes once they are gone.
const NOTES_LEFT_OUT: &str = "The model's notes on these turns are left out.\n";

/// What the count of the calls that aren't listed stands between.
const NOT_LISTED: &str = "Not listed: ";
const NOT_LISTED_WORKED: &str = " that worked, with no file known to have changed.\n";

/// What the files come after once calls are listed under them.
const BY_FILE_HEADING: &str = "Files that calls that worked have changed\n";

/// What the list says once replies and output are gone.
const ONLY_ENDINGS: &str =
    "What you said in between is left out, and so is what the calls that failed answered.\n";

/// A digest taken apart, as `digest` puts it together.
struct Parts<'a> {
    /// The first line, after the number.
    opening: &'a str,
    /// Whether a call said that no file of its number holds its result.
    lacks_a_file: bool,
    items: Vec<Item<'a>>,
    /// How many calls the list only counts.
    quiet: usize,
    /// The numbers of the calls that are listed under a file they changed.
    by_file: BTreeMap<String, Vec<u64>>,
    has_only_endings: bool,
    /// Where things stood, with its heading. Empty when the digest has no such part.
    stood: String,
    /// The notes with their heading.
    notes: String,
}

/// One line of the list, and what is set in below it.
struct Item<'a> {
    number: u64,
    line: &'a str,
    below: Vec<&'a str>,
}

impl<'a> Item<'a> {
    /// The names of the files that a call is known to have changed, as the list has them.
    fn changed(&self) -> Option<&'a str> {
        let first = self.below.first()?;
        first.strip_prefix(INDENT)?.strip_prefix(CHANGED)
    }
}

impl<'a> Parts<'a> {
    /// Takes a digest apart, one that was shortened before too, or gives none for a text that is put
    /// together another way, as another version of Halter may have done.
    ///
    /// Only Halter's own lines start at the left edge, so no text of a command's or the model's can
    /// pass for a heading here.
    fn of(whole: &'a str) -> Option<Parts<'a>> {
        enum In {
            Opening,
            List,
            Files,
            Stood,
            Notes,
        }
        let mut lines = whole.lines();
        let (_, opening) = lines.next()?.strip_prefix("Digest ")?.split_once(". ")?;
        let mut parts = Parts {
            opening,
            lacks_a_file: false,
            items: Vec::new(),
            quiet: 0,
            by_file: BTreeMap::new(),
            has_only_endings: false,
            stood: String::new(),
            notes: String::new(),
        };
        let mut place = In::Opening;
        for line in lines {
            if line == LIST_HEADING {
                place = In::List;
                continue;
            }
            if line == BY_FILE_HEADING.trim_end() {
                place = In::Files;
                continue;
            }
            let is_notes = [NO_NOTES, NOTES_LEFT_OUT.trim_end()].contains(&line);
            if line.starts_with(STOOD_HEADING) {
                place = In::Stood;
            } else if is_notes || line.starts_with(NOTES_HEADING) {
                place = In::Notes;
            }
            match place {
                In::Opening | In::Files if line.is_empty() => {}
                In::Opening => return None,
                In::List => match line.strip_prefix('#') {
                    Some(rest) => {
                        let number = rest.split(' ').next()?.parse().ok()?;
                        let below = Vec::new();
                        parts.items.push(Item {
                            number,
                            line,
                            below,
                        });
                    }
                    None => parts.take_below(line)?,
                },
                In::Files => {
                    let (file, numbers) = line.rsplit_once(": ")?;
                    let numbers = numbers.split(", ");
                    let numbers = numbers.map(|number| number.strip_prefix('#')?.parse().ok());
                    let numbers = numbers.collect::<Option<_>>()?;
                    parts.by_file.insert(file.to_owned(), numbers);
                }
                In::Stood => {
                    parts.stood.push_str(line);
                    parts.stood.push('\n');
                }
                In::Notes => {
                    parts.notes.push_str(line);
                    parts.notes.push('\n');
                }
            }
        }
        // The empty lines between two parts belong to neither.
        if let Some(last) = parts.items.last_mut() {
            while last.below.last().is_some_and(|line| line.is_empty()) {
                last.below.pop();
            }
        }
        if parts.stood.ends_with("\n\n") {
            parts.stood.pop();
        }
        Some(parts)
    }

    /// Takes a line of the list that has no number of its own.
    fn take_below(&mut self, line: &'a str) -> Option<()> {
        if let Some(item) = self.items.last_mut() {
            let said = line.strip_prefix(INDENT).unwrap_or_default();
            self.lacks_a_file |= said == NOT_SAVED || said.starts_with(ONLY_SHOWN);
            item.below.push(line);
        } else if let Some(calls) = line.strip_prefix(NOT_LISTED) {
            self.quiet = calls.split(' ').next()?.parse().ok()?;
        } else if line == ONLY_ENDINGS.trim_end() {
            self.has_only_endings = true;
        } else if !line.is_empty() {
            return None;
        }
        Some(())
    }

    fn count_quiet_calls(&mut self, calls: &BTreeMap<u64, &PastCall<'_>>) {
        let before = self.items.len();
        self.items.retain(|item| {
            let call = calls.get(&item.number);
            item.changed().is_some() || !call.is_some_and(|call| is_quiet(call))
        });
        self.quiet += before - self.items.len();
    }

    /// `edited` gives the file that a call edited, if that is what it did.
    fn group_by_file(
        &mut self,
        calls: &BTreeMap<u64, &PastCall<'_>>,
        edited: impl Fn(&PastCall<'_>) -> Option<String>,
    ) {
        for item in std::mem::take(&mut self.items) {
            let call = calls.get(&item.number).filter(|call| worked(call));
            let edited = call.and_then(|call| edited(call));
            let changed = call.and_then(|_| item.changed()).unwrap_or_default();
            let files: BTreeSet<String> = edited.into_iter().chain(file_names(changed)).collect();
            if files.is_empty() {
                self.items.push(item);
                continue;
            }
            for file in files {
                self.by_file.entry(file).or_default().push(item.number);
            }
        }
    }

    fn keep_only_endings(&mut self, replies: &BTreeSet<u64>) {
        self.items.retain(|item| !replies.contains(&item.number));
        for item in &mut self.items {
            let keeps = usize::from(item.changed().is_some());
            item.below.truncate(keeps);
        }
        self.has_only_endings = true;
    }

    /// The text of the digest with this number, now that it is shorter.
    fn text(&self, number: usize) -> String {
        let files_line = if self.lacks_a_file {
            SOME_FILES_LINE
        } else {
            FILES_LINE
        };
        let opening = self.opening.replace(FILES_LINE, files_line);
        let mut text = format!("Digest {number}, shortened. {opening}\n");
        let mut list = String::new();
        if self.quiet > 0 {
            let calls = counted(self.quiet);
            list.push_str(NOT_LISTED);
            list.push_str(&calls);
            list.push_str(NOT_LISTED_WORKED);
        }
        if self.has_only_endings {
            list.push_str(ONLY_ENDINGS);
        }
        for item in &self.items {
            for line in [item.line].iter().chain(&item.below) {
                list.push_str(line);
                list.push('\n');
            }
        }
        if !list.is_empty() {
            list.insert_str(0, &format!("{LIST_HEADING}\n"));
        }
        let by_file = self.by_file.iter().map(|(file, numbers)| {
            let numbers: Vec<String> = numbers.iter().map(|number| format!("#{number}")).collect();
            format!("{file}: {}\n", numbers.join(", "))
        });
        let mut by_file: String = by_file.collect();
        if !by_file.is_empty() {
            by_file.insert_str(0, BY_FILE_HEADING);
        }
        for part in [&list, &by_file, &self.stood, &self.notes] {
            if !part.is_empty() {
                text.push('\n');
                text.push_str(part);
            }
        }
        text
    }
}

/// The names in what the list says a call changed. Each is quoted. A list that was cut ends with how
/// many more there were.
fn file_names(changed: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = changed;
    while rest.starts_with('"') {
        let mut name = Deserializer::from_str(rest).into_iter::<String>();
        if !matches!(name.next(), Some(Ok(_))) {
            break;
        }
        let (quoted, after) = rest.split_at(name.byte_offset());
        names.push(quoted.to_owned());
        rest = after.strip_prefix(", ").unwrap_or(after);
    }
    if !rest.is_empty() {
        names.push("Files that are not named here".to_owned());
    }
    names
}

fn counted(calls: usize) -> String {
    let noun = if calls == 1 { "call" } else { "calls" };
    format!("{calls} {noun}")
}
