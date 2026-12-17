//! The hosts a call's commands reached and were refused, as a result line keeps them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The hosts the proxy let through and turned away since the previous result line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworkUse {
    /// The hosts reached, each named once.
    pub reached: Vec<String>,
    /// The hosts refused, each named once with the first reason it was refused for.
    pub refused: Vec<RefusedHost>,
}

/// A host the proxy turned away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RefusedHost {
    /// The host as the command asked for it.
    pub host: String,
    /// Why it was refused.
    pub reason: HostRefusal,
}

/// Why the proxy refused a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HostRefusal {
    /// The host is not a plain name on an allowed port, such as a bare address or a user name
    /// before the host.
    BadForm,
    /// One of the refused hosts of the rules names it.
    Rule,
    /// No allowed host names it.
    NotAllowed,
    /// The name resolves to an address of this machine, a private network or a metadata
    /// service.
    PrivateAddress,
    /// The name could not be looked up.
    LookupFailed,
}
