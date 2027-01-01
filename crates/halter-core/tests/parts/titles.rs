//! The parts that the titles of a model make of the work.

use halter_core::part_titles::{TitledPart, parts_by_titles};

use super::*;

/// The line about a call for a title that was told of the steps up to the one at `through`. A part
/// begins with the one at `from`, if one does.
fn titled(through: usize, from: Option<usize>, title: &str) -> Vec<Value> {
    let mut line = json!({"type": "part_titled", "model": "example-model-1",
        "through_seq": seq_of(through), "title": title, "so_far": "", "usage": null,
        "cost_usd": null, "failure": null});
    if let Some(from) = from {
        line["new_part_from"] = json!(seq_of(from));
    }
    vec![line]
}

fn failed(through: usize) -> Vec<Value> {
    let mut line = titled(through, None, "");
    line[0]["failure"] = json!({"reason": "not_usable"});
    line
}

/// The `seq` of the line that starts the step at `place`, in a record where every step has two lines and
/// no title comes before it that its own line tells of.
fn seq_of(place: usize) -> usize {
    2 + 2 * place
}

/// The parts of a prompt with the steps `done`, after which the `titles` came.
fn parts(done: &[Vec<Value>], titles: &[Vec<Value>]) -> Vec<(Range<usize>, Option<String>)> {
    let lines = record(&[done, titles].concat());
    let path: Vec<_> = lines.iter().collect();
    let parts = parts_by_titles(&path, &Steps::of_prompt(&path, 1));
    let parts = parts.into_iter();
    parts
        .map(|TitledPart { steps, title }| (steps, title))
        .collect()
}

/// Work with three rounds of checks.
fn work() -> [Vec<Value>; 6] {
    [
        edit("dates.py"),
        passes("pytest"),
        edit("dates.py"),
        passes("pytest"),
        edit("calendar.py"),
        passes("pytest"),
    ]
}

fn named(steps: Range<usize>, title: &str) -> (Range<usize>, Option<String>) {
    (steps, Some(title.to_owned()))
}

#[test]
fn a_title_stands_for_its_steps_and_the_ones_that_nobody_was_asked_about_go_on_with_it() {
    assert_eq!(
        parts(&work(), &[titled(2, Some(0), "Mend the dates")]),
        [named(0..6, "Mend the dates")]
    );
    let two = [
        titled(1, Some(0), "Find the wrong date"),
        titled(4, Some(3), "Mend the dates"),
    ];
    assert_eq!(
        parts(&work(), &two),
        [
            named(0..3, "Find the wrong date"),
            named(3..6, "Mend the dates")
        ]
    );
}

#[test]
fn a_part_that_goes_on_takes_the_newer_title_and_keeps_its_steps() {
    let titles = [
        titled(1, Some(0), "Look at the dates"),
        titled(3, Some(2), "Mend the dates"),
        titled(5, None, "Mend the dates and the calendar"),
    ];
    assert_eq!(
        parts(&work(), &titles),
        [
            named(0..2, "Look at the dates"),
            named(2..6, "Mend the dates and the calendar")
        ]
    );
}

#[test]
fn checks_part_the_work_where_there_is_no_title_or_the_last_call_failed() {
    let untitled = |parts: &[Range<usize>]| -> Vec<(Range<usize>, Option<String>)> {
        parts.iter().map(|steps| (steps.clone(), None)).collect()
    };
    assert_eq!(parts(&work(), &[]), untitled(&[0..2, 2..4, 4..6]));
    assert_eq!(parts(&work(), &[failed(3)]), untitled(&[0..2, 2..4, 4..6]));
    assert_eq!(parts(&[], &[]), []);

    let then_failed = [titled(1, Some(0), "Mend the dates"), failed(3)];
    assert_eq!(
        parts(&work(), &then_failed),
        [vec![named(0..2, "Mend the dates")], untitled(&[2..4, 4..6])].concat()
    );
    let then_well = [&then_failed[..], &[titled(5, Some(4), "Mend the calendar")]].concat();
    assert_eq!(
        parts(&work(), &then_well),
        [
            named(0..4, "Mend the dates"),
            named(4..6, "Mend the calendar")
        ]
    );
}

#[test]
fn a_part_that_went_on_keeps_all_its_steps_when_the_next_call_fails() {
    let titles = [
        titled(1, Some(0), "Look at the dates"),
        titled(3, None, "Mend the dates"),
        failed(5),
    ];
    assert_eq!(
        parts(&work(), &titles),
        [named(0..4, "Mend the dates"), (4..6, None)]
    );
}

#[test]
fn the_first_title_covers_the_first_step_whatever_its_line_says() {
    for from in [None, Some(1)] {
        assert_eq!(
            parts(&work(), &[titled(5, from, "Mend the dates")]),
            [named(0..6, "Mend the dates")]
        );
    }
}

#[test]
fn a_part_can_not_begin_with_a_step_that_an_earlier_call_was_told_of() {
    let titles = [
        titled(3, Some(0), "Mend the dates"),
        titled(5, Some(1), "Mend the calendar"),
    ];
    assert_eq!(parts(&work(), &titles), [named(0..6, "Mend the calendar")]);
}

#[test]
fn a_title_for_an_earlier_prompt_says_nothing_of_this_one() {
    let next = json!({"type": "prompt_started", "prompt": 2, "text": "and the leap years"});
    let late = titled(0, Some(0), "Mend the dates");
    let all = [vec![edit("dates.py"), vec![next], edit("leap.py"), late]].concat();
    let lines = record(&all);
    let path: Vec<_> = lines.iter().collect();
    let titles = |prompt_started: usize| {
        let parts = parts_by_titles(&path, &Steps::of_prompt(&path, prompt_started));
        parts.into_iter().map(|part| part.title).collect::<Vec<_>>()
    };
    assert_eq!(titles(1), [Some("Mend the dates".to_owned())]);
    assert_eq!(titles(4), [None]);
}
