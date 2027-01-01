//! Tests of the charts and tables that a page makes from a CSV.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use halter_pages::{Document, DocumentError, MOST_CSV, document, named_files};

const RUNS: &str = "agent,solved,cost\nHalter,80,31\n<b>mini</b>,74,27.5\n";

fn page(markdown: &str, csv: &str) -> Result<Document, DocumentError> {
    let files = BTreeMap::from([("runs.csv".to_owned(), csv.as_bytes().to_vec())]);
    document(markdown, &files)
}

fn content(markdown: &str, csv: &str) -> String {
    page(markdown, csv).expect("the block is right").content
}

fn problem(markdown: &str, csv: &str) -> String {
    let failed = page(markdown, csv).expect_err("the block has a mistake");
    failed.to_string()
}

/// What stands between each `start` in `html` and the `end` after it.
fn between<'a>(html: &'a str, start: &str, end: &str) -> Vec<&'a str> {
    html.split(start)
        .skip(1)
        .filter_map(|rest| Some(rest.split_once(end)?.0))
        .collect()
}

/// The numbers in the first drawn line or bar of `class`.
fn drawn(html: &str, class: &str) -> Vec<f64> {
    let path = between(html, &format!("class=\"{class}\" d=\""), "\"");
    path[0]
        .split(|character: char| character.is_alphabetic() || character == ' ')
        .filter_map(|number| number.parse().ok())
        .collect()
}

#[test]
fn a_table_shows_the_rows_of_a_file() {
    let html = content("```table\ndata: runs.csv\n```\n", RUNS);
    assert_eq!(
        html,
        "<div class=\"wide\">\n<table><thead><tr><th>agent</th><th class=\"number\">solved</th>\
         <th class=\"number\">cost</th></tr></thead><tbody>\n\
         <tr><td>Halter</td><td class=\"number\">80</td><td class=\"number\">31</td></tr>\n\
         <tr><td>&lt;b&gt;mini&lt;/b&gt;</td><td class=\"number\">74</td>\
         <td class=\"number\">27.5</td></tr>\n</tbody></table>\n</div>\n"
    );
    let html = content(
        "```table\ndata: runs.csv\ncolumns: cost, \"agent\"\n```\n",
        RUNS,
    );
    assert_eq!(
        between(&html, "<tr>", "</tr>")[1],
        "<td class=\"number\">31</td><td>Halter</td>"
    );
}

#[test]
fn a_long_table_shows_its_first_rows_and_says_so() {
    let rows = |count: usize| "a\n".to_owned() + &"1\n".repeat(count);
    let markdown = "One\n\n```table\ndata: runs.csv\n```\n";
    let all = page(markdown, &rows(200)).unwrap();
    assert_eq!(all.content.matches("<td").count(), 200);
    assert!(!all.content.contains("rows."));
    assert_eq!(all.left_out, Vec::<String>::new());
    let part = page(markdown, &rows(1234)).unwrap();
    assert_eq!(part.content.matches("<td").count(), 200);
    assert!(part.content.contains(">The first 200 of 1234 rows.</p>"));
    assert_eq!(
        part.left_out,
        ["The table in line 3 shows the first 200 of its 1234 rows."]
    );
}

