//! Writes the title of a part of the work from what its steps did, and the row that shows it.

use halter_core::command_result::CommandVerdict;
use halter_core::event::ToolStatus;
use halter_core::steps::Step;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::command_words::{fewest_words, result_words};
use crate::ui::item_lines::{display_width, plain};
use crate::ui::run_parts::{ShownChanges, ShownPart, ShownTests, Standing};
use crate::ui::state::Item;
use crate::ui::step_lines::cut;
use crate::ui::step_row::{result_room, spans_width, step_row};
use crate::ui::theme::{Theme, marks};

/// How many files a title names before it counts the others.
const MOST_CHANGED_NAMES: usize = 2;

/// The widest a title gets that names files which were only read.
const READ_WIDTH: usize = 60;

/// The widest that the words of a search or a command get in a title.
const PIECE_WIDTH: usize = 40;

/// The columns that a title keeps beside what is known of its part, where it is that long.
const LEAST_TITLE_WIDTH: usize = 20;

/// Windows narrower than this show only the tests beside a title, and no step further in than it.
pub(crate) const WIDE_FROM: usize = 60;

/// The columns that the count of a part's steps takes, so that the counts stand under each other.
const STEPS_WIDTH: usize = 8;

/// What the steps of a part did.
pub(crate) struct Done<'a> {
    /// The files that they changed, as far as that is known, the most important first.
    pub(crate) changed: Vec<String>,
    /// How many more files they changed.
    pub(crate) more_changed: u64,
    /// The steps.
    pub(crate) steps: &'a [Step],
    /// The items of the steps.
    pub(crate) items: Vec<&'a Item>,
}

/// The title of a part in which this was `done`: the files that it changed, or else what it looked at,
/// or else what it ran.
pub(crate) fn title_words(done: &Done<'_>) -> String {
    let more = usize::try_from(done.more_changed).unwrap_or(usize::MAX);
    if !done.changed.is_empty() {
        let names = short_names(&done.changed);
        let all = names.len().saturating_add(more);
        let keep = if all > MOST_CHANGED_NAMES { 1 } else { all };
        return format!("Changed {}", listed(&names, keep, more));
    }
    let looked = Looked::by(done.steps).words(READ_WIDTH);
    looked.unwrap_or_else(|| ran(&done.items))
}

/// The files that some steps read and what they searched for, each once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Looked {
    files: Vec<String>,
    searches: Vec<String>,
}

impl Looked {
    /// What `steps` read and searched for.
    pub(crate) fn by<'a>(steps: impl IntoIterator<Item = &'a Step>) -> Looked {
        let mut looked = Looked::default();
        let steps = steps.into_iter();
        for looked_at in steps.filter_map(|step| step.looked_at.as_ref()) {
            for file in &looked_at.files {
                if !looked.files.contains(file) {
                    looked.files.push(file.clone());
                }
            }
            for search in &looked_at.searches {
                let search = format!("\"{}\"", cut(&one_row(search), PIECE_WIDTH - 2));
                if !looked.searches.contains(&search) {
                    looked.searches.push(search);
                }
            }
        }
        looked
    }

    /// The same in words, with as many of the files named as fit in `room` columns, or none when no file
    /// and no search has a name.
    pub(crate) fn words(&self, room: usize) -> Option<String> {
        let files = short_names(&self.files);
        let search_words = |verb: &str| format!("{verb} for {}", listed(&self.searches, 1, 0));
        let read = |keep: usize| {
            let read = format!("Read {}", listed(&files, keep, 0));
            if self.searches.is_empty() {
                read
            } else {
                format!("{read}, {}", search_words("searched"))
            }
        };
        if files.is_empty() {
            return (!self.searches.is_empty()).then(|| search_words("Searched"));
        }
        let mut fewer = (1..=files.len()).rev().map(read);
        let fits = |words: &String| display_width(words) <= room;
        Some(fewer.find(fits).unwrap_or_else(|| read(1)))
    }
}

