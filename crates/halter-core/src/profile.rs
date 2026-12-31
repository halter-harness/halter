//! The profile: which model a session uses and how it is reached.

use std::ops::RangeInclusive;

use jiff::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::compaction::LEAST_LIMIT;
use crate::guards::Guards;
use crate::key_store::{DEFAULT_NAME, valid_account_name};
use crate::model::{Effort, Provider};
use crate::peak_hours::{PeakHours, factor_during};
use crate::sha256::is_sha256_hex;
use crate::sha256::sha256_hex;
use crate::unknown_key::first_unknown_key;

/// The profile format this build reads.
const PROFILE_FORMAT: u32 = 1;

/// The most tokens one reply may hold when the profile names no limit.
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 64_000;

/// The share of the window, in percent, a request reaches before old output is cleared, when
/// the `[context]` table does not say.
const DEFAULT_CLEAR_AT_PERCENT: u64 = 80;

/// The newest results kept when the `[context]` table does not say.
const DEFAULT_KEEP_RESULTS: u32 = 10;

/// The smallest batch worth clearing, in percent of the window, when the `[context]` table
/// does not say.
const DEFAULT_CLEAR_AT_LEAST_PERCENT: u64 = 10;

/// The longest run between two `_` that an environment variable's name may hold. Real names
/// are made of short words, such as `EXAMPLE_API_KEY`, and a key is one long run.
const LONGEST_NAME_PART: usize = 20;

/// A profile as a session applied it, after any command-line flags replaced its values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Profile {
    /// The version of the profile format.
    pub schema_version: u32,
    /// The model and how to reach it.
    pub model: ModelSettings,
    /// What the model costs. Without prices the session cannot work out a cost or keep a cost cap.
    pub price_usd_per_million_tokens: Option<Prices>,
    /// When old tool output is cleared, or none to clear nothing.
    // Left out of the JSON when absent, so a profile without it keeps the hash it had before
    // the table existed, and the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ContextSettings")]
    pub context: Option<ContextSettings>,
    /// How older turns give way to a digest, or none to go by Halter's own rule.
    // Left out of the JSON when absent, for the same reason as `context`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CompactionSettings")]
    pub compaction: Option<CompactionSettings>,
    /// The guards the session applies, or none to apply none.
    // Left out of the JSON when absent, for the same reason as `context`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Guards")]
    pub guards: Option<Guards>,
}

/// When old tool output is cleared to keep a request inside the model's window.
///
/// A clear makes the next request miss the provider's cache from the first cleared result on,
/// so clears come late and in big batches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContextSettings {
    /// Old output is cleared only once a request is estimated to hold this many tokens.
    pub clear_at_tokens: u64,
    /// How many of the newest tool results are never cleared.
    pub keep_results: u32,
    /// A batch that would free fewer tokens than this is not cleared, since it would not be
    /// worth the cache miss.
    pub clear_at_least_tokens: u64,
}

/// Whether and when older turns give way to a digest that Halter writes from its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CompactionSettings {
    /// Whether it is done at all. Without it a full window ends the prompt.
    #[serde(default = "is_on")]
    pub on: bool,
    /// The size in tokens at which a request is compacted, or none for the size that Halter works
    /// out from the window. It is at least 40,000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub limit_tokens: Option<u64>,
}

/// What `on` is in a `[compaction]` table that does not say.
fn is_on() -> bool {
    true
}