#[test]
fn bars_are_as_high_as_their_numbers_from_zero() {
    let markdown = "```chart\ntype: bar\ndata: runs.csv\nx: agent\ny: solved, cost\n\
        title: Tasks & <costs>\n```\n";
    let html = content(markdown, RUNS);
    assert!(html.contains("<figcaption>Tasks &amp; &lt;costs&gt;</figcaption>"));
    assert!(
        html.contains("<i class=\"s1\"></i>solved</span><span><i class=\"s2\"></i>cost</span>")
    );
    let (solved, cost) = (drawn(&html, "s1"), drawn(&html, "s2"));
    // The second number is where the bar starts, and the fifth its far end.
    let height = |bar: &[f64]| bar[1] - bar[4];
    assert!((solved[1] - 272.0).abs() < 0.1, "{solved:?}");
    assert!((height(&solved) - 254.0).abs() < 0.1, "{solved:?}");
    assert!(
        (height(&cost) - 254.0 * 31.0 / 80.0).abs() < 0.1,
        "{cost:?}"
    );
    // They stand beside each other with some ground between them.
    let ends: Vec<f64> = [&solved, &cost].map(|bar| bar[0]).to_vec();
    assert!((ends[1] - ends[0] - 40.0).abs() < 0.1, "{ends:?}");
    assert_eq!(
        between(&html, "class=\"value\"", "/text>")
            .iter()
            .filter_map(|text| text.split(['>', '<']).nth(1))
            .collect::<Vec<_>>(),
        ["80", "31", "74", "27.5"]
    );
    assert_eq!(
        between(&html, "<title>", "</title>"),
        [
            "Halter, solved: 80",
            "Halter, cost: 31",
            "&lt;b&gt;mini&lt;/b&gt;, solved: 74",
            "&lt;b&gt;mini&lt;/b&gt;, cost: 27.5"
        ]
    );
    assert_eq!(
        between(&html, "text-anchor=\"end\">", "<"),
        ["0", "20", "40", "60", "80"]
    );
    assert_eq!(
        between(&html, "text-anchor=\"middle\">", "<"),
        [
            "80",
            "31",
            "74",
            "27.5",
            "Halter",
            "&lt;b&gt;mini&lt;/b&gt;"
        ]
    );
    let table = html.split_once("<summary>The numbers</summary>").unwrap().1;
    assert_eq!(table.matches("<tr>").count(), 3);
    assert!(
        table.ends_with("</div>\n</details>\n</figure>\n"),
        "{table}"
    );
}

#[test]
fn a_bar_below_zero_hangs_from_it() {
    let markdown = "```chart\ntype: bar\nx: a\ny: b\nunit: $\n\na,b\nx,-10\ny,30\n```\n";
    let html = content(markdown, "");
    let bar = drawn(&html, "s1");
    let marks = between(&html, "text-anchor=\"end\">", "<");
    assert_eq!(marks, ["-$10", "$0", "$10", "$20", "$30"]);
    // A quarter of the drawing is below zero.
    assert!((bar[1] - (272.0 - 254.0 / 4.0)).abs() < 0.1, "{bar:?}");
    assert!((bar[4] - 272.0).abs() < 0.1, "{bar:?}");
    // Its number stands over the zero line, clear of the name under it.
    let label = between(&html, "class=\"value\" ", ">")[0];
    assert!(label.contains("y=\"203.5\""), "{label}");
    assert_eq!(between(&html, "<title>", "<"), ["x: -$10", "y: $30"]);
}

#[test]
fn bars_of_two_series_stand_in_pairs_over_their_name() {
    let markdown = "```chart\ntype: bar\nx: a\ny: b, c\n\na,b,c\none,100,-50\ntwo,1,99\n```\n";
    let html = content(markdown, "");
    // Each bar is round at its far end, less so when it is short, with some ground beside it.
    assert_eq!(
        between(&html, "<path class=\"s", "</text>"),
        [
            "1\" d=\"M161.2 187.3V22.0Q161.2 18.0 165.2 18.0H195.2Q199.2 18.0 199.2 22.0V187.3Z\">\
             <title>one, b: 100</title></path><text class=\"value\" x=\"180.2\" y=\"13.0\" \
             text-anchor=\"middle\">100",
            "2\" d=\"M201.2 187.3V268.0Q201.2 272.0 205.2 272.0H235.2Q239.2 272.0 239.2 268.0V187.3Z\">\
             <title>one, c: -50</title></path><text class=\"value\" x=\"220.2\" y=\"182.3\" \
             text-anchor=\"middle\">-50",
            "1\" d=\"M499.8 187.3V187.3Q499.8 185.6 501.4 185.6H536.1Q537.8 185.6 537.8 187.3V187.3Z\">\
             <title>two, b: 1</title></path><text class=\"value\" x=\"518.8\" y=\"180.6\" \
             text-anchor=\"middle\">1",
            "2\" d=\"M539.8 187.3V23.7Q539.8 19.7 543.8 19.7H573.8Q577.8 19.7 577.8 23.7V187.3Z\">\
             <title>two, c: 99</title></path><text class=\"value\" x=\"558.8\" y=\"14.7\" \
             text-anchor=\"middle\">99",
        ]
    );
    assert!(html.contains("x=\"200.2\" y=\"292.0\" text-anchor=\"middle\">one<"));
    assert!(html.contains("x=\"538.8\" y=\"292.0\" text-anchor=\"middle\">two<"));
}

