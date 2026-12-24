//! What an inspection of the work found, as the record holds it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
    /// The command did not run in this inspection.
    CommandNotRun,
    /// The command did not print the quoted output.
    OutputNotPrinted,
}
