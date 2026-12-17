//! Which sandbox holds a session's commands.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Which sandbox holds a session's commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SandboxSetting {
    /// The operating system's sandbox, the proxy and a clean environment.
    Os,
    /// A container or a virtual machine around Halter is the boundary, so Halter adds none.
    Outside,
}