#[test]
fn a_narrow_bar_is_round_only_as_far_as_its_middle() {
    let rows = "x,5,9\n".repeat(40);
    let markdown = format!("```chart\ntype: bar\nx: a\ny: b, c\n\na,b,c\n{rows}```\n");
    let html = content(&markdown, "");
    let bar = drawn(&html, "s1");
    let (left, straight, end, right) = (bar[0], bar[2], bar[4], bar[8]);
    // 40 rows on 677.3 leave each pair 70% of 16.9, and each bar loses 2 of its 5.9 to the ground.
    assert!((right - left - 3.9).abs() < 0.11, "{bar:?}");
    assert!((straight - end - 2.0).abs() < 0.11, "{bar:?}");
}

#[test]
fn names_that_would_touch_are_cut() {
    let long = "n".repeat(120);
    let letters = |rows: usize| {
        let rows = format!("{long},5\n").repeat(rows);
        let markdown = format!("```chart\ntype: bar\nx: a\ny: b\n\na,b\n{rows}```\n");
        let html = content(&markdown, "");
        let name = html.rsplit_once("</text>").unwrap().0;
        name.rsplit_once('>').unwrap().1.chars().count()
    };
    // A letter is 7 wide, and two stay free between names.
    assert_eq!((letters(1), letters(2), letters(3)), (99, 48, 31));
}

#[test]
fn a_chart_takes_six_columns_and_a_unit_of_20_letters() {
    let chart = |columns: &str, unit: usize| {
        let unit = "u".repeat(unit);
        let markdown = format!(
            "```chart\ntype: line\nx: a\ny: {columns}\nunit: {unit}\n\na,b,c,d,e,f,g,h\n\
             1,1,1,1,1,1,1,1\n```\n"
        );
        page(&markdown, "").is_ok()
    };
    assert!(chart("b, c, d, e, f, g", 20));
    assert!(!chart("b, c, d, e, f, g, h", 20));
    assert!(!chart("b", 21));
}

#[test]
fn the_names_at_the_edges_of_a_chart_stay_whole() {
    let markdown = "```chart\ntype: line\nx: a\ny: b\n\na,b\n1000001,1\n1000005,2\n```\n";
    let html = content(markdown, "");
    let names = between(&html, "<text x=\"", "</text>");
    // Nine letters of 7 around 688.5 end at the right side, which is at 720.
    let (first, last) = (names[names.len() - 5], names[names.len() - 1]);
    assert_eq!(last, "688.5\" y=\"292.0\" text-anchor=\"middle\">1.000005M");
    assert!(first.ends_with(">1.000001M"), "{first}");
    let narrow = markdown
        .replace("1000001", "1000000001")
        .replace("1000005", "1000000005");
    let html = content(&narrow, "");
    let names = between(&html, "<text x=\"", "</text>");
    let first = names[names.len() - 5];
    assert_eq!(
        first,
        "42.0\" y=\"292.0\" text-anchor=\"middle\">1.000000001B"
    );
}

