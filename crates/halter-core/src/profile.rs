//! The profile: which model a session uses and how it is reached.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Effort, Provider};

/// A profile as a session applied it, after any command-line flags replaced its values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Profile {
    /// The version of the profile format.
    pub schema_version: u32,
    /// The model and how to reach it.
    pub model: ModelSettings,
    /// What the model costs. Without prices the session cannot work out a cost or keep a cost cap.
    pub price_usd_per_million_tokens: Option<Prices>,
}

/// The model a profile names and how to reach it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelSettings {
    /// The API format the model is reached through.
    pub provider: Provider,
    /// The model id the provider knows it by.
    pub id: String,
    /// The endpoint, or none for the provider's own.
    pub base_url: Option<String>,
    /// The environment variable that holds the API key, or none for a server that needs none.
    /// The key itself is never stored.
    pub api_key_env: Option<String>,
    /// How hard the model is asked to think, or none for the provider's default.
    pub effort: Option<Effort>,
    /// The most tokens one reply may hold, thinking included.
    pub max_output_tokens: u32,
}

/// Prices in US dollars per million tokens, one for each kind of token in `Usage`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Prices {
    /// Input not read from the cache.
    pub input: f64,
    /// Output, thinking included.
    pub output: f64,
    /// Input read from the cache.
    pub cache_read: f64,
    /// Input written to the cache.
    pub cache_write: f64,
}
