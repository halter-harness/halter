//! The sheet that sets how much of the steps shows and who writes the titles over them.

use ratatui::text::Line;

use super::{
    Appearance, OnReturn, PageLines, Row, Sheet, Table, capitalized, column_starts, paragraph,
    push_table, title,
};
use crate::ui::item_lines::{MARGIN, TEXT_START};
use crate::ui::layout::View;
use crate::ui::settings::{StepTitles, step_titles_name};
use crate::ui::slash_command::SlashCommand;
use crate::ui::step_display_example::example_lines;
use crate::ui::theme::Theme;

/// What the value of a choice says when it is the one that holds.
const CURRENT: &str = "current";

const VIEWS: [View; 3] = [View::Summary, View::Steps, View::Full];
const TITLES: [StepTitles; 2] = [StepTitles::Descriptive, StepTitles::FileNames];

pub(super) fn settings_row(look: Appearance) -> Row {
    Row {
        name: "Step display".to_owned(),
        value: format!(
            "{}, {} titles",
            name_of(look.view),
            match look.step_titles {
                StepTitles::Descriptive => "descriptive",
                StepTitles::FileNames => "file name",
            }
        ),
        about: vec![
            "How much of each step you see, and who writes the titles over the steps.".to_owned(),
        ],
        does: "open step display".to_owned(),
        then: OnReturn::Open(Sheet::StepDisplay),
        more: Vec::new(),
        removes: None,
    }
}

/// The detail levels and below them who can write the titles.
pub(super) fn tables(look: Appearance) -> [Table; 2] {
    let choice = |name: String, about: &str, holds: bool, then| Row {
        name,
        value: if holds { CURRENT } else { "" }.to_owned(),
        about: vec![about.to_owned()],
        does: "use it from now on".to_owned(),
        then,
        more: Vec::new(),
        removes: None,
    };
    // The key that changes the level does so for this session only, so the current one can still be one
    // to keep.
    let level = |view: View| {
        let holds = view == look.view;
        let sets = SlashCommand::View(view);
        let then = if holds {
            OnReturn::Keep(sets)
        } else {
            OnReturn::Look(sets)
        };
        choice(name_of(view).to_owned(), about_view(view), holds, then)
    };
    let titles = |titles: StepTitles| {
        let holds = titles == look.step_titles;
        let then = if holds {
            OnReturn::Stay
        } else {
            OnReturn::Look(SlashCommand::StepTitles(titles))
        };
        choice(
            capitalized(step_titles_name(titles)),
            about_titles(titles),
            holds,
            then,
        )
    };
    [
        Table {
            headings: vec!["Detail level", "Now"],
            rows: VIEWS.map(level).into(),
        },
        Table {
            headings: vec!["Step titles", "Now"],
            rows: TITLES.map(titles).into(),
        },
    ]
}

fn name_of(view: View) -> &'static str {
    match view {
        View::Summary => "Summary",
        View::Steps => "Steps",
        View::Full => "Full output",
    }
}

fn about_view(view: View) -> &'static str {
    match view {
        View::Summary => "One title for each part of the work. Open a title to see its steps.",
        View::Steps => "The titles, with one row for each step. Open a step to see its output.",
        View::Full => "Every step with all of its output or its whole diff.",
    }
}

fn about_titles(titles: StepTitles) -> &'static str {
    match titles {
        // What the calls add was measured on twenty sessions of `DeepSeek` Flash and Qwen4.
        StepTitles::Descriptive => {
            "A title says what the work is for. The session's model writes it, for about 5% more \
             cost, unless it runs here or on your own network."
        }
        StepTitles::FileNames => {
            "A title names the files and commands of its steps. Halter writes it, at no cost."
        }
    }
}

/// The sheet with the row `chosen`, counted over both tables. Below each table stands what its chosen
/// row means, or the one that holds. Below the one with the chosen row also stands how a conversation
/// looks with it, so that a small window shows both. What was `said` of the last key takes the place of
/// what that row means.
pub(super) fn lines(
    look: Appearance,
    chosen: usize,
    said: Option<&str>,
    width: usize,
    theme: &Theme,
) -> PageLines {
    let room = width.saturating_sub(TEXT_START + MARGIN).max(1);
    let tables = tables(look);
    let starts = column_starts(&tables);
    let mut lines = vec![title("Step display"), Line::default()];
    let first_row = lines.len() + 1;
    let (mut before, mut in_sight) = (0, 0..0);
    for table in &tables {
        let chosen_here = chosen.checked_sub(before);
        let line = push_table(&mut lines, table, chosen_here, &starts, width, theme);
        lines.push(Line::default());
        let row = chosen_here.and_then(|chosen| table.rows.get(chosen));
        let row = row.or_else(|| table.rows.iter().find(|row| row.value == CURRENT));
        let about = row.iter().flat_map(|row| &row.about).map(String::as_str);
        let words = said.filter(|_| line.is_some());
        for words in words.map_or_else(|| about.collect(), |said| vec![said]) {
            lines.extend(paragraph(words, room, theme.quiet));
        }
        if let Some(line) = line {
            lines.push(Line::default());
            lines.extend(example(look, chosen, room, width, theme));
            in_sight = line..lines.len();
        }
        lines.extend([Line::default(), Line::default()]);
        before += table.rows.len();
    }
    lines.truncate(lines.len() - 2);
    PageLines {
        first_row,
        ..PageLines::all_in_sight(lines, in_sight)
    }
}

/// How a conversation looks with the row `chosen`, and for the rest as it is now.
fn example(
    look: Appearance,
    chosen: usize,
    room: usize,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let view = VIEWS.get(chosen).copied().unwrap_or(look.view);
    let titles = chosen.checked_sub(VIEWS.len());
    let titles = titles.and_then(|titles| TITLES.get(titles).copied());
    let titles = titles.unwrap_or(look.step_titles);
    let mut lines = paragraph("How it looks", room, theme.faint);
    lines.extend(example_lines(view, titles, width, theme));
    lines
}