#[test]
fn many_bars_have_no_numbers_over_them() {
    let chart = |rows: usize| {
        let csv = (0..rows).fold("a,b\n".to_owned(), |mut csv, row| {
            let _ = writeln!(csv, "a very long name {row},{row}");
            csv
        });
        page(
            "```chart\ntype: bar\ndata: runs.csv\nx: a\ny: b\n```\n",
            &csv,
        )
    };
    assert_eq!(
        chart(16)
            .unwrap()
            .content
            .matches("class=\"value\"")
            .count(),
        16
    );
    let html = chart(17).unwrap().content;
    assert_eq!(html.matches("class=\"value\"").count(), 0);
    assert_eq!(html.matches("<title>").count(), 17);
    // One name in three, and each cut to the room up to the next one.
    let names = between(&html, "text-anchor=\"middle\">", "<");
    assert_eq!(names.len(), 6);
    assert_eq!(names[0], "a very l… name 0");
    assert_eq!(names[5], "a very l…name 15");
    // With a series alone there is nothing to tell apart.
    assert!(!html.contains("class=\"key\""));
    // The narrowest bars take up what little room they have.
    let html = chart(200).unwrap().content;
    let bars = between(&html, "class=\"s1\" d=\"M", " ");
    let across: Vec<f64> = bars.iter().filter_map(|bar| bar.parse().ok()).collect();
    let step = across[100] - across[99];
    let first = drawn(&html, "s1");
    let width = first[8] - first[0];
    assert!((width - 0.7 * step).abs() < 0.11, "{width} of {step}");
    assert_eq!(
        chart(201).unwrap_err().to_string(),
        "the chart in line 1: it would have 201 bars, and a chart has room for 200; use lines or \
         fewer rows"
    );
}

#[test]
fn a_line_goes_through_every_number_at_its_time() {
    let csv = "day,a,b\n2026-12-01,0,100\n2026-12-05,100,50\n2026-12-02,50,0\n";
    let html = content(
        "```chart\ntype: line\ndata: runs.csv\nx: day\ny: a, b\nunit: %\n```\n",
        csv,
    );
    let marks = between(&html, "text-anchor=\"end\">", "<");
    assert_eq!(marks, ["0%", "25%", "50%", "75%", "100%"]);
    // The longest of them has four letters, which leaves 38 at the left and 12 at the right.
    let across = |place: f64| 38.0 + place * 670.0;
    let line = drawn(&html, "line s1");
    let wanted = [across(0.0), 272.0, across(0.25), 145.0, across(1.0), 18.0];
    for (found, wanted) in line.iter().zip(wanted) {
        assert!((found - wanted).abs() < 0.1, "{line:?}");
    }
    assert_eq!(line.len(), 6);
    assert_eq!(drawn(&html, "line s2").len(), 6);
    assert_eq!(
        between(&html, "text-anchor=\"middle\">", "<"),
        ["Dec 1", "Dec 2", "Dec 3", "Dec 4", "Dec 5"]
    );
}

#[test]
fn close_numbers_get_a_scale_of_their_own() {
    let marks = |numbers: &str| {
        let html = content(
            "```chart\ntype: line\ndata: runs.csv\nx: a\ny: b\n```\n",
            &format!("a,b\n{numbers}"),
        );
        between(&html, "text-anchor=\"end\">", "<").join(" ")
    };
    assert_eq!(
        marks("x,1000\ny,1010\n"),
        "1,000 1,002.5 1,005 1,007.5 1,010"
    );
    assert_eq!(marks("x,80\ny,100\n"), "0 25 50 75 100");
    assert_eq!(marks("x,-100\ny,-99\n"), "-100 -99.75 -99.5 -99.25 -99");
}

#[test]
fn one_point_is_a_dot() {
    let html = content(
        "```chart\ntype: line\nx: a\ny: b\n\na,b\n2026-12-01,5\n```\n",
        "",
    );
    assert_eq!(html.matches("<circle class=\"s1\"").count(), 1);
    assert!(!html.contains("NaN"), "{html}");
}

