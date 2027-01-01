//! What became of the checkboxes in a file that a message names, read from a real checkpoint store.

use std::fs;

use halter_core::clock::SystemClock;
use halter_core::rewind::checkbox_file::{
    CheckboxFile, ItemsAtTheEnd, Tick, checkbox_file, named_files,
};
use halter_core::steps::Steps;
use serde_json::{Value, json};

use crate::part_changes::{Project, record};
use crate::scratch::Scratch;

/// A project with the files in `before`, in which each of `steps` writes files between two snapshots.
/// None in place of contents removes one.
async fn worked(
    message: &str,
    before: &[(&str, &str)],
    steps: &[&[(&str, Option<&str>)]],
) -> Option<CheckboxFile> {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    for (path, contents) in before {
        project.write(path, contents);
    }
    let mut snapshots = vec![project.snapshot().await];
    for written in steps {
        for (path, contents) in *written {
            match contents {
                Some(contents) => project.write(path, contents),
                None => fs::remove_file(project.folder.join(path)).unwrap(),
            }
        }
        snapshots.push(project.snapshot().await);
    }
    let done: Vec<(&str, Value, &str, &str)> = snapshots
        .windows(2)
        .map(|around| {
            let command = json!({"command": "python3 make.py"});
            ("shell", command, around[0].as_str(), around[1].as_str())
        })
        .collect();
    read(&project, message, &done).await
}

async fn read(
    project: &Project,
    message: &str,
    done: &[(&str, Value, &str, &str)],
) -> Option<CheckboxFile> {
    let steps = Steps::of_prompt(&record(done).iter().collect::<Vec<_>>(), 1);
    let named = named_files(message, &steps).unwrap();
    let read = checkbox_file(&named, &project.checkpoints, None, &SystemClock);
    read.await.unwrap()
}

/// The words of the items at the end, each with its tick.
fn items(list: &CheckboxFile) -> Vec<(&str, Tick)> {
    let ItemsAtTheEnd::Read(items) = &list.items else {
        panic!("{:?}", list.items);
    };
    let items = items.iter();
    items.map(|item| (item.text.as_str(), item.tick)).collect()
}

#[tokio::test]
async fn each_item_says_which_step_ticked_it() {
    let list = worked(
        "work through todo.md",
        &[
            (
                "todo.md",
                "# Plan\n- [x] Read\n- [ ] Write\n- [ ] Test\n- [ ] Ship\n- [ ] Tell\n",
            ),
            ("a.py", "a\n"),
        ],
        &[
            &[("a.py", Some("b\n"))],
            &[(
                "todo.md",
                Some("# Plan\n- [x] Read\n- [x] Write\n- [ ] Test\n- [x] Ship\n- [ ] Tell\n"),
            )],
            // This one takes a tick back, and adds an item that has one.
            &[
                ("a.py", Some("c\n")),
                (
                    "todo.md",
                    Some(
                        "# Plan\n- [x] Read\n- [x] Write\n- [x] Test\n- [ ] Ship\n- [ ] Tell\n- [x] Rest\n",
                    ),
                ),
            ],
        ],
    );
    let list = list.await.unwrap();
    assert_eq!(list.path, "todo.md");
    assert_eq!(list.fewer, 0);
    assert_eq!(
        items(&list),
        [
            ("Read", Tick::FromBefore),
            ("Write", Tick::SetBy(1)),
            ("Test", Tick::SetBy(2)),
            ("Ship", Tick::Open),
            ("Tell", Tick::Open),
            ("Rest", Tick::SetBy(2)),
        ]
    );
    assert_eq!(list.only_changed_by.into_iter().collect::<Vec<_>>(), [1]);
}

#[tokio::test]
async fn a_tick_that_came_between_the_steps_is_set_outside_of_them() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    project.write("todo.md", "- [ ] Write\n- [ ] Test\n");
    let before = project.snapshot().await;
    project.write("a.py", "a\n");
    let after = project.snapshot().await;
    project.write("todo.md", "- [x] Write\n- [ ] Test\n");
    let later = project.snapshot().await;
    let make = || json!({"command": "python3 make.py"});
    let done = [
        ("shell", make(), before.as_str(), after.as_str()),
        ("shell", make(), later.as_str(), later.as_str()),
    ];
    let list = read(&project, "work through todo.md", &done).await;
    assert_eq!(
        items(&list.unwrap()),
        [("Write", Tick::SetOutside), ("Test", Tick::Open)]
    );
}

#[tokio::test]
async fn the_first_named_file_with_two_boxes_before_the_work_is_the_list() {
    let two = "- [ ] Write\n- [ ] Test\n";
    let before = [
        ("notes.md", "- [ ] Only one\n"),
        ("docs/PLAN.md", two),
        ("todo.md", two),
        ("дела.md", two),
    ];
    let change: &[(&str, Option<&str>)] = &[("a.py", Some("a\n")), ("new.md", Some(two))];
    for (message, path) in [
        ("see notes.md, new.md and gone.md", None),
        (
            "see notes.md, then todo.md and docs/PLAN.md",
            Some("todo.md"),
        ),
        ("do docs/plan.md", Some("docs/PLAN.md")),
        // The first one stays the first one in another letter case.
        ("do docs/plan.md, then todo.md", Some("docs/PLAN.md")),
        // The store can't tell these two names apart, but they are not the same.
        ("do план.md", None),
    ] {
        let list = worked(message, &before, &[change]).await;
        assert_eq!(
            list.as_ref().map(|list| list.path.as_str()),
            path,
            "{message}"
        );
    }
}