/// The model a profile names and how to reach it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelSettings {
    /// The API format the model is reached through.
    pub provider: Provider,
    /// The model id the provider knows it by.
    pub id: String,
    /// The endpoint. An Anthropic profile may leave it out to use Anthropic's own, an
    /// OpenAI Responses profile to use OpenAI's own, and an OpenAI-compatible profile must
    /// name one.
    pub base_url: Option<String>,
    /// The environment variable that holds the API key, or none for a server that needs none.
    /// The key itself is never stored.
    pub api_key_env: Option<String>,
    /// The name of a key stored with Halter, such as `work` or `personal`. When set, the key
    /// is looked up in the store for this model's address. It may not be set together with
    /// `api_key_env`.
    // Left out of the JSON when absent, for the same reasons as the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub key: Option<String>,
    /// How hard the model is asked to think, or none for the provider's default.
    pub effort: Option<Effort>,
    /// The most tokens one reply may hold, thinking included.
    pub max_output_tokens: u32,
    /// The size of the model's context window in tokens, or none when the profile doesn't say.
    // Left out of the JSON when absent, so a profile without it keeps the hash it had before
    // the field existed. The schema then has no null for it either, since the record's reader
    // would refuse a null it cannot write back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub window_tokens: Option<u64>,
    /// The most model calls one prompt may make with this model, or none for Halter's default.
    // Left out of the JSON when absent, for the same reasons as the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u32")]
    pub max_turns: Option<u32>,
    /// Whether the model reads pictures, or none when that is not known. A model that may not is
    /// sent none.
    // Left out of the JSON when absent, for the same reasons as the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub reads_pictures: Option<bool>,
    /// The SHA-256 checksum of the model's file, or of its first part, in small letters. Only a
    /// model that Halter runs has one, in place of an endpoint and a key.
    // Left out of the JSON when absent, for the same reasons as the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub file_sha256: Option<String>,
}

/// Prices in US dollars per million tokens, one for each kind of token in `Usage`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Prices {
    /// Input not read from the cache.
    pub input: f64,
    /// Output, thinking included.
    pub output: f64,
    /// Input read from the cache.
    pub cache_read: f64,
    /// Input written to the cache.
    pub cache_write: f64,
    /// The prices that take the place of these for a call with a long prompt, or empty when the
    /// length makes no difference.
    // Left out of the JSON when empty, so a profile without it keeps its hash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub long_prompts: Vec<LongPromptPrices>,
    /// The hours in which all of these are higher, those of long prompts included, or empty when
    /// the hour makes no difference.
    // Left out of the JSON when empty, for the same reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peak_hours: Vec<PeakHours>,
}

/// The prices of a call whose prompt is longer than a number of tokens. They count for every token
/// of the call, not only for those past that number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LongPromptPrices {
    /// The longest prompt, in tokens, that these prices don't count for yet. A prompt's length is
    /// all of its input, read from the cache or not.
    pub over_tokens: u64,
    /// Input not read from the cache.
    pub input: f64,
    /// Output, thinking included.
    pub output: f64,
    /// Input read from the cache.
    pub cache_read: f64,
    /// Input written to the cache.
    pub cache_write: f64,
}