#[test]
fn a_long_line_keeps_its_peaks_and_says_that_it_is_thinned() {
    let csv = |rows: usize| {
        (0..rows).fold("a,b\n".to_owned(), |mut csv, row| {
            let number = if row == 777 { 1000 } else { row % 7 };
            let _ = writeln!(csv, "{row},{number}");
            csv
        })
    };
    let markdown = "```chart\ntype: line\ndata: runs.csv\nx: a\ny: b\n```\n";
    let whole = page(markdown, &csv(1000)).unwrap();
    assert_eq!(drawn(&whole.content, "line s1").len(), 2000);
    assert_eq!(whole.left_out, Vec::<String>::new());
    let thinned = page(markdown, &csv(12_345)).unwrap();
    let points = drawn(&thinned.content, "line s1");
    assert!((1000..=2000).contains(&points.len()), "{}", points.len());
    let peaks = points
        .iter()
        .skip(1)
        .step_by(2)
        .filter(|down| **down < 19.0);
    assert_eq!(peaks.count(), 1);
    let across: Vec<f64> = points.iter().step_by(2).copied().collect();
    assert!(across.is_sorted());
    assert!(
        thinned
            .content
            .contains("Drawn from the lowest and the highest of every few of 12345")
    );
    assert_eq!(
        thinned.left_out,
        ["The chart in line 1 draws the lowest and the highest of every few of its 12345 rows."]
    );
}

#[test]
fn a_mistake_in_a_block_is_named_with_its_place() {
    let chart = |settings: &str| problem(&format!("# A\n\n```chart\n{settings}\n```\n"), RUNS);
    let start = "the chart in line 3: ";
    for (settings, wanted) in [
        (
            "type line",
            "\"type line\" is no setting; write each as \"name: value\", and the CSV after an empty line",
        ),
        (
            "colour: red",
            "it has no setting \"colour\", only type, data, x, y, title, unit",
        ),
        ("x: a\nx: b", "it sets x twice"),
        ("data: runs.csv", "it needs the setting type"),
        (
            "data: runs.csv\ntype: pie",
            "the type is \"pie\", and it has to be line or bar",
        ),
        ("data: runs.csv\ntype: bar\nx:", "it needs the setting x"),
        (
            "data: runs.csv\ntype: bar\nx: agent",
            "it needs the setting y",
        ),
        (
            "data: runs.csv\ntype: bar\nx: agent\ny: ,",
            "it needs the setting y",
        ),
        (
            "type: bar",
            "it needs either data, with the path of a CSV, or the CSV itself after an empty line",
        ),
        (
            "data: runs.csv\n\na,b\n1,2",
            "it needs either data, with the path of a CSV, or the CSV itself after an empty line",
        ),
        (
            "data: other.csv\ntype: bar",
            "the file other.csv is missing",
        ),
        (
            "data: runs.csv\ntype: bar\nx: agent\ny: Solved",
            "runs.csv has no column \"Solved\"; it has agent, solved, cost",
        ),
        (
            "data: runs.csv\ntype: bar\nx: solved\ny: agent",
            "runs.csv has \"Halter\" in line 2, column \"agent\", which is no number",
        ),
        (
            "type: line\nx: a\ny: b\n\na,b\n1,2\n\n2,",
            "the CSV has \"\" in line 4, column \"b\", which is no number",
        ),
        (
            "type: line\nx: a\ny: b\n\na,b\n1,2,3",
            "the CSV has 3 cells in line 2, and 2 columns",
        ),
        (
            "type: line\nx: a\ny: a,b,c,d,e,f,g\n\na,b,c,d,e,f,g\n1,1,1,1,1,1,1",
            "it has 7 columns under y, and a chart shows at most 6",
        ),
        (
            "data: runs.csv\ntype: bar\nx: agent\ny: cost, solved, cost",
            "the setting y names the column \"cost\" twice",
        ),
        (
            "data: runs.csv\ntype: bar\nx: agent\ny: cost, \"solved",
            "the setting y has a quote that nothing closes",
        ),
        (
            "data: runs.csv\ntype: bar\nx: agent\ny: cost\nunit: dollars for every run",
            "its unit has more than 20 letters; put it in the title",
        ),
    ] {
        assert_eq!(chart(settings), format!("{start}{wanted}"));
    }
    assert_eq!(
        problem("```table\ndata: runs.csv\nx: a\n```\n", RUNS),
        "the table in line 1: it has no setting \"x\", only data, columns"
    );
    let wide: Vec<String> = (0..32).map(|column| format!("c{column}")).collect();
    let wide = wide.join(",");
    let message = problem(
        "```table\ndata: runs.csv\ncolumns: x\n```\n",
        &format!("{wide}\n{wide}"),
    );
    assert!(message.ends_with("c28, c29 and 2 more"), "{message}");
}

