//! Writes what a session changed in the workspace as one text for another model to read.

use std::collections::BTreeSet;
use std::mem;

use jiff::Timestamp;
use similar::TextDiff;

use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::grant::Mask;
use crate::outside_actions::outside_reach;
use crate::receipt::FilesUntouched;
use crate::rewind::differences::{
    FileContents, FileDifference, FileDifferences, HeldFile, differences,
};
use crate::rewind::{PlannedFiles, RewoundSession, by_calls};
use crate::workspace_path::WorkspacePath;

/// The most bytes of the diffs together. At 4 bytes for a token, as every estimate here counts, that
/// is 40,000 tokens.
const MOST_BYTES: usize = 160_000;

/// The most lines of a file that are compared, without those at its start and its end that are the
/// same on both sides. More take seconds.
pub(super) const MOST_COMPARED_LINES: usize = 10_000;

/// How many unchanged lines stand around each change.
const CONTEXT_LINES: usize = 3;

/// The most paths that are named without what changed in them.
const MOST_NAMED: usize = 100;

/// What stands for the diff of a file that doesn't fit.
const TOO_LONG: &str = "(changed, and the diff is too long to show)\n";

/// The name of the files that hold a folder's ignore rules.
const IGNORE_FILE: &str = ".gitignore";

/// What there is to tell of the work, with every name masked.
#[derive(Default)]
struct Work {
    files: FileDifferences,
    /// The paths that changed and that Halter can't tell the session's changes of.
    not_told_apart: Vec<String>,
    /// The paths that changed below an ignore file that lost a rule.
    may_have_been_ignored: Vec<String>,
    /// How many paths changed that the project ignores.
    ignored: usize,
    /// How many calls ran without a snapshot on both sides.
    calls_without_snapshot: u32,
    /// The places that no snapshot covers.
    not_covered: Vec<String>,
}

impl RewoundSession<'_> {
    /// What the session changed since it began, up to the snapshot `now`, which was `taken` then, or
    /// up to why that one failed: a diff of each file, then the names of those that Halter can't tell
    /// the session's changes of, and what no snapshot covers. `now` is none when the session takes no
    /// checkpoints, and this fails.
    ///
    /// A project keeps its keys in files that it ignores, and a snapshot holds the small ones. So what
    /// an ignore rule names now is left out. Where the session took a rule out of an `.gitignore`, or
    /// removed that file, what changed below it is only named. A credential that the session's sandbox
    /// hides is hidden here too.
    pub(crate) async fn work_diff(
        self,
        now: Option<Result<String, CheckpointFailure>>,
        taken: Timestamp,
        clock: &impl Clock,
    ) -> Result<String, FilesUntouched> {
        let store_failed = |failure| FilesUntouched::StoreFailed { failure };
        let mut planned = self.plan_to_the_start(now, taken, clock).await?;
        let ignored = leave_out_ignored(&mut planned, clock).await;
        let ignored = ignored.map_err(store_failed)?;
        let unruled = folders_with_a_lost_rule(&mut planned, clock).await;
        let unruled = unruled.map_err(store_failed)?;
        let name = |path: &WorkspacePath| self.mask.text(&path.to_string());
        let below_one = |path: &WorkspacePath| {
            path.name() != IGNORE_FILE
                && unruled
                    .iter()
                    .any(|folder| folder.as_ref().is_none_or(|folder| path.is_in(folder)))
        };
        let plan = &mut planned.plan;
        let withheld = plan.restore.extract_if(.., |path| below_one(&path.path));
        let may_have_been_ignored = withheld.map(|path| name(&path.path)).collect();
        let calls = outside_reach(self.lines, 0, self.workspace).calls;
        let not_covered = by_calls(calls, plan.not_tracked.clone());
        let not_covered = [
            not_covered.nested_repositories,
            not_covered.changed_large_files,
            not_covered.unreadable_files,
            not_covered.not_known,
        ];
        let files = differences(&planned, self.mask, clock).await;
        Ok(text(&Work {
            files: files.map_err(store_failed)?,
            not_told_apart: planned
                .plan
                .left_alone
                .iter()
                .map(|(path, _)| name(path))
                .collect(),
            may_have_been_ignored,
            ignored,
            calls_without_snapshot: planned.plan.calls_without_checkpoint,
            not_covered: not_covered
                .iter()
                .flatten()
                .map(|path| self.mask.text(path))
                .collect(),
        }))
    }
}

