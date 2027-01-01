//! Tests for what the record says of the checkboxes that the work ticked.

use halter_core::rewind::checkbox_file::{TestsAtTick, named_files, tests_at_tick};

use super::*;

/// A step that ticks an item in the list of the work.
fn tick(before: &str, after: &str) -> Vec<Value> {
    around(edit("todo.md"), before, after)
}

#[test]
fn the_tests_at_a_tick_are_the_last_run_with_every_change_made() {
    let stopped = || ended("pytest", "cancelled");
    let script = |before, after| around(ran("python3 make.py", 0, ""), before, after);
    for (done, list_steps, tests) in [
        (
            vec![tick("1", "2")],
            vec![0],
            TestsAtTick::NoneAfterTheChange,
        ),
        (
            vec![edit("a.py"), fails("pytest"), tick("1", "2")],
            vec![2],
            TestsAtTick::Ran(1),
        ),
        (
            vec![passes("pytest"), edit("a.py"), tick("1", "2")],
            vec![2],
            TestsAtTick::NoneAfterTheChange,
        ),
        // A tick before this one leaves the work as it was.
        (
            vec![
                passes("pytest"),
                tick("1", "2"),
                ran("ls", 0, "a.py"),
                tick("2", "3"),
            ],
            vec![1, 3],
            TestsAtTick::Ran(0),
        ),
        // The step that ticks the item also changed the work.
        (
            vec![passes("pytest"), script("1", "2")],
            vec![],
            TestsAtTick::NoneAfterTheChange,
        ),
        // It also ran the tests.
        (
            vec![
                edit("a.py"),
                around(passes("pytest && ./tick.sh"), "1", "2"),
            ],
            vec![1],
            TestsAtTick::Ran(1),
        ),
        (
            vec![passes("pytest"), stopped(), tick("1", "2")],
            vec![2],
            TestsAtTick::Ran(0),
        ),
        (
            vec![
                passes("pytest"),
                ended("pytest", "timed_out"),
                tick("1", "2"),
            ],
            vec![2],
            TestsAtTick::Ran(1),
        ),
        // Tests of the old code say nothing of the new one.
        (
            vec![
                fails("pytest"),
                ran("git stash", 0, ""),
                passes("pytest"),
                ran("git stash pop", 0, ""),
                tick("1", "2"),
            ],
            vec![4],
            TestsAtTick::Ran(0),
        ),
        (
            vec![
                passes("pytest"),
                ran("git stash", 0, ""),
                edit("b.py"),
                ran("git stash pop", 0, ""),
                tick("1", "2"),
            ],
            vec![4],
            TestsAtTick::NoneAfterTheChange,
        ),
    ] {
        let steps = steps(&done);
        let list_steps = list_steps.into_iter().collect();
        let found = tests_at_tick(&steps, done.len() - 1, &list_steps);
        assert_eq!(found, tests, "{done:?}");
    }
}

#[test]
fn the_last_command_passes_over_a_change_of_only_the_list() {
    let done = [edit("a.py"), passes("pytest"), tick("1", "2")];
    let last = |only_changed_list: &[usize]| {
        last_command(&steps(&done), &only_changed_list.iter().copied().collect())
    };
    assert_eq!(last(&[]), Some(LastCommand::NoneAfterTheChange));
    assert_eq!(last(&[2]), Some(LastCommand::Ran(1)));
}

#[test]
fn a_list_is_looked_for_only_where_a_message_names_it_and_every_snapshot_is_there() {
    let changed = [around(edit("a.py"), "1", "2")];
    assert!(named_files("work through todo.md", &steps(&changed)).is_some());
    assert_eq!(named_files("fix the dates", &steps(&changed)), None);
    let looked = [ran("cat todo.md", 0, "- [ ] a")];
    assert_eq!(named_files("what is in todo.md?", &steps(&looked)), None);
    let lost = [around(edit("a.py"), "1", "2"), edit("b.py")];
    assert_eq!(named_files("work through todo.md", &steps(&lost)), None);
}

#[test]
fn tests_in_the_background_count_at_a_tick_only_once_they_have_ended() {
    let exited = || json!({"ending": "exited", "exit_code": 0});
    let waited = || wait_for(1, exited(), "31 passed in 1s");
    let tests = |done: &[Vec<Value>], at| tests_at_tick(&steps(done), at, &[at].into());
    let ends_later = [edit("a.py"), job(1, "pytest"), tick("1", "2"), waited()];
    assert_eq!(tests(&ends_later, 2), TestsAtTick::NoneAfterTheChange);
    let ended = [edit("a.py"), job(1, "pytest"), waited(), tick("1", "2")];
    assert_eq!(tests(&ended, 3), TestsAtTick::Ran(1));
}