#[test]
fn a_failure_repeats_only_the_start_of_a_long_text() {
    let long = "x".repeat(100_000);
    let chart = |settings: &str, csv: &str| {
        problem(
            &format!("```chart\ndata: runs.csv\ntype: bar\n{settings}\n```\n"),
            csv,
        )
    };
    let csv = format!("{long},b\n1,{long}\n");
    for (settings, csv) in [
        ("x: day\ny: b", csv.as_str()),
        ("x: b\ny: b", &csv),
        (&long, RUNS),
        (&format!("{long}: 1"), RUNS),
        (&format!("x: {long}"), RUNS),
        (&format!("x: agent\ny: {long}, {long}"), RUNS),
    ] {
        let message = chart(settings, csv);
        assert!(message.len() < 300, "{}", message.len());
        assert!(message.contains(&format!("{}…", "x".repeat(60))));
    }
    let start = format!(
        "the table in line 1: the file {}… is missing",
        "x".repeat(300)
    );
    assert_eq!(
        problem(&format!("```table\ndata: {long}\n```\n"), ""),
        start
    );
    let files = BTreeMap::from([(long.clone(), b"a\n\xff".to_vec())]);
    let failed = document(&format!("```table\ndata: {long}\n```\n"), &files);
    let message = failed.unwrap_err().to_string();
    assert!(message.contains("x… is not UTF-8"), "{}", message.len());
    assert!(message.len() < 400, "{}", message.len());
    let message = problem(&format!("```chart\ntype: {long}\n\na\n1\n```\n"), "");
    assert!(message.len() < 300, "{}", message.len());
}

#[test]
fn columns_in_quotes_can_hold_commas() {
    let csv = "agent,\"solved, of 100\",'cost\nHalter,80,31\n";
    for (columns, wanted) in [
        ("agent, \"solved, of 100\"", ["Halter", "80"]),
        ("\"solved, of 100\", \"agent\"", ["80", "Halter"]),
        ("'agent', 'cost", ["Halter", "31"]),
    ] {
        let html = content(
            &format!("```table\ndata: runs.csv\ncolumns: {columns}\n```\n"),
            csv,
        );
        let row = between(&html, "<tr>", "</tr>")[1];
        let cells: Vec<_> = between(row, "<td", "</td>")
            .iter()
            .map(|cell| cell.rsplit('>').next().unwrap())
            .collect();
        assert_eq!(cells, wanted, "{columns}");
    }
    let html = content(
        "```chart\ntype: bar\ndata: 'runs.csv'\nx: \"agent\"\ny: \"solved, of 100\"\n```\n",
        csv,
    );
    assert_eq!(between(&html, "<title>", "<"), ["Halter: 80"]);
}