/// Takes the paths out of the plan that an ignore rule names now, and returns how many there were.
async fn leave_out_ignored(
    PlannedFiles { plan, jobs }: &mut PlannedFiles,
    clock: &impl Clock,
) -> Result<usize, CheckpointFailure> {
    let restored = plan.restore.iter().map(|path| &path.path);
    let paths: Vec<WorkspacePath> = restored
        .chain(plan.left_alone.iter().map(|(path, _)| path))
        .cloned()
        .collect();
    if paths.is_empty() {
        return Ok(0);
    }
    let ignored = jobs.are_ignored(&paths, clock).await?;
    let mut answers = ignored.iter();
    plan.restore.retain(|_| answers.next() == Some(&false));
    plan.left_alone.retain(|_| answers.next() == Some(&false));
    Ok(ignored.iter().filter(|is_ignored| **is_ignored).count())
}

/// The folders whose ignore file may name less than when the session began. None stands for the
/// workspace itself.
async fn folders_with_a_lost_rule(
    planned: &mut PlannedFiles,
    clock: &impl Clock,
) -> Result<Vec<Option<WorkspacePath>>, CheckpointFailure> {
    let all = mem::take(&mut planned.plan.restore);
    let (ignore_files, others): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|path| path.path.name() == IGNORE_FILE);
    planned.plan.restore = ignore_files;
    // Nothing of these is told, so nothing is masked, and a masked rule would look changed.
    let read = differences(planned, &Mask::default(), clock).await?;
    let plan = &mut planned.plan;
    let keeps_them = |path: &WorkspacePath| {
        let name = path.to_string();
        let mut files = read.files.iter();
        files.any(|file| file.path == name && keeps_its_rules(file))
    };
    let changed = plan.restore.iter().map(|path| &path.path);
    let lost = changed.filter(|path| !keeps_them(path));
    let not_told_apart = plan.left_alone.iter().map(|(path, _)| path);
    let lost = lost.chain(not_told_apart.filter(|path| path.name() == IGNORE_FILE));
    let folders = lost.map(WorkspacePath::folder).collect();
    plan.restore.extend(others);
    Ok(folders)
}

/// Whether the ignore file still names all it named then: each rule is there, in the same order, and
/// none was added that takes a path back in.
fn keeps_its_rules(file: &FileDifference) -> bool {
    let (Some(then), Some(now)) = (rules(file.then.as_ref()), rules(file.now.as_ref())) else {
        return false;
    };
    let mut kept = then.into_iter().peekable();
    for rule in now {
        if kept.next_if_eq(&rule).is_none() && rule.starts_with('!') {
            return false;
        }
    }
    kept.peek().is_none()
}

/// The rules in an ignore file, or none when they can't be read.
fn rules(held: Option<&HeldFile>) -> Option<Vec<&str>> {
    match held {
        None => Some(Vec::new()),
        Some(HeldFile::File {
            contents: FileContents::Text(text),
            ..
        }) => {
            let lines = text.lines().map(str::trim_end);
            Some(
                lines
                    .filter(|line| !line.is_empty() && !line.starts_with('#'))
                    .collect(),
            )
        }
        Some(HeldFile::File { .. } | HeldFile::Link { .. }) => None,
    }
}

/// What stands for the diff of a session without snapshots, whose edit tool changed the files at
/// `edited`.
pub(crate) fn without_snapshots(edited: &BTreeSet<String>) -> String {
    let mut text = String::from(
        "Halter has no snapshots to make a diff from. What commands changed is not known.\n",
    );
    if !edited.is_empty() {
        text.push_str("The edit tool changed these files:\n");
        text.push_str(&list(edited.iter()));
    }
    text
}

