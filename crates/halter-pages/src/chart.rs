//! Draws the lines or bars that a `chart` block asks for.

use std::borrow::Cow;
use std::fmt::Write as _;

use crate::csv_table::{CsvTable, number};
use crate::data_block::{BlockProblem, BlockSettings, place_of};
use crate::escaped::escaped;
use crate::scale::{Scale, with_unit};
use crate::table_html::table_html;
use crate::x_axis::{XAxis, as_float};

/// The most columns that one chart draws. The style of a page has a colour for each.
const MOST_SERIES: usize = 6;

/// The most bars of one chart.
const MOST_BARS: usize = 200;

/// The most bars that each have their number over them.
const MOST_LABELS: usize = 16;

/// The most points of a line that are all drawn.
const MOST_POINTS: usize = 1000;

/// The most letters of a unit.
const LONGEST_UNIT: usize = 20;

/// The size of a drawing, which grows with the page.
const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 300.0;

/// The room over and under the lines and bars.
const OVER: f64 = 18.0;
const UNDER: f64 = 28.0;

/// The widest bar.
const WIDEST_BAR: f64 = 40.0;

/// The width of a letter under or beside a chart, with room to spare.
const LETTER: f64 = 7.0;

/// A chart as it stands in a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chart {
    /// The drawing, with its table under it.
    pub(crate) html: String,
    /// Whether only some of its rows are drawn.
    pub(crate) is_thinned: bool,
}

/// What a chart is made of.
struct Drawing<'a> {
    data: &'a CsvTable<'a>,
    /// Where its `x` column is.
    x: usize,
    /// Where its `y` columns are.
    columns: Vec<usize>,
    /// The numbers of each of them, one for each row.
    series: Vec<Vec<f64>>,
    unit: &'a str,
    scale: Scale,
    axis: XAxis,
    /// How far the lines and bars are from the left side.
    left: f64,
}

/// The chart that a `chart` block asks for.
///
/// Fails when a column is missing, when a cell to draw is no number, and when there is more to draw
/// than a reader can tell apart.
pub(crate) fn chart_block(
    settings: &BlockSettings<'_>,
    data: &CsvTable<'_>,
) -> Result<Chart, BlockProblem> {
    let source_name = settings.source_name();
    let is_bars = match settings.needed("type")? {
        "bar" => true,
        "line" => false,
        other => return Err(BlockProblem::UnknownType(other.to_owned())),
    };
    let unit = settings.value("unit").unwrap_or_default();
    if unit.chars().count() > LONGEST_UNIT {
        return Err(BlockProblem::LongUnit);
    }
    let x = place_of(settings.needed("x")?, &data.columns, &source_name)?;
    let columns: Vec<usize> = settings
        .columns("y")?
        .iter()
        .map(|name| place_of(name, &data.columns, &source_name))
        .collect::<Result<_, _>>()?;
    if columns.is_empty() {
        return Err(BlockProblem::NoSetting("y"));
    }
    if columns.len() > MOST_SERIES {
        return Err(BlockProblem::TooManySeries(columns.len()));
    }
    let bars = columns.len() * data.rows.len();
    if is_bars && bars > MOST_BARS {
        return Err(BlockProblem::TooManyBars(bars));
    }
    let series: Result<Vec<_>, _> = columns
        .iter()
        .map(|column| numbers_of(data, *column, &source_name))
        .collect();
    let series = series?;
    let places: Vec<Cow<'_, str>> = data.rows.iter().map(|row| row.cells[x].clone()).collect();
    let (scale, axis) = if is_bars {
        (scale_from_zero(&series), XAxis::in_slots(&places))
    } else {
        (scale_for_lines(&series), XAxis::for_lines(&places))
    };
    let letters = scale.marks().into_iter().map(|mark| {
        let words = with_unit(&scale.words(mark), unit);
        words.chars().count()
    });
    let drawing = Drawing {
        data,
        x,
        columns,
        series,
        unit,
        scale,
        axis,
        left: as_float(letters.max().unwrap_or_default()) * LETTER + 10.0,
    };
    let title = settings.value("title").unwrap_or_default();
    let marks = if is_bars {
        drawing.bars()
    } else {
        drawing.lines()
    };
    let is_thinned = !is_bars && data.rows.len() > MOST_POINTS;
    let mut html = drawing.around(title, &marks);
    if is_thinned {
        // Writing to a String cannot fail.
        let _ = writeln!(
            html,
            "<p class=\"note\">Drawn from the lowest and the highest of every few of {} rows.</p>",
            data.rows.len()
        );
    }
    let mut shown = vec![x];
    shown.extend(&drawing.columns);
    let table = table_html(data, &shown);
    let _ = writeln!(
        html,
        "<details>\n<summary>The numbers</summary>\n{table}</details>\n</figure>"
    );
    Ok(Chart { html, is_thinned })
}