/// Why a profile was refused.
///
/// No message quotes a value from the profile, because a key pasted into the wrong place by
/// mistake would then reach the terminal or a log.
#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    /// The file is not TOML, or a value has the wrong type.
    #[error("the profile cannot be read: {0}")]
    Unreadable(String),
    /// A key the profile format does not have, such as a misspelt one.
    #[error("the profile has an unknown key {0:?}")]
    UnknownKey(String),
    /// The profile was written for another version of the format.
    #[error("the profile uses format {found}, and this build reads format {PROFILE_FORMAT}")]
    OtherFormat {
        /// The format the profile names.
        found: i64,
    },
    /// The model id is empty.
    #[error("the profile names no model id")]
    NoModelId,
    /// An Anthropic profile names no effort.
    #[error(
        "an anthropic profile must name an effort, because Claude models differ in their default"
    )]
    NoEffort,
    /// An OpenAI-compatible profile names no endpoint.
    #[error("an openai-compatible profile must name its endpoint in base_url")]
    NoBaseUrl,
    /// The endpoint is not a plain web address.
    #[error("base_url {0}")]
    BadBaseUrl(&'static str),
    /// The name given for the key's environment variable is not a variable name.
    #[error(
        "api_key_env must name an environment variable, such as EXAMPLE_API_KEY: capital letters, digits and '_', not starting with a digit"
    )]
    BadKeyVariable,
    /// Both `key` and `api_key_env` are set.
    #[error("a profile may name a stored key or a key variable, but not both")]
    KeyAndVariable,
    /// The stored selector is not a label.
    #[error("a stored key selector must be a short account name, not an API key")]
    BadAccountName,
    /// A local profile names a stored key.
    #[error("a local profile takes no stored key, since Halter runs the model")]
    LocalKey,
    /// A local profile without the checksum of a file, or with something else in its place.
    #[error("a local profile must give the SHA-256 checksum of its model's file in file_sha256")]
    NoFileChecksum,
    /// A local profile without its context window, which decides how much memory the model takes.
    #[error("a local profile must give window_tokens in [model]")]
    NoLocalWindow,
    /// A local profile with an endpoint or a key.
    #[error("a local profile takes no base_url and no api_key_env, since Halter runs the model")]
    ServerOfLocalModel,
    /// The checksum of a file for a model that Halter does not run.
    #[error("file_sha256 is only for a profile whose provider is local")]
    FileOfServer,
    /// The reply limit is 0.
    #[error("max_output_tokens must be more than 0")]
    NoOutputTokens,
    /// The context window is 0.
    #[error("window_tokens must be more than 0")]
    NoWindowTokens,
    /// The turn cap is 0.
    #[error("max_turns must be more than 0")]
    NoTurns,
    /// A `[context]` table without the window it is worked out from.
    #[error("a profile with a [context] table must give window_tokens in [model]")]
    ContextWithoutWindow,
    /// A `[context]` table whose threshold is 0.
    #[error("clear_at_tokens must be more than 0")]
    NoClearAtTokens,
    /// A `[compaction]` table whose limit leaves no room for the turns that stay.
    #[error("limit_tokens in [compaction] must be {LEAST_LIMIT} or more")]
    CompactionLimitTooLow,
    /// A price is negative or not a number.
    #[error("the {0} price must be a number, 0 or more")]
    BadPrice(&'static str),
    /// Peak hours that can't be, such as some that end before they start.
    #[error("each of the peak_hours must {0}")]
    BadPeakHours(&'static str),
}

impl Profile {
    /// Reads a profile file and checks it.
    ///
    /// A missing `max_output_tokens` becomes 64,000. A `[context]` table fills what it leaves
    /// out from the window: `clear_at_tokens` 80% of it, `keep_results` 10 and
    /// `clear_at_least_tokens` 10%. A `[compaction]` table that does not say `on` is on. Any key the format does not have is refused, so a misspelt
    /// setting cannot quietly fall back to a default.
    pub fn from_toml(text: &str) -> Result<Profile, ProfileError> {
        let mut table: toml::Table = text
            .parse()
            .map_err(|error| ProfileError::Unreadable(toml_problem(text, &error)))?;
        // Checked first, because a newer format's keys and types would otherwise be reported as
        // mistakes in this one.
        if let Some(found) = table
            .get("schema_version")
            .and_then(toml::Value::as_integer)
            && found != i64::from(PROFILE_FORMAT)
        {
            return Err(ProfileError::OtherFormat { found });
        }
        if let Some(toml::Value::Table(model)) = table.get_mut("model") {
            model
                .entry("max_output_tokens")
                .or_insert(toml::Value::Integer(DEFAULT_MAX_OUTPUT_TOKENS.into()));
        }
        fill_context_defaults(&mut table)?;
        drop_empty_price_lists(&mut table);
        let given = serde_json::to_value(&table)
            .map_err(|error| ProfileError::Unreadable(error.to_string()))?;
        let table = toml::Value::Table(table);
        let profile: Profile = table
            .clone()
            .try_into()
            .map_err(|error| ProfileError::Unreadable(type_problem(&table, &error)))?;
        let used = serde_json::to_value(&profile)
            .map_err(|error| ProfileError::Unreadable(error.to_string()))?;
        if let Some(key) = first_unknown_key(&given, &used) {
            return Err(ProfileError::UnknownKey(key));
        }
        profile.check()?;
        Ok(profile)
    }

    /// Checks the values a session depends on. Run it again after a flag replaces a value.
    pub fn check(&self) -> Result<(), ProfileError> {
        let model = &self.model;
        if self.schema_version != PROFILE_FORMAT {
            return Err(ProfileError::OtherFormat {
                found: self.schema_version.into(),
            });
        }
        if model.id.trim().is_empty() {
            return Err(ProfileError::NoModelId);
        }
        if model.provider == Provider::Anthropic && model.effort.is_none() {
            return Err(ProfileError::NoEffort);
        }
        // Many servers speak this format, so there is no one endpoint to fall back on.
        if model.provider == Provider::OpenaiCompatible && model.base_url.is_none() {
            return Err(ProfileError::NoBaseUrl);
        }
        if let Some(problem) = model.base_url.as_deref().and_then(base_url_problem) {
            return Err(ProfileError::BadBaseUrl(problem));
        }
        if model
            .api_key_env
            .as_deref()
            .is_some_and(|name| !is_variable_name(name))
        {
            return Err(ProfileError::BadKeyVariable);
        }
        if model.key.is_some() && model.api_key_env.is_some() {
            return Err(ProfileError::KeyAndVariable);
        }
        if model
            .key
            .as_deref()
            .is_some_and(|name| name != DEFAULT_NAME && !valid_account_name(name))
        {
            return Err(ProfileError::BadAccountName);
        }
        if model.provider == Provider::Local && model.key.is_some() {
            return Err(ProfileError::LocalKey);
        }
        check_file(model)?;
        if model.max_output_tokens == 0 {
            return Err(ProfileError::NoOutputTokens);
        }
        if model.window_tokens == Some(0) {
            return Err(ProfileError::NoWindowTokens);
        }
        if model.max_turns == Some(0) {
            return Err(ProfileError::NoTurns);
        }
        if let Some(context) = &self.context {
            if model.window_tokens.is_none() {
                return Err(ProfileError::ContextWithoutWindow);
            }
            if context.clear_at_tokens == 0 {
                return Err(ProfileError::NoClearAtTokens);
            }
        }
        let limit = self.compaction.and_then(|settings| settings.limit_tokens);
        if limit.is_some_and(|limit| limit < LEAST_LIMIT) {
            return Err(ProfileError::CompactionLimitTooLow);
        }
        self.price_usd_per_million_tokens
            .as_ref()
            .map_or(Ok(()), Prices::check)
    }

    /// Brings the limits that the window in `[model]` has no room for down to it: a reply to a
    /// quarter of it at most, and the point to clear old output at to where a reply still fits
    /// after it. A profile without a window keeps its limits.
    pub(crate) fn fit_to_window(&mut self) {
        let Some(window) = self.model.window_tokens else {
            return;
        };
        let most = u32::try_from(window / 4).unwrap_or(u32::MAX).max(1);
        self.model.max_output_tokens = self.model.max_output_tokens.min(most);
        let Some(context) = &mut self.context else {
            return;
        };
        if context.clear_at_tokens > window {
            context.clear_at_tokens = share_of(window, DEFAULT_CLEAR_AT_PERCENT);
            // A batch meant for a larger window might never be there to clear.
            let batch = share_of(window, DEFAULT_CLEAR_AT_LEAST_PERCENT);
            context.clear_at_least_tokens = context.clear_at_least_tokens.min(batch);
        }
        // A server can refuse a request that leaves no room for the longest reply.
        let room = window.saturating_sub(self.model.max_output_tokens.into());
        context.clear_at_tokens = context.clear_at_tokens.min(room).max(1);
    }

    /// The SHA-256 of the profile written as JSON, in lowercase hex.
    ///
    /// The keys come in the order the types declare them, so the same settings always give the
    /// same hash, and the hash can be worked out again from the copy in a record's line 0.
    ///
    /// # Panics
    ///
    /// Never: only a map with keys that are not strings fails to convert, and a profile has no
    /// map.
    pub fn sha256(&self) -> String {
        let json = serde_json::to_vec(self)
            .expect("a profile holds no map, so it always converts to JSON");
        sha256_hex(&json)
    }
}

impl Prices {
    /// The prices of a call whose prompt is `tokens` long, counting all of its input, and that
    /// lasted `during`. One that is only partly in peak hours has their prices.
    #[must_use]
    pub fn for_a_call(&self, tokens: u64, during: &RangeInclusive<Timestamp>) -> Prices {
        let factor = factor_during(&self.peak_hours, during);
        let usual = self.for_a_prompt_of(tokens);
        Prices {
            input: usual.input * factor,
            output: usual.output * factor,
            cache_read: usual.cache_read * factor,
            cache_write: usual.cache_write * factor,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        }
    }

    /// The prices of a call whose prompt is `tokens` long, counting all of its input, outside of
    /// peak hours.
    #[must_use]
    pub fn for_a_prompt_of(&self, tokens: u64) -> Prices {
        let longer = self.long_prompts.iter();
        let longer = longer.filter(|long| tokens > long.over_tokens);
        match longer.max_by_key(|long| long.over_tokens) {
            Some(long) => Prices {
                input: long.input,
                output: long.output,
                cache_read: long.cache_read,
                cache_write: long.cache_write,
                long_prompts: Vec::new(),
                peak_hours: self.peak_hours.clone(),
            },
            None => Prices {
                long_prompts: Vec::new(),
                ..self.clone()
            },
        }
    }

    fn check(&self) -> Result<(), ProfileError> {
        let of_long_prompts = self.long_prompts.iter().flat_map(|long| {
            [
                ("input", long.input),
                ("output", long.output),
                ("cache_read", long.cache_read),
                ("cache_write", long.cache_write),
            ]
        });
        let mut prices = [
            ("input", self.input),
            ("output", self.output),
            ("cache_read", self.cache_read),
            ("cache_write", self.cache_write),
        ]
        .into_iter()
        .chain(of_long_prompts);
        match prices.find(|(_, price)| !is_amount(*price)) {
            Some((which, _)) => Err(ProfileError::BadPrice(which)),
            None => self.peak_hours.iter().try_for_each(check_peak),
        }
    }
}

/// `percent` of a window, rounded down.
fn share_of(window: u64, percent: u64) -> u64 {
    window.saturating_mul(percent) / 100
}

fn check_peak(peak: &PeakHours) -> Result<(), ProfileError> {
    if peak.days.is_empty() {
        return Err(ProfileError::BadPeakHours("name at least one day"));
    }
    if peak.from >= peak.to {
        return Err(ProfileError::BadPeakHours("end later than they start"));
    }
    if !peak.factor.is_finite() || peak.factor < 1.0 {
        return Err(ProfileError::BadPeakHours("have a factor of 1 or more"));
    }
    Ok(())
}

/// Takes out a list of long prompts' prices or of peak hours that has none in it. It says what
/// leaving it out says, and the check for unknown keys looks for each key in the profile as written
/// back, which has none.
fn drop_empty_price_lists(table: &mut toml::Table) {
    let prices = table.get_mut("price_usd_per_million_tokens");
    let Some(prices) = prices.and_then(toml::Value::as_table_mut) else {
        return;
    };
    for list in ["long_prompts", "peak_hours"] {
        if prices.get(list) == Some(&toml::Value::Array(Vec::new())) {
            prices.remove(list);
        }
    }
}

/// Fills the values a `[context]` table leaves out from the window in `[model]`. A window that
/// is not a whole number is left for the type check to refuse.
fn fill_context_defaults(table: &mut toml::Table) -> Result<(), ProfileError> {
    let window = table
        .get("model")
        .and_then(|model| model.get("window_tokens"));
    let Some(toml::Value::Table(context)) = table.get("context") else {
        return Ok(());
    };
    let Some(window) = window else {
        return Err(ProfileError::ContextWithoutWindow);
    };
    let Some(window) = window.as_integer() else {
        return Ok(());
    };
    // A window below 0 is left for the type check too.
    let window = u64::try_from(window).unwrap_or_default();
    let mut context = context.clone();
    let share = |percent| {
        let tokens = i64::try_from(share_of(window, percent)).unwrap_or(i64::MAX);
        toml::Value::Integer(tokens)
    };
    context
        .entry("clear_at_tokens")
        .or_insert_with(|| share(DEFAULT_CLEAR_AT_PERCENT));
    context
        .entry("keep_results")
        .or_insert(toml::Value::Integer(DEFAULT_KEEP_RESULTS.into()));
    context
        .entry("clear_at_least_tokens")
        .or_insert_with(|| share(DEFAULT_CLEAR_AT_LEAST_PERCENT));
    table.insert("context".to_owned(), toml::Value::Table(context));
    Ok(())
}

/// Describes a TOML syntax error by its line and toml's own message, without the line's text.
pub(crate) fn toml_problem(text: &str, error: &toml::de::Error) -> String {
    match error.span() {
        Some(span) => {
            let line = text[..span.start].matches('\n').count() + 1;
            format!("line {line}: {}", error.message())
        }
        None => error.message().to_owned(),
    }
}

/// Whether a price or a cap is a usable amount of money: finite, and 0 or more.
///
/// -0.0 is refused, because it is written as `-0.0` and would give a profile a different hash
/// from the same profile with 0.
pub(crate) fn is_amount(value: f64) -> bool {
    value.is_finite() && value.is_sign_positive()
}

/// toml's message for a value of the wrong type, with the profile's longer string values taken
/// out. serde quotes the value it refused, and a key pasted into the wrong field would otherwise
/// be printed.
pub(crate) fn type_problem(profile: &toml::Value, error: &toml::de::Error) -> String {
    let mut strings = Vec::new();
    collect_strings(profile, &mut strings);
    strings
        .iter()
        .filter(|text| text.len() >= 8)
        .fold(error.message().to_owned(), |message, text| {
            message.replace(text, "(value not shown)")
        })
}

fn collect_strings<'a>(value: &'a toml::Value, strings: &mut Vec<&'a str>) {
    match value {
        toml::Value::String(text) => strings.push(text),
        toml::Value::Table(table) => table
            .values()
            .for_each(|inner| collect_strings(inner, strings)),
        toml::Value::Array(items) => items
            .iter()
            .for_each(|inner| collect_strings(inner, strings)),
        toml::Value::Integer(_)
        | toml::Value::Float(_)
        | toml::Value::Boolean(_)
        | toml::Value::Datetime(_) => {}
    }
}

