//! Puts commands in a row that only looked at the project on one row, which opens to each of them.

use std::ops::Range;

use halter_core::steps::Step;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::page_lines::size_words;
use crate::ui::item_lines::{INSET, MARGIN, TEXT_START, display_width};
use crate::ui::part_title::{Looked, WIDE_FROM, ran};
use crate::ui::state::{Item, StepEnd};
use crate::ui::step_lines::{command_output, cut, run_time};
use crate::ui::step_row::{GAP, TIME_WIDTH, first_line, spans_width, step_row};
use crate::ui::theme::{Theme, marks};

/// The fewest commands that share a row. One alone says more on its own.
const FEWEST_COMMANDS: usize = 2;

/// How much further in a command stands than the row that it shares.
pub(crate) const COMMAND_INSET: usize = 2;

/// The row that commands share while it is closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShownReads {
    /// The items of the commands.
    pub(crate) items: Range<usize>,
    looked: Looked,
    /// What they ran, for when nothing that they looked at has a name.
    ran: String,
    /// How long they took together, or none when that is not known of one.
    milliseconds: Option<u64>,
}

/// The rows that commands share among `steps`, whose items are at `places` of `items`. They hold what
/// stands together and did nothing but look.
pub(crate) fn reads_among(steps: &[Step], places: &[usize], items: &[Item]) -> Vec<ShownReads> {
    let steps: Vec<_> = steps.iter().zip(places.iter().copied()).collect();
    let stand_together = |before: &(&Step, usize), after: &(&Step, usize)| {
        before.0.only_looked() && after.0.only_looked() && before.1 + 1 == after.1
    };
    steps
        .chunk_by(stand_together)
        .filter(|together| together.len() >= FEWEST_COMMANDS)
        .map(|together| {
            let places = together[0].1..together[0].1 + together.len();
            let items = &items[places.clone()];
            ShownReads {
                items: places,
                looked: Looked::by(together.iter().map(|(step, _)| *step)),
                ran: ran(&items.iter().collect::<Vec<_>>()),
                milliseconds: items.iter().map(milliseconds).sum(),
            }
        })
        .collect()
}

/// How long the command of `item` took, or none when that is not known.
fn milliseconds(item: &Item) -> Option<u64> {
    match item {
        Item::Command { end, .. } => end.as_ref()?.duration_ms,
        Item::Prompt { .. }
        | Item::Reply { .. }
        | Item::Edit { .. }
        | Item::NotRun { .. }
        | Item::Notice { .. }
        | Item::Rewound { .. }
        | Item::Message { .. }
        | Item::End { .. } => None,
    }
}

/// The row that the commands of `reads` share: what they looked at, how many they are and how long they
/// took.
pub(crate) fn reads_row(reads: &ShownReads, width: usize, theme: &Theme) -> Line<'static> {
    let time = reads.milliseconds.map(run_time);
    let time = time.map_or_else(String::new, |time| format!("  {time:>TIME_WIDTH$}"));
    let count = format!("{} commands{time}", reads.items.len());
    let is_wide = width >= WIDE_FROM - INSET;
    let result = is_wide.then(|| Span::styled(count, Style::new().fg(theme.faint)));
    let result: Vec<_> = result.into_iter().collect();
    let room = width.saturating_sub(TEXT_START + MARGIN + GAP + spans_width(&result));
    let words = reads
        .looked
        .words(room)
        .unwrap_or_else(|| reads.ran.clone());
    let words = Span::styled(words, Style::new().fg(theme.quiet));
    step_row((marks::READS, theme.teal), &words, result, width)
}

/// The row of a command under the one that it shares: its `label` and how much it printed until its
/// `end`.
pub(crate) fn command_row_in_reads(
    label: &str,
    end: Option<&StepEnd>,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let printed = end.map_or_else(String::new, printed_words);
    let room = width.saturating_sub(TEXT_START + COMMAND_INSET + MARGIN);
    let taken = display_width(&printed);
    let label = cut(&first_line(label), room.saturating_sub(taken + GAP));
    let gap = room.saturating_sub(display_width(&label) + taken);
    Line::from(vec![
        Span::raw(" ".repeat(MARGIN)),
        Span::styled(marks::RAIL, Style::new().fg(theme.rail)),
        Span::raw("  "),
        Span::raw(" ".repeat(COMMAND_INSET)),
        Span::styled(label, Style::new().fg(theme.text)),
        Span::raw(" ".repeat(gap)),
        Span::styled(printed, Style::new().fg(theme.faint)),
    ])
}

/// How many lines a command that looked at something printed until its `end`, or how much it was where
/// some of them are left out.
fn printed_words(end: &StepEnd) -> String {
    if end.bytes_left_out > 0 {
        return size_words(end.bytes_left_out + end.output.len() as u64);
    }
    let printed = command_output(&end.output, marks::COMMAND).trim();
    let found_nothing = end.exit_code.is_some_and(|code| code != 0);
    match printed.lines().count() {
        0 | 1 if ["", "(no output)"].contains(&printed) && found_nothing => "no match".to_owned(),
        0 | 1 if ["", "(no output)"].contains(&printed) => "no output".to_owned(),
        1 => "1 line".to_owned(),
        lines => format!("{lines} lines"),
    }
}