/// The numbers in the column at `column`.
fn numbers_of(
    data: &CsvTable<'_>,
    column: usize,
    source_name: &str,
) -> Result<Vec<f64>, BlockProblem> {
    let of_row = |row: &crate::csv_table::CsvRow<'_>| {
        let cell = &row.cells[column];
        number(cell).ok_or_else(|| BlockProblem::NotANumber {
            source_name: source_name.to_owned(),
            line: row.line,
            column: data.columns[column].to_string(),
            cell: cell.to_string(),
        })
    };
    data.rows.iter().map(of_row).collect()
}

/// The scale for bars, whose length says how much each is.
fn scale_from_zero(series: &[Vec<f64>]) -> Scale {
    let (low, high) = range(series);
    Scale::over(low.min(0.0), high.max(0.0))
}

/// The scale for lines. It starts at zero too, unless every number is so close to the others that
/// the lines would look flat.
fn scale_for_lines(series: &[Vec<f64>]) -> Scale {
    let (low, high) = range(series);
    let farthest = low.abs().max(high.abs());
    if high - low < farthest / 5.0 {
        Scale::over(low, high)
    } else {
        scale_from_zero(series)
    }
}

/// The lowest and the highest number.
fn range(series: &[Vec<f64>]) -> (f64, f64) {
    let numbers = || series.iter().flatten().copied();
    (
        numbers().fold(f64::INFINITY, f64::min),
        numbers().fold(f64::NEG_INFINITY, f64::max),
    )
}

impl Drawing<'_> {
    /// How far down `number` stands.
    fn down(&self, number: f64) -> f64 {
        HEIGHT - UNDER - self.scale.share(number) * (HEIGHT - UNDER - OVER)
    }

    /// How far right a place from 0 to 1 is.
    fn right(&self, place: f64) -> f64 {
        self.left + place * (WIDTH - self.left - 12.0)
    }

    /// The whole figure around `marks`, up to where its table comes.
    fn around(&self, title: &str, marks: &str) -> String {
        let mut html = "<figure>\n".to_owned();
        let title = escaped(title);
        if !title.is_empty() {
            // Writing to a String cannot fail.
            let _ = writeln!(html, "<figcaption>{title}</figcaption>");
        }
        if self.columns.len() > 1 {
            html.push_str("<div class=\"key\">");
            for (index, column) in self.columns.iter().enumerate() {
                let name = escaped(&self.data.columns[*column]);
                let _ = write!(html, "<span><i class=\"s{}\"></i>{name}</span>", index + 1);
            }
            html.push_str("</div>\n");
        }
        let _ = writeln!(
            html,
            "<svg viewBox=\"0 0 {WIDTH} {HEIGHT}\" role=\"img\" aria-label=\"{title}\">"
        );
        for mark in self.scale.marks() {
            let down = self.down(mark);
            let words = escaped(&with_unit(&self.scale.words(mark), self.unit));
            let _ = writeln!(
                html,
                "<path class=\"mark\" d=\"M{:.1} {down:.1}H{WIDTH}\"/>\
                 <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{words}</text>",
                self.left,
                self.left - 6.0,
                down + 4.0
            );
        }
        html.push_str(marks);
        self.names_under(&mut html);
        html.push_str("</svg>\n");
        html
    }

    /// Writes the names under the chart, each cut to the room up to the next one.
    fn names_under(&self, html: &mut String) {
        let names = &self.axis.names;
        let room = match names.as_slice() {
            [(first, _), (second, _), ..] => self.right(*second) - self.right(*first),
            _ => WIDTH - self.left,
        };
        let mut letters = 1;
        while as_float(letters + 2) * LETTER < room {
            letters += 1;
        }
        for (place, name) in names {
            let shown = cut_in_the_middle(name, letters);
            // A name at the very edge would be cut in half.
            let half = as_float(shown.chars().count()) * LETTER / 2.0;
            let at = self.right(*place).min(WIDTH - half).max(half);
            let _ = writeln!(
                html,
                "<text x=\"{at:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{}</text>",
                HEIGHT - 8.0,
                escaped(&shown)
            );
        }
    }

    fn bars(&self) -> String {
        let mut html = String::new();
        let slot = self.right(1.0 / as_float(self.data.rows.len())) - self.left;
        let side_by_side = as_float(self.columns.len());
        let width = (slot * 0.7 / side_by_side).min(WIDEST_BAR);
        // One series can use the ground between its bars.
        let room = if self.columns.len() == 1 { slot } else { width };
        let has_labels = self.columns.len() * self.data.rows.len() <= MOST_LABELS
            && as_float(self.longest_number()) * LETTER <= room;
        for (row, place) in &self.axis.rows {
            let first = self.right(*place) - width * side_by_side / 2.0;
            for (index, numbers) in self.series.iter().enumerate() {
                let number = numbers[*row];
                let at = first + width * as_float(index);
                let words = escaped(&self.number_in(*row, index));
                // Writing to a String cannot fail.
                let _ = write!(
                    html,
                    "<path class=\"s{}\" d=\"{}\"><title>{}: {words}</title></path>",
                    index + 1,
                    self.bar(at, width, number),
                    escaped(&self.name_of(*row, index))
                );
                if has_labels {
                    // Over the zero line for a number below it, since the names stand under it.
                    let down = self.down(number.max(0.0)) - 5.0;
                    let _ = write!(
                        html,
                        "<text class=\"value\" x=\"{:.1}\" y=\"{down:.1}\" \
                         text-anchor=\"middle\">{words}</text>",
                        at + width / 2.0
                    );
                }
                html.push('\n');
            }
        }
        html
    }

    /// The number of the bar in `row` for the series at `index`, as the CSV has it.
    fn number_in(&self, row: usize, index: usize) -> String {
        with_unit(&self.data.rows[row].cells[self.columns[index]], self.unit)
    }

    /// What the bar in `row` for the series at `index` is of.
    fn name_of(&self, row: usize, index: usize) -> String {
        let name = &self.data.rows[row].cells[self.x];
        if self.columns.len() == 1 {
            name.to_string()
        } else {
            format!("{name}, {}", self.data.columns[self.columns[index]])
        }
    }

    /// How many letters the longest number over a bar has.
    fn longest_number(&self) -> usize {
        let rows = 0..self.data.rows.len();
        let letters = rows.flat_map(|row| {
            (0..self.columns.len()).map(move |index| self.number_in(row, index).chars().count())
        });
        letters.max().unwrap_or_default()
    }

    /// The outline of a bar from zero to `number`, which is round at its far end.
    fn bar(&self, at: f64, width: f64, number: f64) -> String {
        let (zero, end) = (self.down(0.0), self.down(number));
        // Some ground shows between two bars.
        let gap = if width > 4.0 { 1.0 } else { 0.0 };
        let (left, right) = (at + gap, at + width - gap);
        let round = 4.0_f64.min((zero - end).abs()).min((right - left) / 2.0);
        let before_end = if number < 0.0 {
            end - round
        } else {
            end + round
        };
        format!(
            "M{left:.1} {zero:.1}V{before_end:.1}Q{left:.1} {end:.1} {:.1} {end:.1}H{:.1}\
             Q{right:.1} {end:.1} {right:.1} {before_end:.1}V{zero:.1}Z",
            left + round,
            right - round
        )
    }

    fn lines(&self) -> String {
        let mut html = String::new();
        for (index, numbers) in self.series.iter().enumerate() {
            let points: Vec<(f64, f64)> = self
                .axis
                .rows
                .iter()
                .map(|(row, place)| (*place, numbers[*row]))
                .collect();
            let points = thinned(&points);
            let series = index + 1;
            if let [(place, number)] = points.as_slice() {
                // Writing to a String cannot fail.
                let _ = writeln!(
                    html,
                    "<circle class=\"s{series}\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\"/>",
                    self.right(*place),
                    self.down(*number)
                );
                continue;
            }
            let path: Vec<String> = points
                .iter()
                .map(|(place, number)| {
                    format!("{:.1} {:.1}", self.right(*place), self.down(*number))
                })
                .collect();
            let _ = writeln!(
                html,
                "<path class=\"line s{series}\" d=\"M{}\"/>",
                path.join("L")
            );
        }
        html
    }
}