/// The first of `paths`, one on a line, and how many more there are.
fn list<'a>(paths: impl ExactSizeIterator<Item = &'a String>) -> String {
    let unnamed = paths.len().saturating_sub(MOST_NAMED);
    let named = paths.take(MOST_NAMED).map(|path| format!("    {path}\n"));
    let mut list: String = named.collect();
    if unnamed > 0 {
        list.extend(["    and ", &unnamed.to_string(), " more\n"]);
    }
    list
}

/// The diff of each file of `work`, and a line or a list for each other thing there is to tell.
fn text(work: &Work) -> String {
    let mut text = String::new();
    let mut room = MOST_BYTES;
    for file in &work.files.files {
        let diff = diff_of(file).filter(|diff| diff.len() <= room);
        room -= diff.as_ref().map_or(0, String::len);
        let diff = diff.as_deref().unwrap_or(TOO_LONG);
        text.push_str(&headed(file, diff));
    }
    let more = work.files.more;
    if more > 0 {
        text.extend([
            "(",
            &more.to_string(),
            " more changed files are not shown.)\n",
        ]);
    }
    for (paths, about) in [
        (
            &work.not_told_apart,
            "These changed too, and Halter can't tell whether the other agent did it:\n",
        ),
        (
            &work.may_have_been_ignored,
            "These changed too, below an ignore file that lost a rule. They may hold secrets, so \
             what changed in them is not shown:\n",
        ),
        (
            &work.not_covered,
            "Halter has no snapshot of these, so it can't tell whether they changed:\n",
        ),
    ] {
        if !paths.is_empty() {
            text.push_str(about);
            text.push_str(&list(paths.iter()));
        }
    }
    if text.is_empty() && work.calls_without_snapshot == 0 {
        text.push_str("No file of the project changed.\n");
    }
    for (count, about) in [
        (
            work.calls_without_snapshot as usize,
            "Calls that ran without a snapshot, so what they changed may be missing here: ",
        ),
        (
            work.ignored,
            "Changed files that are left out, since the project ignores them: ",
        ),
    ] {
        if count > 0 {
            text.extend([about, &count.to_string(), "\n"]);
        }
    }
    text
}

/// `diff` below the two lines that name `file`, and what else changed of it.
fn headed(file: &FileDifference, diff: &str) -> String {
    let FileDifference { path, now, then } = file;
    let name = |held: &Option<HeldFile>, side| match held {
        Some(_) => format!("{side}/{path}"),
        None => "/dev/null".to_owned(),
    };
    let mode = match (then, now) {
        (Some(HeldFile::File { mode: then, .. }), Some(HeldFile::File { mode: now, .. }))
            if then != now =>
        {
            format!("(its permission bits went from {then:o} to {now:o})\n")
        }
        _ => String::new(),
    };
    format!(
        "--- {}\n+++ {}\n{mode}{diff}",
        name(then, "a"),
        name(now, "b")
    )
}

/// The changed lines of `file`, or a line on what it holds when that is no text. None when comparing
/// its lines would take too long.
fn diff_of(file: &FileDifference) -> Option<String> {
    let (then, now) = (file.then.as_ref(), file.now.as_ref());
    match (text_of(then), text_of(now)) {
        (Some(then), Some(now)) => changed_lines(then, now),
        _ => Some(format!("({} before, {} now)\n", kind(then), kind(now))),
    }
}

/// The text of what is there as `held`, which is empty when nothing is. None for what is no text.
pub(super) fn text_of(held: Option<&HeldFile>) -> Option<&str> {
    match held {
        None => Some(""),
        Some(HeldFile::File {
            contents: FileContents::Text(text),
            ..
        }) => Some(text),
        Some(HeldFile::File { .. } | HeldFile::Link { .. }) => None,
    }
}