/// What the steps with these `items` ran: the first one, and how many more there are. A call that never
/// ran is named only where none did.
pub(crate) fn ran(items: &[&Item]) -> String {
    let mut ran: Vec<String> = Vec::new();
    let (not_run, run): (Vec<_>, Vec<_>) = items
        .iter()
        .copied()
        .partition(|item| matches!(item, Item::NotRun { .. }));
    for item in run.into_iter().chain(not_run) {
        let words = match item {
            Item::Command { mark, label, .. } if *mark == marks::COMMAND => {
                format!("Ran {}", cut(&one_row(label), PIECE_WIDTH))
            }
            Item::Command {
                mark, label, end, ..
            } if *mark == marks::PAGE => {
                let did = match end {
                    None => "Started to show",
                    Some(end) if end.page.is_some() => "Showed",
                    Some(_) => "Tried to show",
                };
                let words = one_row(label);
                let file = words.split_once(' ').map_or("a page", |(_, file)| file);
                cut(&format!("{did} {file}"), PIECE_WIDTH)
            }
            Item::Command { mark, label, .. } => used(mark, &one_row(label)),
            Item::Edit { path, end, .. } => {
                let did = match end {
                    None => "Started to change",
                    Some(end) if end.status == ToolStatus::Completed => "Edited",
                    Some(_) => "Tried to change",
                };
                format!("{did} {}", one_row(path))
            }
            Item::NotRun { name, .. } => format!("Asked for {}", one_row(name)),
            Item::Prompt { .. }
            | Item::Reply { .. }
            | Item::Notice { .. }
            | Item::Rewound { .. }
            | Item::Message { .. }
            | Item::End { .. } => continue,
        };
        if !ran.contains(&words) {
            ran.push(words);
        }
    }
    listed(&ran, 1, 0)
}

/// What a call of another tool than the shell did, where its step says `words` beside `mark`.
fn used(mark: &str, words: &str) -> String {
    let did = match (mark, words.split_once(' ')) {
        (marks::PICTURE, Some((_, file))) => format!("Looked at {file}"),
        (marks::CHECK, _) => format!("Ran the {words}"),
        // It is the tool's own name, where a call of Halter's own reads as a sentence.
        _ if words.starts_with(char::is_lowercase) => format!("Called {words}"),
        _ => words.to_owned(),
    };
    cut(&did, PIECE_WIDTH)
}

/// The first line of `text` that holds something, safe to draw.
pub(crate) fn one_row(text: &str) -> String {
    let first = text.lines().find(|line| !line.trim().is_empty());
    plain(first.unwrap_or_default().trim())
}

/// The names of the files at `paths` without their folders, or the whole paths when two would read the
/// same.
fn short_names(paths: &[String]) -> Vec<String> {
    let name = |path: &String| path.rsplit('/').next().unwrap_or(path).to_owned();
    let mut names: Vec<_> = paths.iter().map(name).collect();
    names.sort();
    names.dedup();
    let whole = names.len() < paths.len();
    let shown = paths
        .iter()
        .map(|path| if whole { path.clone() } else { name(path) });
    shown.map(|name| one_row(&name)).collect()
}

/// The first `keep` of `names` in a sentence, with how many more there are beside those and `more`.
fn listed(names: &[String], keep: usize, more: usize) -> String {
    let keep = keep.min(names.len());
    let left = (names.len() - keep).saturating_add(more);
    let mut words = names[..keep].to_vec();
    if left > 0 {
        words.push(format!("{left} more"));
    }
    match words.split_last() {
        Some((last, before)) if !before.is_empty() => format!("{} and {last}", before.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// The row with the title of `part` and what is known of it at the right edge, in a window `width`
/// columns wide.
pub(crate) fn title_row(part: &ShownPart, width: usize, theme: &Theme) -> Line<'static> {
    let (mark, colour) = match part.standing {
        Standing::Live => (marks::PART_LIVE, theme.teal),
        Standing::Over => (marks::PART, theme.teal),
        Standing::NotPassed => (marks::FAILED, theme.red),
    };
    let is_narrow = width < WIDE_FROM;
    let mut facts: Vec<Vec<Span<'static>>> = Vec::new();
    if !is_narrow {
        facts.extend(part.changes.map(|changes| change_spans(changes, theme)));
    }
    if !is_narrow || part.standing != Standing::Live {
        facts.extend(
            part.tests
                .and_then(|tests| test_span(&tests, is_narrow, theme)),
        );
    }
    if !is_narrow {
        let noun = if part.steps == 1 { "step" } else { "steps" };
        let words = format!("{:>STEPS_WIDTH$}", format!("{} {noun}", part.steps));
        facts.push(vec![Span::styled(words, Style::new().fg(theme.faint))]);
    }
    // How the tests went is the last of it to make way for the title.
    let room = result_room(&part.title, LEAST_TITLE_WIDTH, width);
    let is_too_wide = |facts: &[Vec<Span>]| spans_width(&facts.join(&Span::raw("   "))) > room;
    if is_too_wide(&facts) && facts.len() > 1 {
        facts.pop();
    }
    if is_too_wide(&facts) && facts.len() > 1 {
        facts.remove(0);
    }
    let title = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
    step_row(
        (mark, colour),
        &Span::styled(part.title.clone(), title),
        facts.join(&Span::raw("   ")),
        width,
    )
}

fn change_spans(changes: ShownChanges, theme: &Theme) -> Vec<Span<'static>> {
    match changes {
        ShownChanges::Lines { added, removed } => line_counts(added, removed, theme),
        ShownChanges::AtLeast { added, removed } => {
            let mut spans = vec![at_least(theme)];
            spans.extend(line_counts(added, removed, theme));
            spans
        }
        ShownChanges::NotKnown => vec![Span::styled(
            "changes not known",
            Style::new().fg(theme.quiet),
        )],
    }
}

/// What stands before the lines that are known to have changed when others can have changed too.
pub(crate) fn at_least(theme: &Theme) -> Span<'static> {
    Span::styled("at least ", Style::new().fg(theme.quiet))
}