/// `name` in at most `most` letters, which is one or more. Its start and its end stay, since names
/// beside each other often have the same start.
fn cut_in_the_middle(name: &str, most: usize) -> String {
    let letters = name.chars().count();
    if letters <= most {
        return name.to_owned();
    }
    let end = (most - 1) / 2;
    let start = name.chars().take(most - 1 - end);
    let mut cut: String = start.chain(['…']).collect();
    cut.extend(name.chars().skip(letters - end));
    cut
}

/// `points`, or when they are too many the lowest and the highest of each step along them, so that
/// no peak is lost.
fn thinned(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    if points.len() <= MOST_POINTS {
        return points.to_vec();
    }
    let step = points.len().div_ceil(MOST_POINTS / 2);
    let mut kept = Vec::new();
    for part in points.chunks(step) {
        let by_number = |one: &&(f64, f64), other: &&(f64, f64)| one.1.total_cmp(&other.1);
        let ends = [part.iter().min_by(by_number), part.iter().max_by(by_number)];
        let mut ends: Vec<(f64, f64)> = ends.into_iter().flatten().copied().collect();
        ends.sort_by(|one, other| one.0.total_cmp(&other.0));
        ends.dedup();
        kept.extend(ends);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_keeps_its_start_and_its_end() {
        for (most, cut) in [
            (11, "Halter 0.12"),
            (10, "Halte…0.12"),
            (4, "Ha…2"),
            (3, "H…2"),
            (2, "H…"),
            (1, "…"),
        ] {
            assert_eq!(cut_in_the_middle("Halter 0.12", most), cut);
        }
        assert_eq!(cut_in_the_middle("ééééé", 4), "éé…é");
    }
}
