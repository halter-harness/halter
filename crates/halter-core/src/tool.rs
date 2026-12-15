//! What the model is told about each tool.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod shell;

/// A tool as the model sees it: its name, what it does and the input it takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolSpec {
    /// The name the model calls the tool by.
    pub name: String,
    /// What the tool does, written for the model.
    pub description: String,
    /// A JSON Schema for the tool's input.
    pub input_schema: serde_json::Value,
}
