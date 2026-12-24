//! What an inspection of the work found, as the record holds it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What an inspection left changed, for a person: the files and folders with changes
/// that were not put back, and whether it changed the project's repository. None when it left neither.
#[must_use]
pub fn left_changed(not_put_back: &[String], repository_moved: bool) -> Option<String> {
    let files = (!not_put_back.is_empty()).then(|| {
        format!(
            "The inspection changed these, and Halter could not put them back: {}.",
            not_put_back.join(", ")
        )
    });
    let moved = repository_moved.then(|| {
        "The inspection changed the project's repository, such as its commit or what is staged, \
         and Halter does not change it back."
            .to_owned()
    });
    let said: Vec<String> = files.into_iter().chain(moved).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// Something the work must do, as the inspector read it in the task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaskPoint {
    /// What the work must do, in the inspector's words.
    pub point: String,
    /// The words of the task it comes from.
    pub words: String,
}

/// A fault that the inspector reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Fault {
    /// What the work breaks.
    #[serde(flatten)]
    pub broken: Broken,
    /// What is wrong, in the inspector's words.
    pub problem: String,
    /// The command that shows it.
    pub command: String,
    /// What the command printed, as the inspector quoted it.
    pub printed: String,
}

/// What a fault breaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Broken {
    /// These words of the user's messages or of the project's instructions.
    Words(String),
    /// The project's own test in this file.
    TestFile(String),
}

/// A fault that did not count, since the record does not bear it out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DroppedFault {
    /// Why it did not count.
    pub because: NotShown,
    /// The fault, as the inspector reported it.
    #[serde(flatten)]
    pub fault: Fault,
}

/// Why a reported fault did not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotShown {
    /// The quoted words are neither in the user's messages nor in the project's instructions.
    WordsNotInTask,
    /// The test's file was not there when the prompt began.
    TestNotThereBefore,
    /// The file is no test, or the command did not show that it fails.
    TestNotFailing,
    /// The command did not run in this inspection.
    CommandNotRun,
    /// The command did not print the quoted output.
    OutputNotPrinted,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_inspection_left_changed_is_said_in_full_and_nothing_is_said_of_nothing() {
        let files = ["a.db".to_owned(), "b.db".to_owned()];
        let of_files = "The inspection changed these, and Halter could not put them back: \
             a.db, b.db.";
        let of_the_repository = "The inspection changed the project's repository, such as its \
             commit or what is staged, and Halter does not change it back.";
        assert_eq!(left_changed(&[], false), None);
        assert_eq!(left_changed(&files, false).as_deref(), Some(of_files));
        assert_eq!(left_changed(&[], true).as_deref(), Some(of_the_repository));
        let both = format!("{of_files} {of_the_repository}");
        assert_eq!(left_changed(&files, true), Some(both));
    }
}