/// How many lines were added and removed, as `+2 −1`.
pub(crate) fn line_counts(added: usize, removed: usize, theme: &Theme) -> Vec<Span<'static>> {
    vec![
        Span::styled(
            format!("{}{added}", marks::ADDED),
            Style::new().fg(theme.green),
        ),
        Span::raw(" "),
        Span::styled(
            format!("{}{removed}", marks::REMOVED),
            Style::new().fg(theme.red),
        ),
    ]
}

/// How the tests of a part went. In a narrow window a failure that passed later is left out, and only
/// the first count is told.
fn test_span(tests: &ShownTests, is_narrow: bool, theme: &Theme) -> Option<Vec<Span<'static>>> {
    let has_failed = tests.result.verdict == CommandVerdict::Failed;
    let (words, colour) = match (has_failed, tests.passed_later) {
        (true, true) if is_narrow => return None,
        (true, true) => (
            format!(
                "{} {}, passed later",
                marks::FAILED,
                fewest_words(&tests.result)
            ),
            theme.quiet,
        ),
        (true, false) if is_narrow => (
            format!("{} {}", marks::FAILED, fewest_words(&tests.result)),
            theme.red,
        ),
        (true, false) => (
            format!("{} {}", marks::FAILED, result_words(&tests.result)),
            theme.red,
        ),
        (false, _) if is_narrow => (fewest_words(&tests.result), theme.quiet),
        (false, _) => (result_words(&tests.result), theme.quiet),
    };
    Some(vec![Span::styled(words, Style::new().fg(colour))])
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use halter_core::command_result::CommandResult;
    use halter_core::shown_page::{PageKind, PageOpening, ShownPage};

    use super::*;
    use crate::ui::state::StepEnd;
    use crate::ui::theme::DARK;

    fn changed(files: &[&str], more: u64) -> String {
        title_words(&Done {
            changed: files.iter().map(|file| (*file).to_owned()).collect(),
            more_changed: more,
            steps: &[],
            items: Vec::new(),
        })
    }

    #[test]
    fn a_title_names_up_to_two_changed_files_and_counts_the_others() {
        assert_eq!(changed(&["src/a.py"], 0), "Changed a.py");
        assert_eq!(changed(&["src/a.py", "b.py"], 0), "Changed a.py and b.py");
        assert_eq!(
            changed(&["a.py", "b.py", "c.py"], 0),
            "Changed a.py and 2 more"
        );
        assert_eq!(changed(&["a.py", "b.py"], 7), "Changed a.py and 8 more");
        let same_name = ["src/main.py", "tests/main.py"];
        assert_eq!(
            changed(&same_name, 0),
            "Changed src/main.py and tests/main.py"
        );
    }

    fn command(mark: &'static str, command: &str) -> Item {
        Item::Command {
            mark,
            call_id: String::new(),
            seq: 0,
            command: command.to_owned(),
            label: command.to_owned(),
            started: jiff::Timestamp::UNIX_EPOCH,
            live: String::new(),
            end: None,
        }
    }

    #[test]
    fn a_part_that_changed_and_read_nothing_is_named_for_what_ran_first() {
        let refused = Item::NotRun {
            name: "shell".to_owned(),
            input: String::new(),
            reason: String::new(),
            status: halter_core::event::ToolStatus::RefusedByBoundary,
        };
        let make = command(marks::COMMAND, "\nmake all\nmake test");
        for (items, title) in [
            (vec![&make], "Ran make all"),
            (vec![&make, &make], "Ran make all"),
            (vec![&refused, &make], "Ran make all and 1 more"),
            (vec![&refused], "Asked for shell"),
            (
                vec![&command(marks::PICTURE, "view scan.pdf, page 2")],
                "Looked at scan.pdf, page 2",
            ),
            (
                vec![&command(marks::CHECK, "check make test")],
                "Ran the check make test",
            ),
            (
                vec![&command(marks::PAGE, "show report.md")],
                "Started to show report.md",
            ),
            (
                vec![&command(marks::TOOL, "Wait for job 2")],
                "Wait for job 2",
            ),
            (
                vec![&command(marks::TOOL, "explore where")],
                "Called explore where",
            ),
            (
                vec![&command(marks::COMMAND, &"x".repeat(50))],
                &format!("Ran {}…", "x".repeat(39)),
            ),
        ] {
            assert_eq!(ran(&items), title);
        }
    }

    fn part(standing: Standing, tests: Option<(&str, i32, bool)>) -> ShownPart {
        ShownPart {
            items: 0..1,
            title: "Changed a.py".to_owned(),
            standing,
            changes: Some(ShownChanges::Lines {
                added: 12,
                removed: 3,
            }),
            tests: tests.map(|(output, code, passed_later)| ShownTests {
                result: CommandResult::new("pytest", code, output),
                passed_later,
            }),
            steps: 4,
            in_sight: BTreeSet::new(),
            reads: Vec::new(),
            failures: BTreeMap::new(),
        }
    }

    #[test]
    fn the_right_side_of_a_title_tells_the_lines_the_tests_and_the_steps() {
        let wide = |part: &ShownPart| title_row(part, 80, &DARK).to_string();
        let narrow = |part: &ShownPart| title_row(part, 40, &DARK).to_string();
        let failed = ("2 failed, 5 passed in 0.1s", 1);
        for (tests, in_wide, in_narrow) in [
            (None, "+12 −3    4 steps", ""),
            (
                Some(("31 passed in 0.1s", 0, false)),
                "+12 −3   31 passed    4 steps",
                "31 passed",
            ),
            (
                Some((failed.0, failed.1, false)),
                "+12 −3   ✗ 2 failed, 5 passed    4 steps",
                "✗ 2 failed",
            ),
            (
                Some((failed.0, failed.1, true)),
                "+12 −3   ✗ 2 failed, passed later    4 steps",
                "",
            ),
        ] {
            let part = part(Standing::Over, tests);
            let (wide, narrow) = (wide(&part), narrow(&part));
            assert!(wide.starts_with("   ▪  Changed a.py  "), "{wide}");
            assert!(wide.ends_with(&format!("  {in_wide}")), "{wide}");
            assert_eq!(
                narrow.trim_start_matches("   ▪  Changed a.py").trim_start(),
                in_narrow
            );
        }
        let mut partial = part(Standing::Over, None);
        partial.changes = Some(ShownChanges::AtLeast {
            added: 500,
            removed: 9,
        });
        let partial = wide(&partial);
        assert!(
            partial.ends_with("  at least +500 −9    4 steps"),
            "{partial}"
        );
        let live = part(Standing::Live, Some(("31 passed in 0.1s", 0, false)));
        assert!(wide(&live).contains("31 passed"));
        assert_eq!(narrow(&live).trim_end(), "   ◐  Changed a.py");
        assert!(wide(&part(Standing::NotPassed, None)).starts_with("   ✗  Changed a.py"));
    }
    #[test]
    fn a_title_keeps_its_words_and_then_its_tests_where_the_rest_does_not_fit() {
        let mut part = part(
            Standing::NotPassed,
            Some(("2 failed, 5 passed in 0.1s", 1, false)),
        );
        part.title = "Ran python3 scripts/report.py".to_owned();
        part.changes = Some(ShownChanges::NotKnown);

        for (width, row) in [
            (
                86,
                "Ran python3 scripts/rep…  changes not known   ✗ 2 failed, 5 passed    4 steps",
            ),
            (
                75,
                "Ran python3 scripts/rep…  changes not known   ✗ 2 failed, 5 passed",
            ),
            (60, "Ran python3 scripts/report.py  ✗ 2 failed, 5 passed"),
        ] {
            let shown = title_row(&part, width, &DARK).to_string();
            assert_eq!(shown.trim_start_matches("   ✗  "), row, "{width} columns");
        }
    }

    #[test]
    fn a_fact_leaves_a_title_only_when_it_does_not_fit() {
        let failed = ("2 failed, 5 passed in 0.1s", 1, false);
        let mut part = part(Standing::NotPassed, Some(failed));
        part.title = "Ran python3 scripts/report.py".to_owned();
        let all = "+12 −3   ✗ 2 failed, 5 passed    4 steps";
        for (width, facts) in [
            (71, all),
            (70, "+12 −3   ✗ 2 failed, 5 passed"),
            (60, "+12 −3   ✗ 2 failed, 5 passed"),
        ] {
            let shown = title_row(&part, width, &DARK).to_string();
            assert!(shown.ends_with(&format!("  {facts}")), "{width}: {shown}");
        }
        // The only fact there is stays, and the title gives way to it.
        let failed = ("12 failed, 5 passed in 0.1s", 1, false);
        part.tests = tests::part(Standing::NotPassed, Some(failed)).tests;
        let shown = title_row(&part, 40, &DARK).to_string();
        assert!(shown.ends_with("  ✗ 12 failed"), "{shown}");
    }

    #[test]
    fn a_count_behind_a_pipe_says_in_every_window_that_the_result_is_not_known() {
        let mut part = part(Standing::Over, None);
        part.changes = None;
        part.tests = Some(ShownTests {
            result: CommandResult::new("make test | tail", 0, "5 passed in 0.1s"),
            passed_later: false,
        });
        let shown = |width| title_row(&part, width, &DARK).to_string();
        let wide = shown(80);
        assert!(wide.contains("  5 passed, result not known  "), "{wide}");
        part.title = "a".to_owned();
        let narrow = title_row(&part, 40, &DARK).to_string();
        assert!(narrow.ends_with("  result not known"), "{narrow}");
        assert!(!narrow.contains("5 passed"), "{narrow}");
    }

    #[test]
    fn a_page_is_shown_only_when_the_call_made_one() {
        let show = |status, page| {
            let mut item = command(marks::PAGE, "show report.md");
            if let Item::Command { end, .. } = &mut item {
                *end = Some(StepEnd {
                    bytes_left_out: 0,
                    status,
                    exit_code: None,
                    duration_ms: None,
                    output: String::new(),
                    result: None,
                    passed: false,
                    picture: None,
                    page,
                    outside_source: None,
                });
            }
            item
        };
        let page = ShownPage {
            page: "report-1a2b3c4d".to_owned(),
            version: 1,
            title: "December report".to_owned(),
            kind: PageKind::Document,
            opening: PageOpening::Opened,
        };
        let shown = show(ToolStatus::Completed, Some(page));
        assert_eq!(ran(&[&shown]), "Showed report.md");
        for status in [ToolStatus::Failed, ToolStatus::Cancelled] {
            assert_eq!(ran(&[&show(status, None)]), "Tried to show report.md");
        }
    }

    #[test]
    fn an_edit_is_told_by_how_it_went() {
        let edit = |status: Option<ToolStatus>| Item::Edit {
            call_id: String::new(),
            path: "src/a.py".to_owned(),
            diff: None,
            end: status.map(|status| StepEnd {
                status,
                exit_code: None,
                duration_ms: None,
                output: String::new(),
                bytes_left_out: 0,
                result: None,
                passed: false,
                picture: None,
                page: None,
                outside_source: None,
            }),
        };
        for (status, title) in [
            (None, "Started to change src/a.py"),
            (Some(ToolStatus::Completed), "Edited src/a.py"),
            (Some(ToolStatus::Failed), "Tried to change src/a.py"),
        ] {
            assert_eq!(ran(&[&edit(status)]), title);
        }
    }
}