#[test]
fn a_table_has_at_most_a_hundred_columns() {
    let csv = |count: usize| {
        let names: Vec<String> = (0..count).map(|column| format!("c{column}")).collect();
        let names = names.join(",");
        format!("{names}\n{names}\n")
    };
    let table = "```table\ndata: runs.csv\n```\n";
    assert_eq!(content(table, &csv(100)).matches("<th>").count(), 100);
    assert_eq!(
        problem(table, &csv(101)),
        "the table in line 1: it would have 101 columns, and a table has room for 100; name some \
         under columns"
    );
    let named = "```table\ndata: runs.csv\ncolumns: c100\n```\n";
    assert_eq!(content(named, &csv(101)).matches("<th>").count(), 1);
}

#[test]
fn numbers_over_bars_show_only_where_they_fit() {
    let labels = |y: &str, csv: &str| {
        let chart = format!("```chart\ntype: bar\ndata: runs.csv\nx: a\ny: {y}\n```\n");
        content(&chart, csv).matches("class=\"value\"").count()
    };
    let long = "a,b,c\nx,0.8333333333333334,0.25\ny,0.75,0.5\n";
    assert_eq!(labels("b", long), 2);
    assert_eq!(labels("b, c", long), 0);
    // A bar beside another is 40 wide, which has room for five letters.
    assert_eq!(labels("b, c", "a,b,c\nx,12345,1\n"), 2);
    assert_eq!(labels("b, c", "a,b,c\nx,123456,1\n"), 0);
}

#[test]
fn a_file_is_named_as_it_is_read() {
    let markdown = "```table\ndata: a\u{2068}b\u{2069}.csv\n```\n";
    let names = named_files(markdown);
    assert_eq!(names, ["a\u{2068}b\u{2069}.csv"]);
    let files = names
        .into_iter()
        .map(|name| (name, "x\n\u{202e}1\n".into()))
        .collect();
    let html = document(markdown, &files).unwrap().content;
    assert!(html.contains("<td>1</td>"), "{html}");
}

#[test]
fn a_csv_that_is_too_large_or_no_text_is_refused() {
    let table = "```table\ndata: runs.csv\n```\n";
    let with = |markdown: &str, csv: Vec<u8>| {
        let files = BTreeMap::from([("runs.csv".to_owned(), csv)]);
        document(markdown, &files).map(|page| page.content.len())
    };
    assert_eq!(MOST_CSV, 10_485_760);
    let mut large = b"a,b\n1,\"".to_vec();
    large.resize(MOST_CSV - 1, b'x');
    large.push(b'"');
    let one_column = "```table\ndata: runs.csv\ncolumns: a\n```\n";
    assert!(with(&one_column.repeat(5), large.clone()).is_ok());
    assert_eq!(
        with(&one_column.repeat(6), large.clone()),
        Err(DocumentError::TooMuchData)
    );
    large.push(b'x');
    assert_eq!(
        with(table, large).unwrap_err().to_string(),
        "the table in line 1: runs.csv has more than 10 MB"
    );
    assert_eq!(
        with(table, b"a\n\xff".to_vec()).unwrap_err().to_string(),
        "the table in line 1: runs.csv is not UTF-8 text"
    );
    let wide = format!("a\n{}\n", "x".repeat(1_000_000));
    assert_eq!(
        with(&table.repeat(22), wide.into_bytes()),
        Err(DocumentError::PageTooLarge)
    );
}

#[test]
fn the_files_of_blocks_are_named_in_order_with_the_pictures() {
    let markdown = "![](a.png)\n\n```chart\ndata: \"a b%20.csv\"\n```\n\n```table\ndata: d.csv\n```\n\n\
        ```table\ndata: d.csv\n```\n\n```table\nbad\ndata: e.csv\n```\n\n```yaml\ndata: f.csv\n```\n\n\
        ```table\n\na\n1\n```\n\n    data: g.csv\n\n![](b.png)\n";
    assert_eq!(
        named_files(markdown),
        ["a.png", "a b%20.csv", "d.csv", "b.png"]
    );
}
