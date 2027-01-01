//! A made-up piece of work, which the settings page shows as the conversation would.

use std::collections::{BTreeMap, BTreeSet};

use halter_core::command_result::CommandResult;
use halter_core::event::ToolStatus;
use jiff::Timestamp;
use ratatui::text::Line;

use crate::ui::edit_diff::whole_file_diff;
use crate::ui::item_lines::ItemLook;
use crate::ui::item_shape::{Arranged, Turned};
use crate::ui::items::all_lines;
use crate::ui::layout::{Layout, Spacing, View};
use crate::ui::run_parts::{
    FailureNow, ShownChanges, ShownFailure, ShownPart, ShownTests, ShownWork, Standing,
};
use crate::ui::settings::StepTitles;
use crate::ui::state::{Activity, Item, StepEnd};
use crate::ui::theme::{Theme, marks};

const OLD_CHECK: &str = "def valid(month, day):\n    return day <= 31\n";
const NEW_CHECK: &str = "def valid(month, day):\n    return day <= days(month)\n";

/// How two parts of a made-up piece of work look in this `view` with these `titles`.
pub(crate) fn example_lines(
    view: View,
    titles: StepTitles,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let tests = "python3 -m pytest";
    let failed = "1 failed, 7 passed in 0.12s";
    let passed = "8 passed in 0.11s";
    let edit = Item::Edit {
        call_id: String::new(),
        path: "src/dates.py".to_owned(),
        diff: Some(whole_file_diff(OLD_CHECK, NEW_CHECK)),
        end: Some(ended("", 0, "")),
    };
    let items = [
        command("cat src/dates.py", 0, OLD_CHECK),
        command(tests, 1, failed),
        edit,
        command(tests, 0, passed),
    ];
    let [find, mend] = match titles {
        StepTitles::Descriptive => [
            "Find why the date test fails",
            "Check the length of the month",
        ],
        StepTitles::FileNames => ["Read dates.py", "Changed dates.py"],
    };
    let run = |exit_code, printed, passed_later| ShownTests {
        result: CommandResult::new(tests, exit_code, printed),
        passed_later,
    };
    let failure = ShownFailure {
        result: Some(run(1, failed, true).result),
        now: FailureNow::PassedLater,
    };
    let part = |start: usize, title: &str, changes, tests| ShownPart {
        items: start..start + 2,
        title: title.to_owned(),
        standing: Standing::Over,
        changes,
        tests: Some(tests),
        steps: 2,
        in_sight: BTreeSet::new(),
        reads: Vec::new(),
        failures: BTreeMap::new(),
    };
    let changes = ShownChanges::Lines {
        added: 1,
        removed: 1,
    };
    let first = ShownPart {
        failures: BTreeMap::from([(1, failure)]),
        ..part(0, find, None, run(1, failed, true))
    };
    let work = ShownWork {
        parts: vec![first, part(2, mend, Some(changes), run(0, passed, false))],
        ..ShownWork::default()
    };
    let arranged = Arranged {
        items: &items,
        work: &work,
        turned: &Turned::default(),
    };
    let look = ItemLook {
        width,
        layout: Layout {
            page_key: None,
            view,
            spacing: Spacing::Compact,
            picture_hint: None,
        },
        theme: *theme,
    };
    all_lines(arranged, Activity::Idle, Timestamp::UNIX_EPOCH, &look)
}

/// A command that ended with `exit_code` after it `printed` this.
fn command(command: &str, exit_code: i32, printed: &str) -> Item {
    Item::Command {
        mark: marks::COMMAND,
        call_id: String::new(),
        seq: 0,
        command: command.to_owned(),
        label: command.to_owned(),
        started: Timestamp::UNIX_EPOCH,
        live: String::new(),
        end: Some(ended(command, exit_code, printed)),
    }
}

fn ended(command: &str, exit_code: i32, printed: &str) -> StepEnd {
    StepEnd {
        page: None,
        status: ToolStatus::Completed,
        exit_code: Some(exit_code),
        duration_ms: Some(400),
        output: format!("exit code {exit_code}\n{printed}"),
        bytes_left_out: 0,
        result: Some(CommandResult::new(command, exit_code, printed)),
        passed: exit_code == 0,
        picture: None,
        outside_source: None,
    }
}