/// `line`, which starts with the margin, the rail and two spaces, with its words further in, as they
/// stand under a command that shares a row.
pub(crate) fn further_in(mut line: Line<'static>) -> Line<'static> {
    let at = line.spans.len().min(3);
    line.spans.insert(at, Span::raw(" ".repeat(COMMAND_INSET)));
    line
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use jiff::Timestamp;
    use serde_json::json;

    use crate::ui::item_lines::ItemLook;
    use crate::ui::items::RowsInSight;
    use crate::ui::layout::{Heading, Layout, Spacing, View};
    use crate::ui::sample::{
        call_finished, command_started, line, prompt_ended, prompt_started, reply,
        session_started_in,
    };
    use crate::ui::state::State;
    use crate::ui::theme::DARK;

    /// A session that ran these commands, each with its exit code and what it printed.
    fn after(commands: &[(&str, i32, &str)]) -> State {
        let mut state = State::new();
        state.take_event(session_started_in(Path::new("/work/dates")));
        state.take_event(prompt_started(1, "00:00.000", "mend the dates"));
        for (command, exit_code, printed) in commands {
            run(&mut state, command, *exit_code, printed);
        }
        state
    }

    fn run(state: &mut State, command: &str, exit_code: i32, printed: &str) {
        let seq = state.lines().len() as u64;
        let id = format!("call-{seq}");
        state.take_event(command_started(seq, "00:01.000", &id, command));
        let output = format!("exit code {exit_code}\n{printed}");
        state.take_event(call_finished(
            seq + 1,
            "00:02.000",
            &id,
            "completed",
            &output,
            Some(exit_code),
            Some(300),
        ));
    }

    fn laid_out(state: &mut State, view: View, width: usize) -> RowsInSight {
        let look = ItemLook {
            width,
            layout: Layout {
                page_key: None,
                view,
                spacing: Spacing::Compact,
                picture_hint: None,
            },
            theme: DARK,
        };
        let now: Timestamp = "2027-01-10T09:00:03Z".parse().unwrap();
        state.conversation_in_sight(usize::MAX, now, &look)
    }

    /// The rows below the prompt and the first title.
    fn rows(state: &mut State, view: View, width: usize) -> Vec<String> {
        let shown = laid_out(state, view, width);
        let rows = shown.lines.iter().skip(2).map(ToString::to_string);
        rows.collect()
    }

    const LOOKED: [(&str, i32, &str); 3] = [
        (
            "cd /work/dates && cat src/a.py src/b.py | head -3",
            0,
            "one\ntwo\nthree\n",
        ),
        ("rg 'leap year'", 1, "(no output)"),
        ("ls", 0, ""),
    ];

    #[test]
    fn commands_that_only_look_share_a_row_until_something_else_comes() {
        let mut commands = LOOKED.to_vec();
        commands.extend([
            ("python3 make.py", 0, ""),
            ("cat src/c.py", 0, "four"),
            ("cat src/gone.py", 1, "cat: src/gone.py: No such file"),
            ("ls src", 0, "a.py"),
            ("pwd", 0, "/work/dates"),
        ]);
        let mut state = after(&commands);
        let seq = state.lines().len() as u64;
        state.take_event(reply(seq, "00:03.000", "I go on.", 0));
        run(&mut state, "cat src/d.py", 0, "five");

        let shown = rows(&mut state, View::Steps, 80);

        let words = |row: &String| {
            let words = row.split_whitespace().skip(1).collect::<Vec<_>>();
            words.join(" ")
        };
        assert_eq!(
            shown.iter().map(words).collect::<Vec<_>>(),
            [
                "≡ Read a.py and b.py, searched for \"leap year\" 3 commands 0.9s",
                "$ python3 make.py 0.3s",
                "$ cat src/c.py 0.3s",
                "$ cat src/gone.py ✗ exit code 1 0.3s",
                "cat: src/gone.py: No such file",
                "≡ Ran ls src and 1 more 2 commands 0.6s",
                "● I go on.",
                "$ cat src/d.py 0.3s",
            ]
        );
    }

    #[test]
    fn a_shared_row_opens_to_its_commands_and_each_of_them_to_its_output() {
        let mut state = after(&LOOKED);
        laid_out(&mut state, View::Steps, 80);
        state.items.turn(Heading::Reads(1), View::Steps);
        let commands = [
            "   │    ≡ Read a.py and b.py, searched for \"leap year\"      3 commands   0.9s",
            "   │        cat src/a.py src/b.py                                     3 lines",
            "   │        rg 'leap year'                                           no match",
            "   │        ls                                                      no output",
        ];
        assert_eq!(rows(&mut state, View::Steps, 80), commands);

        state.items.turn(Heading::Step(1), View::Steps);
        let shown = laid_out(&mut state, View::Steps, 80);
        let open = rows(&mut state, View::Steps, 80);
        assert_eq!(
            open[2..7],
            [
                "   │        cd /work/dates && cat src/a.py src/b.py | head -3",
                "   │      ",
                "   │        one",
                "   │        two",
                "   │        three",
            ]
        );
        let arrows = shown.headings.iter();
        let arrows = arrows.map(|heading| (heading.opens, heading.column));
        assert_eq!(
            arrows.collect::<Vec<_>>(),
            [
                (Heading::Part(1), 1),
                (Heading::Reads(1), 6),
                (Heading::Step(1), 10),
                (Heading::Step(2), 10),
                (Heading::Step(3), 10),
            ]
        );
        state.items.reset_turns();
        assert_eq!(rows(&mut state, View::Full, 80).len(), 10);
    }

    #[test]
    fn output_that_the_user_opened_stays_open_when_the_next_command_joins_it() {
        let mut state = after(&LOOKED[..1]);
        laid_out(&mut state, View::Steps, 80);
        state.items.turn(Heading::Step(1), View::Steps);
        run(&mut state, "ls", 0, "a.py");
        let shown = rows(&mut state, View::Steps, 80);
        assert!(shown[0].contains("≡ Read a.py and b.py"), "{shown:#?}");
        assert!(shown.iter().any(|row| row.ends_with("  two")), "{shown:#?}");

        // The user can still close the row, and it stays closed.
        state.items.turn(Heading::Reads(1), View::Steps);
        run(&mut state, "ls src", 0, "b.py");
        assert_eq!(rows(&mut state, View::Steps, 80).len(), 1);
    }

    #[test]
    fn a_command_whose_output_is_cut_says_how_much_it_was() {
        let mut state = after(&LOOKED[2..]);
        let kept = "row\n".repeat(300_000);
        let mut long = json!({
            "call_id": "long", "status": "completed", "exit_code": 0, "duration_ms": 5,
            "output": format!("exit code 0\n{kept}[1200000 bytes left out.]\nten"),
            "bytes_left_out": 1_200_000
        });
        state.take_event(command_started(4, "00:02.000", "long", "cat big.log"));
        state.take_event(line(5, "00:03.000", "tool_call_finished", long.take()));
        laid_out(&mut state, View::Steps, 80);
        state.items.turn(Heading::Reads(1), View::Steps);
        let shown = rows(&mut state, View::Steps, 80);
        assert!(shown[2].ends_with("  2.4 MB"), "{shown:#?}");
    }

    #[test]
    fn a_window_of_any_width_has_the_shared_row_and_what_is_under_it() {
        let mut state = after(&LOOKED);
        for width in 0..=20 {
            let shown = laid_out(&mut state, View::Full, width);
            assert!(shown.lines.len() > LOOKED.len(), "{width}");
        }
    }

    #[test]
    fn a_narrow_shared_row_names_fewer_files_and_no_count() {
        let mut state = after(&[
            ("cat src/first.py src/second.py src/third.py", 0, "one"),
            ("cat src/fourth.py", 0, "two"),
        ]);
        assert_eq!(
            rows(&mut state, View::Steps, 64),
            ["   │    ≡ Read first.py and 3 more          2 commands   0.6s"]
        );
        assert_eq!(
            rows(&mut state, View::Steps, 40),
            ["   ≡  Read first.py and 3 more       "]
        );
        state.items.turn(Heading::Reads(1), View::Steps);
        assert_eq!(
            rows(&mut state, View::Steps, 40)[1..],
            [
                "   │    cat src/first.py src…  1 line",
                "   │    cat src/fourth.py      1 line",
            ]
        );
        let shown = laid_out(&mut state, View::Steps, 40);
        assert_eq!(shown.headings.last().unwrap().column, 6);
    }

    #[test]
    fn a_command_that_still_runs_joins_the_row_once_it_has_ended() {
        let mut state = after(&LOOKED[..1]);
        state.take_event(command_started(4, "00:02.000", "last", "cat src/c.py"));
        let running = rows(&mut state, View::Steps, 80);
        assert!(running[0].contains("$ cat src/a.py"), "{running:#?}");
        assert!(running[1].contains("$ cat src/c.py"), "{running:#?}");

        let output = "exit code 0\nfour";
        let done = call_finished(5, "00:03.000", "last", "completed", output, Some(0), None);
        state.take_event(done);
        state.take_event(prompt_ended(6, "00:04.000"));
        let over = rows(&mut state, View::Steps, 80);
        // Nobody knows how long the last one took.
        assert!(over[0].contains("≡ Read a.py, b.py and c.py"), "{over:#?}");
        assert!(over[0].ends_with("  2 commands"), "{over:#?}");
        assert!(over[1].starts_with("   ╰─ Done."), "{over:#?}");
    }
}