/// Checks that a model that Halter runs names its file and nothing else, and that no other does.
fn check_file(model: &ModelSettings) -> Result<(), ProfileError> {
    if model.provider != Provider::Local {
        return match model.file_sha256 {
            Some(_) => Err(ProfileError::FileOfServer),
            None => Ok(()),
        };
    }
    if model.base_url.is_some() || model.api_key_env.is_some() {
        return Err(ProfileError::ServerOfLocalModel);
    }
    if !model.file_sha256.as_deref().is_some_and(is_sha256_hex) {
        return Err(ProfileError::NoFileChecksum);
    }
    if model.window_tokens.is_none() {
        return Err(ProfileError::NoLocalWindow);
    }
    Ok(())
}

/// Says what is wrong with an endpoint, if anything.
fn base_url_problem(url: &str) -> Option<&'static str> {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return Some("must start with http:// or https://");
    };
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() {
        Some("names no host")
    } else if url.contains('@') {
        // The address is stored in every record, so a password in it would be too. A '@' is
        // refused anywhere, since a password can itself hold a '/'.
        Some("must not hold a user name or password")
    } else if url.contains(['?', '#']) {
        Some("must not hold a query or a fragment")
    } else if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        Some("must not hold spaces or backslashes")
    } else {
        None
    }
}

/// Whether `name` has the usual shape of an environment variable's name: capital letters,
/// digits and '_', not starting with a digit, in short words.
///
/// The value is stored in every record, so this shape is required to keep a key pasted here by
/// mistake out of it. Keys mix small and capital letters or run long without a '_'.
pub(crate) fn is_variable_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| !c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && name.split('_').all(|part| part.len() <= LONGEST_NAME_PART)
}