#[tokio::test]
async fn a_list_that_lost_items_or_is_gone_says_so() {
    let before = [("todo.md", "- [ ] Write\n- [ ] Test\n- [ ] Ship\n")];
    let shorter = worked(
        "do todo.md",
        &before,
        &[&[("todo.md", Some("- [x] Write\n"))]],
    );
    let shorter = shorter.await.unwrap();
    assert_eq!(items(&shorter), [("Write", Tick::SetBy(0))]);
    assert_eq!(shorter.fewer, 2);

    let gone = worked("do todo.md", &before, &[&[("todo.md", None)]]);
    assert_eq!(gone.await.unwrap().items, ItemsAtTheEnd::Gone);
}

#[tokio::test]
async fn an_item_with_new_words_keeps_the_time_of_its_tick() {
    let list = worked(
        "do todo.md",
        &[(
            "todo.md",
            "- [x] Read\n- [ ] Write\n- [ ] Test\n- [x] Plan\n",
        )],
        &[
            &[(
                "todo.md",
                Some("- [x] Read\n- [x] Write\n- [ ] Test\n- [x] Plan\n"),
            )],
            &[(
                "todo.md",
                Some(
                    "- [x] Read (see notes)\n- [x] Write it\n- [x] Test all\n- [x] Plan\n- [x] Rest\n",
                ),
            )],
        ],
    );
    assert_eq!(
        items(&list.await.unwrap()),
        [
            ("Read (see notes)", Tick::FromBefore),
            ("Write it", Tick::SetBy(0)),
            ("Test all", Tick::SetBy(1)),
            ("Plan", Tick::FromBefore),
            ("Rest", Tick::SetBy(1)),
        ]
    );
}

#[tokio::test]
async fn bringing_the_work_back_from_the_stash_ticks_nothing() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    project.write("todo.md", "- [ ] Write\n- [ ] Test\n");
    let before = project.snapshot().await;
    project.write("todo.md", "- [x] Write\n- [ ] Test\n");
    let ticked = project.snapshot().await;
    let step = |command: &str| json!({"command": command});
    let done = [
        ("shell", step("./tick.sh"), &*before, &*ticked),
        ("shell", step("git stash"), &*ticked, &*before),
        ("shell", step("git stash pop"), &*before, &*ticked),
    ];
    let list = read(&project, "do todo.md", &done).await.unwrap();
    assert_eq!(
        items(&list),
        [("Write", Tick::SetBy(0)), ("Test", Tick::Open)]
    );
}

#[tokio::test]
async fn a_command_that_may_have_changed_more_than_the_list_did_not_change_only_that() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    project.write("todo.md", "- [ ] Write\n- [ ] Test\n");
    let before = project.snapshot().await;
    project.write("todo.md", "- [x] Write\n- [ ] Test\n");
    let ticked = project.snapshot().await;
    project.write("todo.md", "- [x] Write\n- [x] Test\n");
    // No snapshot takes a file as large as this one.
    project.write("data.csv", vec![b'a'; 11_000_000]);
    let with_more = project.snapshot().await;
    let command = || json!({"command": "./tick.sh"});
    let edit = json!({"path": "todo.md", "old_text": "a", "new_text": "b"});
    for (last, only) in [
        (("shell", command()), vec![0]),
        (("edit", edit), vec![0, 1]),
    ] {
        let done = [
            ("shell", command(), &*before, &*ticked),
            (last.0, last.1, &*ticked, &*with_more),
        ];
        let list = read(&project, "do todo.md", &done).await.unwrap();
        let found: Vec<_> = list.only_changed_by.into_iter().collect();
        assert_eq!(found, only, "{}", last.0);
    }
}

#[tokio::test]
async fn a_list_that_is_no_text_any_more_is_not_called_empty_or_gone() {
    let scratch = Scratch::new("http://localhost:9");
    let project = Project::new(&scratch).await;
    project.write("todo.md", "- [ ] Write\n- [ ] Test\n");
    let before = project.snapshot().await;
    project.write("todo.md", b"- [ ] Write\n- [ ] Test the caf\xe9\n");
    let other_letters = project.snapshot().await;
    project.write("todo.md", vec![b'a'; 11_000_000]);
    let too_large = project.snapshot().await;
    for after in [&other_letters, &too_large] {
        let command = json!({"command": "./tick.sh"});
        let done = [("shell", command, &*before, after.as_str())];
        let list = read(&project, "do todo.md", &done).await.unwrap();
        assert_eq!(list.items, ItemsAtTheEnd::NotReadable);
        assert_eq!(list.fewer, 0);
    }
}