/// What is there as `held`, in a few words.
fn kind(held: Option<&HeldFile>) -> String {
    match held {
        None => "nothing".to_owned(),
        Some(HeldFile::File { contents, .. }) => match contents {
            FileContents::Text(_) => "text".to_owned(),
            FileContents::NotText { bytes } => format!("{bytes} bytes that are not text"),
            FileContents::TooLong { bytes } => format!("a file of {bytes} bytes"),
            FileContents::Gone => "a file that Halter no longer has".to_owned(),
        },
        Some(HeldFile::Link { target }) => match target {
            Some(target) => format!("a link to {target}"),
            None => "a link".to_owned(),
        },
    }
}

/// The lines that differ, as `diff -u` prints them. None when there are too many to compare.
fn changed_lines(then: &str, now: &str) -> Option<String> {
    if compared_lines(then, now) > MOST_COMPARED_LINES {
        return None;
    }
    let diff = TextDiff::from_lines(then, now);
    let mut diff = diff.unified_diff();
    Some(diff.context_radius(CONTEXT_LINES).to_string())
}

/// How many lines of both sides have to be compared, which is none when one side is empty.
pub(super) fn compared_lines(then: &str, now: &str) -> usize {
    if then.is_empty() || now.is_empty() {
        return 0;
    }
    let then: Vec<&str> = then.split_inclusive('\n').collect();
    let now: Vec<&str> = now.split_inclusive('\n').collect();
    let start = then.iter().zip(&now).take_while(|(a, b)| a == b).count();
    let (then, now) = (&then[start..], &now[start..]);
    let end = then.iter().rev().zip(now.iter().rev());
    let end = end.take_while(|(a, b)| a == b).count();
    then.len() + now.len() - 2 * end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(text: &str) -> HeldFile {
        HeldFile::File {
            mode: 0o644,
            contents: FileContents::Text(text.to_owned()),
        }
    }

    fn file(path: &str, then: Option<HeldFile>, now: Option<HeldFile>) -> FileDifference {
        FileDifference {
            path: path.to_owned(),
            now,
            then,
        }
    }

    fn told(files: Vec<FileDifference>, more: u64) -> String {
        text(&Work {
            files: FileDifferences { files, more },
            ..Work::default()
        })
    }

    #[test]
    fn each_file_has_its_changed_lines_or_what_it_holds() {
        let link = |target: &str| {
            Some(HeldFile::Link {
                target: Some(target.to_owned()),
            })
        };
        let picture = |bytes| {
            Some(HeldFile::File {
                mode: 0o644,
                contents: FileContents::NotText { bytes },
            })
        };
        let files = vec![
            file(
                "a.py",
                Some(written("1\n2\n3\n4\n5\n6\n")),
                Some(written("1\n2\n3\n4\n5\nsix\n")),
            ),
            file("gone.txt", Some(written("old\n")), None),
            file("link", link("a.py"), link("b.py")),
            file("logo.png", picture(10), None),
            file("new.txt", None, Some(written("new"))),
            file(
                "run.sh",
                Some(written("ls\n")),
                Some(HeldFile::File {
                    mode: 0o755,
                    contents: FileContents::Text("ls\n".to_owned()),
                }),
            ),
        ];
        let expected = "\
--- a/a.py
+++ b/a.py
@@ -3,4 +3,4 @@
 3
 4
 5
-6
+six
--- a/gone.txt
+++ /dev/null
@@ -1 +0,0 @@
-old
--- a/link
+++ b/link
(a link to a.py before, a link to b.py now)
--- a/logo.png
+++ /dev/null
(10 bytes that are not text before, nothing now)
--- /dev/null
+++ b/new.txt
@@ -0,0 +1 @@
+new
\\ No newline at end of file
--- a/run.sh
+++ b/run.sh
(its permission bits went from 644 to 755)
";
        assert_eq!(told(files, 0), expected);
    }

    #[test]
    fn a_diff_that_does_not_fit_leaves_room_for_the_ones_after_it() {
        let line = "x".repeat(99) + "\n";
        let files = vec![
            file("big", None, Some(written(&line.repeat(1_000)))),
            file("too-big", None, Some(written(&line.repeat(1_000)))),
            file("small", None, Some(written("one\n"))),
        ];
        let text = told(files, 2);
        assert_eq!(text.matches(&line).count(), 1_000);
        let end = format!(
            "--- /dev/null\n+++ b/too-big\n{TOO_LONG}\
             --- /dev/null\n+++ b/small\n@@ -0,0 +1 @@\n+one\n\
             (2 more changed files are not shown.)\n"
        );
        assert!(text.ends_with(&end), "{}", &text[text.len() - 300..]);
    }

    #[test]
    fn only_the_lines_between_the_same_start_and_end_are_compared() {
        let same = "same\n".repeat(MOST_COMPARED_LINES);
        let around = |middle: &str| format!("{same}{middle}{same}");
        let then = around("one\ntwo\n");
        let now = around("three\n");
        assert_eq!(compared_lines(&then, &now), 3);
        assert!(changed_lines(&then, &now).is_some());
        let other = |name: &str| -> String {
            let lines = 0..=MOST_COMPARED_LINES / 2;
            let lines: Vec<String> = lines.map(|line| format!("{name} {line}\n")).collect();
            lines.concat()
        };
        assert_eq!(changed_lines(&other("a"), &other("b")), None);
        let long_new_file = around("one\n");
        assert!(changed_lines("", &long_new_file).is_some());
    }

    #[test]
    fn a_session_without_snapshots_names_the_files_of_its_edits() {
        let text = without_snapshots(&["a.py".to_owned(), "b.py".to_owned()].into());
        assert!(text.ends_with("changed these files:\n    a.py\n    b.py\n"));
        assert!(!without_snapshots(&BTreeSet::new()).contains("files:"));
    }

    #[test]
    fn what_has_no_diff_is_told_of() {
        let named: Vec<String> = (0..=MOST_NAMED).map(|number| number.to_string()).collect();
        let work = Work {
            not_told_apart: named.clone(),
            may_have_been_ignored: vec!["app/.env".to_owned()],
            ignored: 3,
            calls_without_snapshot: 2,
            not_covered: vec!["vendor/other".to_owned()],
            ..Work::default()
        };
        let all = text(&work);
        for part in [
            "whether the other agent did it:\n    0\n    1\n",
            "    99\n    and 1 more\nThese changed too, below an ignore file that lost a rule.",
            "is not shown:\n    app/.env\n",
            "whether they changed:\n    vendor/other\n",
            "may be missing here: 2\n",
            "the project ignores them: 3\n",
        ] {
            assert!(all.contains(part), "{part}\n---\n{all}");
        }
        assert!(!list(named[1..].iter()).contains("more"));

        assert_eq!(text(&Work::default()), "No file of the project changed.\n");
        let missed = Work {
            calls_without_snapshot: 1,
            ..Work::default()
        };
        assert!(!text(&missed).contains("No file"));
    }

    #[test]
    fn an_ignore_file_keeps_its_rules_when_it_only_gets_more_that_leave_out() {
        let text = |text: &str| Some(written(text));
        let link = Some(HeldFile::Link {
            target: Some("rules".to_owned()),
        });
        for (then, now, keeps) in [
            (
                text("*.env\nout/\n"),
                text("# keys\nlog\n*.env  \n\nout/\n"),
                true,
            ),
            (text("*.env\n!a.env\n"), text("*.env\n!a.env\nlog\n"), true),
            (None, text("out/\n"), true),
            (text("# nothing yet\n"), None, true),
            (text("*.env\nout/\n"), text("out/\n"), false),
            (text("*.env\nout/\n"), text("out/\n*.env\n"), false),
            (text("*.env\n"), text("*.env\n!a.env\n"), false),
            (None, text("!a.env\n"), false),
            (text("*.env\n"), None, false),
            (link.clone(), text("*.env\n"), false),
            (text("*.env\n"), link, false),
        ] {
            let changed = file(".gitignore", then, now);
            assert_eq!(keeps_its_rules(&changed), keeps, "{changed:?}");
        }
    }
}
