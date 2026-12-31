//! Prices, window sizes and whether a model reads pictures from models.dev, for a profile that
//! leaves them out.
//!
//! A catalog is models.dev's provider list in the shape its version 2 API serves one
//! provider: `{"models": {"<id>": {"cost": {...}, "limit": {"context": N}, "modalities":
//! {"input": ["text", ...]}, "capabilities": {"tools": {"supported": true}, "reasoning": {"effort":
//! ["low", ...]}}}}}` for each provider id. A price that depends on how long a call's prompt is gets
//! read for each length, and one that is higher in some hours of the week for those hours, since a call
//! says how long its own was and when it was made. Prices can also depend on things Halter doesn't
//! know, such as whether a day is a public holiday. Those are read so the price is never lower than
//! the one charged, since a cost cap counts against it.

use std::collections::BTreeSet;

use halter_core::manifest::ProfileDefaults;
use halter_core::model::{Effort, Provider};
use halter_core::peak_hours::{Day, PeakHours, TimeOfDay};
use halter_core::profile::{LongPromptPrices, Prices, Profile};
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{KnownProvider, SMALLEST_WINDOW};
use serde::Deserialize;
use serde_json::Value;

/// The catalog built into Halter, used when no newer one is at hand.
const BUILT_IN: &str = include_str!("../data/models-dev.json");

/// The day the built-in catalog's prices were taken from models.dev. What each model reads was
/// taken a week later.
const BUILT_IN_DATE: &str = "2026-12-16";

/// The providers that were added to the built-in catalog, and the day all of theirs was taken.
const ADDED: [&str; 4] = ["deepinfra", "nvidia", "huggingface", "openrouter"];
const ADDED_DATE: &str = "2026-12-23";

/// The providers that pass a call on to one of several companies. models.dev gives one price for a
/// model there, and the company that answers may charge more, so a profile never gets that price.
const PASS_CALLS_ON: [&str; 2] = ["huggingface", "openrouter"];

/// The built-in catalog's name in the record.
const BUILT_IN_NAME: &str = "models.dev, built into Halter";

/// One provider's models from a catalog, with where and when the catalog was taken.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProviderList {
    /// The provider's models by id, as models.dev serves them.
    pub(crate) models: Value,
    /// The catalog's name in the record.
    pub(crate) catalog: String,
    /// The day the catalog was taken, as `YYYY-MM-DD`.
    pub(crate) date: String,
    /// Why a newer catalog could not be had, when it couldn't.
    pub(crate) download_failed: Option<String>,
}

/// `provider`'s models in the catalog built into Halter. A provider it lacks has none.
pub(crate) fn built_in(provider: &str) -> ProviderList {
    let models = serde_json::from_str::<Value>(BUILT_IN)
        .ok()
        .and_then(|catalog| catalog.pointer(&format!("/{provider}/models")).cloned())
        .unwrap_or(Value::Null);
    ProviderList {
        models,
        catalog: BUILT_IN_NAME.to_owned(),
        date: if ADDED.contains(&provider) {
            ADDED_DATE.to_owned()
        } else {
            BUILT_IN_DATE.to_owned()
        },
        download_failed: None,
    }
}

/// The settings that Halter fills, as the record names them.
const PRICES: &str = "price_usd_per_million_tokens";
const WINDOW: &str = "model.window_tokens";
const READS_PICTURES: &str = "model.reads_pictures";

/// What a catalog is asked for when a profile leaves it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// The prices and the context window.
    PricesAndWindow,
    /// Those, and whether the model reads pictures.
    PicturesToo,
}

impl Wanted {
    /// What a session with the sandbox `setting` asks for. Outside, where benchmarks run, Halter
    /// offers no tool that shows a picture unless the user sets one up, and a benchmark's records
    /// stay as they were.
    pub(crate) fn in_a_session(setting: SandboxSetting) -> Wanted {
        match setting {
            SandboxSetting::Os => Wanted::PicturesToo,
            SandboxSetting::Outside => Wanted::PricesAndWindow,
        }
    }

    /// Whether `profile` leaves out whether its model reads pictures, and that is asked for.
    fn wants_pictures(self, profile: &Profile) -> bool {
        self == Wanted::PicturesToo && profile.model.reads_pictures.is_none()
    }
}

/// The catalog provider to ask for what of `wanted` the `profile` leaves out, or none when it
/// leaves nothing out or Halter doesn't know whose server it talks to.
pub(crate) fn provider_to_ask(profile: &Profile, wanted: Wanted) -> Option<&'static str> {
    let wants = wants_prices(profile)
        || profile.model.window_tokens.is_none()
        || wanted.wants_pictures(profile);
    if wants {
        catalog_provider(profile)
    } else {
        None
    }
}

/// Fills whether the model reads pictures from the built-in catalog, when that is all of `wanted`
/// that `profile` leaves out. A model doesn't stop reading pictures, so no newer list is needed.
/// None when more is left out or the catalog doesn't know the model.
pub(crate) fn fill_pictures_from_built_in(
    profile: &mut Profile,
    today: &str,
    wanted: Wanted,
) -> Option<ProfileDefaults> {
    if provider_to_ask(profile, Wanted::PricesAndWindow).is_some() {
        return None;
    }
    let provider = provider_to_ask(profile, wanted)?;
    fill_from(profile, &built_in(provider), today, wanted)
}

/// Fills what of `wanted` the `profile` leaves out from `list`, as of `today` (`YYYY-MM-DD`), and says what it
/// filled for the record, or none when it filled nothing.
pub(crate) fn fill_from(
    profile: &mut Profile,
    list: &ProviderList,
    today: &str,
    wanted: Wanted,
) -> Option<ProfileDefaults> {
    let filled = fill(profile, &list.models, today, wanted);
    let names: Vec<String> = [
        (filled.prices, PRICES),
        (filled.window_tokens, WINDOW),
        (filled.reads_pictures, READS_PICTURES),
    ]
    .into_iter()
    .filter(|(done, _)| *done)
    .map(|(_, name)| name.to_owned())
    .collect();
    (!names.is_empty()).then(|| ProfileDefaults {
        catalog: list.catalog.clone(),
        catalog_date: list.date.clone(),
        filled: names,
        download_failed: list.download_failed.clone(),
    })
}

/// A model of a provider that Halter can work with, as a catalog lists it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ListedModel {
    /// The id a request names it by.
    pub(crate) id: String,
    /// The highest prices a call with a prompt of its length can be charged, or none when they are
    /// not known.
    pub(crate) prices: Option<Prices>,
    /// Its context window in tokens, if the catalog gives it.
    pub(crate) window_tokens: Option<u64>,
    /// The levels of reasoning effort it takes, the lowest first. Empty for a model without levels.
    pub(crate) efforts: Vec<Effort>,
    /// The most tokens one of its replies can hold, if the catalog gives it.
    pub(crate) most_output_tokens: Option<u32>,
}

/// The models of `provider` in `list` that Halter can work with, as of `today` (`YYYY-MM-DD`), in
/// the catalog's order. One that isn't said to have tool calling is left out, and so is one with a
/// context window that is too small.
pub(crate) fn listed_models(provider: &str, list: &ProviderList, today: &str) -> Vec<ListedModel> {
    let models = list.models.as_object().into_iter().flatten();
    let calls_tools = |model: &Value| {
        model
            .pointer("/capabilities/tools/supported")
            .and_then(Value::as_bool)
            == Some(true)
    };
    models
        .filter(|(_, model)| calls_tools(model))
        .map(|(id, model)| {
            let facts = model_facts(model, today);
            ListedModel {
                id: id.clone(),
                prices: facts.prices.filter(|_| !PASS_CALLS_ON.contains(&provider)),
                window_tokens: facts.window_tokens,
                efforts: efforts(model),
                most_output_tokens: model
                    .pointer("/limit/output")
                    .and_then(Value::as_u64)
                    .and_then(|tokens| u32::try_from(tokens).ok()),
            }
        })
        .filter(|model| {
            model
                .window_tokens
                .is_none_or(|window| window >= SMALLEST_WINDOW)
        })
        .collect()
}

/// What the lists that `at_hand` gives by provider say of the model of `profile`, or none when it
/// is on none that Halter can work with.
pub(crate) fn listed_model(
    profile: &Profile,
    at_hand: impl Fn(&'static str) -> ProviderList,
    today: &str,
) -> Option<ListedModel> {
    let provider = catalog_provider(profile)?;
    let mut models = listed_models(provider, &at_hand(provider), today).into_iter();
    models.find(|model| model.id == profile.model.id)
}

/// `profile` as it was before Halter filled in what `defaults` names.
pub(crate) fn as_written(profile: &Profile, defaults: Option<&ProfileDefaults>) -> Profile {
    let mut profile = profile.clone();
    for name in defaults.iter().flat_map(|defaults| &defaults.filled) {
        match name.as_str() {
            PRICES => profile.price_usd_per_million_tokens = None,
            WINDOW => profile.model.window_tokens = None,
            READS_PICTURES => profile.model.reads_pictures = None,
            // Another build of Halter may fill more, and that stays as it was.
            _ => {}
        }
    }
    profile
}

/// The levels of effort in one model's catalog entry that Halter can ask for.
fn efforts(model: &Value) -> Vec<Effort> {
    let named = model
        .pointer("/capabilities/reasoning/effort")
        .and_then(Value::as_array);
    let named: Vec<&str> = named
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Effort::ALL
        .into_iter()
        .filter(|effort| named.contains(&effort.name()))
        .collect()
}

/// What the catalog says about one model.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelFacts {
    /// The highest prices a call with a prompt of its length can be charged, or none when the
    /// catalog has no text prices.
    pub(crate) prices: Option<Prices>,
    /// The model's context window in tokens, if the catalog gives it.
    pub(crate) window_tokens: Option<u64>,
    /// Whether the model reads pictures, if the catalog says what it reads.
    pub(crate) reads_pictures: Option<bool>,
}

/// Which parts of a profile the catalog filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Filled {
    /// The prices came from the catalog.
    pub(crate) prices: bool,
    /// The context window came from the catalog.
    pub(crate) window_tokens: bool,
    /// Whether the model reads pictures came from the catalog.
    pub(crate) reads_pictures: bool,
}

/// Fills what of `wanted` the `profile` leaves out from `models`, one provider's models by id, as of
/// `today` (`YYYY-MM-DD`). Says which it filled: nothing when the profile already has all of it, or
/// `models` doesn't hold its model.
fn fill(profile: &mut Profile, models: &Value, today: &str, wanted: Wanted) -> Filled {
    let wants_prices = wants_prices(profile);
    let wants_window = profile.model.window_tokens.is_none();
    let Some(facts) = models
        .get(&profile.model.id)
        .map(|model| model_facts(model, today))
    else {
        return Filled::default();
    };
    let mut filled = Filled::default();
    if wants_prices && let Some(prices) = facts.prices {
        profile.price_usd_per_million_tokens = Some(prices);
        filled.prices = true;
    }
    if wants_window && let Some(window) = facts.window_tokens {
        profile.model.window_tokens = Some(window);
        filled.window_tokens = true;
    }
    if wanted.wants_pictures(profile) && facts.reads_pictures.is_some() {
        profile.model.reads_pictures = facts.reads_pictures;
        filled.reads_pictures = true;
    }
    filled
}

/// Whether `profile` leaves out its prices, and the catalog's are never lower than those charged.
fn wants_prices(profile: &Profile) -> bool {
    profile.price_usd_per_million_tokens.is_none()
        && !catalog_provider(profile).is_some_and(|provider| PASS_CALLS_ON.contains(&provider))
}

/// The models.dev provider that serves the profile's model: Anthropic for the Anthropic API,
/// OpenAI for the Responses API with no endpoint named, and otherwise the provider whose server
/// the endpoint is. A server Halter doesn't know, such as one on the user's own machine, has
/// none.
fn catalog_provider(profile: &Profile) -> Option<&'static str> {
    let base_url = profile.model.base_url.as_deref();
    match profile.model.provider {
        Provider::Anthropic => Some("anthropic"),
        Provider::OpenaiResponses if base_url.is_none() => Some("openai"),
        Provider::OpenaiCompatible | Provider::OpenaiResponses => host_provider(base_url?),
        Provider::Local => None,
    }
}

/// The models.dev provider whose server `url` points at, by its host.
fn host_provider(url: &str) -> Option<&'static str> {
    KnownProvider::at(url).map(|provider| provider.catalog_id)
}

/// The facts in one model's catalog entry, as of `today`.
fn model_facts(model: &Value, today: &str) -> ModelFacts {
    ModelFacts {
        prices: model.get("cost").and_then(|cost| prices(cost, today)),
        window_tokens: model.pointer("/limit/context").and_then(Value::as_u64),
        reads_pictures: model
            .pointer("/modalities/input")
            .and_then(Value::as_array)
            .map(|kinds| kinds.iter().filter_map(Value::as_str).any(is_picture)),
    }
}

/// Whether a kind of input is a picture, written as `image` or as a type such as `image/png`.
fn is_picture(kind: &str) -> bool {
    kind == "image" || kind.starts_with("image/")
}

/// The text prices under `cost` as of `today`: for a short prompt, and for each length from which
/// others count, with the hours in which all of them are higher.
fn prices(cost: &Value, today: &str) -> Option<Prices> {
    let of_length = |prompt| Call {
        today,
        prompt,
        hour: None,
    };
    let mut prices = prices_for(cost, of_length(0))?;
    for over_tokens in prompt_steps(cost) {
        let prompt = over_tokens.saturating_add(1);
        let long = prices_for(cost, of_length(prompt))?;
        if long != prices.for_a_prompt_of(over_tokens) {
            prices.long_prompts.push(LongPromptPrices {
                over_tokens,
                input: long.input,
                output: long.output,
                cache_read: long.cache_read,
                cache_write: long.cache_write,
            });
        }
    }
    prices.peak_hours = peak_hours(cost, today);
    Some(prices)
}

/// The hours of the week in which the multipliers in `cost` that go by the hour raise every price.
fn peak_hours(cost: &Value, today: &str) -> Vec<PeakHours> {
    let by_hour: Vec<&Value> = multipliers(cost).filter(|it| raises_by_hour(it)).collect();
    let bounds: BTreeSet<TimeOfDay> = by_hour.iter().flat_map(|it| hour_steps(it)).collect();
    let ends = bounds.iter().skip(1);
    let mut peaks = Vec::new();
    for (from, to) in bounds.iter().zip(ends) {
        let mut in_these: Vec<PeakHours> = Vec::new();
        for day in Day::ALL {
            let call = Call {
                today,
                prompt: 0,
                hour: Some((day, *from)),
            };
            let factor = factor_of(by_hour.iter().copied(), call);
            if factor <= 1.0 {
                continue;
            }
            let is_same = |peak: &&mut PeakHours| peak.factor.total_cmp(&factor).is_eq();
            match in_these.iter_mut().find(is_same) {
                Some(peak) => peak.days.push(day),
                None => in_these.push(PeakHours {
                    days: vec![day],
                    from: *from,
                    to: *to,
                    factor,
                }),
            }
        }
        peaks.append(&mut in_these);
    }
    peaks
}

fn multipliers(cost: &Value) -> impl Iterator<Item = &Value> {
    let multipliers = cost.get("multipliers").and_then(Value::as_array);
    multipliers.into_iter().flatten()
}

/// Whether a multiplier raises prices by the hour or the day of the week. One that depends on the
/// length of a prompt too is left out, since the hours count for prompts of every length.
fn raises_by_hour(multiplier: &Value) -> bool {
    let raises = multiplier.get("factor").and_then(text_factor) > Some(1.0);
    let names_an_hour = names_any(multiplier, &["utc_hours", "utc_days"]);
    raises && names_an_hour && !names_any(multiplier, &["context"])
}

/// Whether one of `keys` stands anywhere in `value`.
fn names_any(value: &Value, keys: &[&str]) -> bool {
    match value {
        Value::Object(fields) => fields
            .iter()
            .any(|(key, inner)| keys.contains(&key.as_str()) || names_any(inner, keys)),
        Value::Array(items) => items.iter().any(|item| names_any(item, keys)),
        _ => false,
    }
}

/// The times of the day at which a condition somewhere in `value` starts or stops to hold, with the
/// start and the end of a day.
fn hour_steps(value: &Value) -> BTreeSet<TimeOfDay> {
    let own = value.get("utc_hours").and_then(Value::as_object);
    let own = own.into_iter().flat_map(|bounds| bounds.values());
    let own = own.filter_map(time_of_day);
    let inner: Vec<&Value> = match value {
        Value::Object(fields) => fields.values().collect(),
        Value::Array(items) => items.iter().collect(),
        _ => Vec::new(),
    };
    own.chain(inner.into_iter().flat_map(hour_steps))
        .chain([TimeOfDay::START, TimeOfDay::END])
        .collect()
}

fn time_of_day(text: &Value) -> Option<TimeOfDay> {
    TimeOfDay::try_from(text.as_str()?.to_owned()).ok()
}

/// The lengths of a prompt, in tokens and the shortest first, past which a condition somewhere in
/// `cost` starts or stops to hold.
fn prompt_steps(cost: &Value) -> BTreeSet<u64> {
    let own = cost.get("context").and_then(Value::as_object);
    let own = own.into_iter().flatten().filter_map(|(bound, tokens)| {
        let tokens = tokens.as_u64()?;
        match bound.as_str() {
            "gt" | "lte" => Some(tokens),
            "gte" | "lt" => tokens.checked_sub(1),
            _ => None,
        }
    });
    let inner: Vec<&Value> = match cost {
        Value::Object(fields) => fields.values().collect(),
        Value::Array(items) => items.iter().collect(),
        _ => Vec::new(),
    };
    own.chain(inner.into_iter().flat_map(prompt_steps))
        .collect()
}

/// The highest text prices that `call` can be charged under `cost`, outside of its `peak_hours`.
fn prices_for(cost: &Value, call: Call<'_>) -> Option<Prices> {
    let input = cost.pointer("/text/input")?;
    let output = cost.pointer("/text/output")?;
    let base_input = number(input, "price")?;
    let read = input.pointer("/cache/read").and_then(Value::as_f64);
    let write = input.pointer("/cache/write").and_then(cache_write);
    let mut prices = Prices {
        input: base_input,
        output: number(output, "price")?,
        cache_read: read.unwrap_or(base_input),
        cache_write: write.unwrap_or(base_input),
        long_prompts: Vec::new(),
        peak_hours: Vec::new(),
    };
    let mut thinking = number(output, "reasoning").unwrap_or(0.0);
    for over in overrides(input, call) {
        take_input_override(&mut prices, over, call);
    }
    for over in overrides(output, call) {
        take(&mut prices.output, over, number(over, "price"), call);
        take(&mut thinking, over, number(over, "reasoning"), call);
    }
    // A call counts its thinking among its output, so the dearer of the two stands for both.
    prices.output = prices.output.max(thinking);
    // Without a cache price, cached input is counted as fresh input, which it never costs more
    // than.
    if read.is_none() {
        prices.cache_read = prices.cache_read.max(prices.input);
    }
    if write.is_none() {
        prices.cache_write = prices.cache_write.max(prices.input);
    }
    let factor = factor_of(multipliers(cost).filter(|it| !raises_by_hour(it)), call);
    Some(Prices {
        input: prices.input * factor,
        output: prices.output * factor,
        cache_read: prices.cache_read * factor,
        cache_write: prices.cache_write * factor,
        long_prompts: Vec::new(),
        peak_hours: Vec::new(),
    })
}

/// What `multipliers` make of the prices of `call` together.
fn factor_of<'a>(multipliers: impl Iterator<Item = &'a Value>, call: Call<'_>) -> f64 {
    multipliers
        .filter_map(|multiplier| {
            let factor = text_factor(multiplier.get("factor")?)?;
            applies(multiplier.get("when")?, factor > 1.0, call).then_some(factor)
        })
        .product()
}

/// The price overrides of one `side` of a model's prices, in the order to apply them to `call`,
/// whatever the catalog's. Where several hold the last counts, so the one for the longest prompts
/// comes after the others. Those that only may hold come at the end, where they raise what the
/// others left.
fn overrides<'a>(side: &'a Value, call: Call<'_>) -> Vec<&'a Value> {
    let may_hold = |over: &Value| {
        let when = over.get("when");
        when.is_some_and(|when| truth(when, call) == Truth::Maybe)
    };
    let overrides = side.get("overrides").and_then(Value::as_array);
    let mut overrides: Vec<&Value> = overrides.into_iter().flatten().collect();
    overrides.sort_by_key(|over| (may_hold(over), prompt_steps(over).pop_last()));
    overrides
}

/// Applies one override of a model's prices for input.
fn take_input_override(prices: &mut Prices, over: &Value, call: Call<'_>) {
    let read = over.pointer("/cache/read").and_then(Value::as_f64);
    let write = over.pointer("/cache/write").and_then(cache_write);
    take(&mut prices.input, over, number(over, "price"), call);
    take(&mut prices.cache_read, over, read, call);
    take(&mut prices.cache_write, over, write, call);
}

/// Puts the price that the override `over` has `offered` in place of `current`, when it counts for
/// `call`.
fn take(current: &mut f64, over: &Value, offered: Option<f64>, call: Call<'_>) {
    if let Some(offered) = offered
        && let Some(when) = over.get("when")
        && applies(when, offered > *current, call)
    {
        *current = offered;
    }
}

/// How long the cache keeps what a request of Halter writes to it: five minutes at Anthropic, as
/// the request asks, and half an hour at OpenAI, where it names no time.
const CACHE_TIMES: [&str; 2] = ["5m", "30m"];

/// The price of writing to the cache for the time Halter's requests get, or the highest when the
/// catalog doesn't name that one.
fn cache_write(write: &Value) -> Option<f64> {
    match write {
        Value::Object(by_time) => CACHE_TIMES
            .iter()
            .find_map(|time| by_time.get(*time)?.as_f64())
            .or_else(|| by_time.values().filter_map(Value::as_f64).reduce(f64::max)),
        other => other.as_f64(),
    }
}

/// A multiplier's factor for text, given as a number or as `{"text": N}`.
fn text_factor(factor: &Value) -> Option<f64> {
    factor
        .as_f64()
        .or_else(|| factor.get("text").and_then(Value::as_f64))
        .filter(|factor| factor.is_finite() && *factor >= 0.0)
}

fn number(entry: &Value, key: &str) -> Option<f64> {
    entry
        .get(key)
        .and_then(Value::as_f64)
        .filter(|price| price.is_finite() && *price >= 0.0)
}

/// What Halter knows of a call that a price may depend on.
#[derive(Debug, Clone, Copy)]
struct Call<'a> {
    /// The day its session started, as `YYYY-MM-DD`.
    today: &'a str,
    /// The length of its prompt in tokens.
    prompt: u64,
    /// The day of the week and the time in UTC, or none for a price that has to hold at any.
    hour: Option<(Day, TimeOfDay)>,
}

/// Whether a condition holds for one of Halter's calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Truth {
    Yes,
    No,
    /// It depends on something Halter doesn't know, such as whether the day is a public holiday.
    Maybe,
}

/// Whether a price under condition `when` is used: when it holds, or when it may hold and
/// using it is the careful side (`raises`), so the cost is never under-counted.
fn applies(when: &Value, raises: bool, call: Call<'_>) -> bool {
    match truth(when, call) {
        Truth::Yes => true,
        Truth::No => false,
        Truth::Maybe => raises,
    }
}

/// Whether every condition in `when` holds.
fn truth(when: &Value, call: Call<'_>) -> Truth {
    let Some(conditions) = when.as_object() else {
        return Truth::Maybe;
    };
    conditions
        .iter()
        .map(|(key, value)| condition(key, value, call))
        .fold(Truth::Yes, both)
}

fn condition(key: &str, value: &Value, call: Call<'_>) -> Truth {
    match key {
        "date" => date(value, call.today),
        "context" => context(value, call.prompt),
        "utc_days" => call.hour.map_or(Truth::Maybe, |(day, _)| days(value, day)),
        "utc_hours" => call
            .hour
            .map_or(Truth::Maybe, |(_, time)| hours(value, time)),
        // Halter asks for no service tier and no batch, and its requests go to a provider's
        // usual, global servers.
        "service_tier" => Truth::No,
        "batch" => matches(value, &Value::Bool(false)),
        "region" => matches(value, &Value::String("global".to_owned())),
        "not" => match truth(value, call) {
            Truth::Yes => Truth::No,
            Truth::No => Truth::Yes,
            Truth::Maybe => Truth::Maybe,
        },
        "all" => each(value, call).fold(Truth::Yes, both),
        "any" => each(value, call).fold(Truth::No, either),
        _ => Truth::Maybe,
    }
}

/// Whether `actual` is what the condition asks for with `equals` or `in`.
fn matches(condition: &Value, actual: &Value) -> Truth {
    let wanted = condition
        .get("equals")
        .map(std::slice::from_ref)
        .or_else(|| {
            condition
                .get("in")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
        });
    match wanted {
        Some(wanted) if wanted.contains(actual) => Truth::Yes,
        Some(_) => Truth::No,
        None => Truth::Maybe,
    }
}

/// Whether a date condition's bounds, each written as `YYYY-MM-DD`, hold for every call of a
/// session started `today`. Prices are fixed when a session starts and kept when it is resumed,
/// so a bound that holds today but can lapse, or that can start to hold later, may hold.
fn date(bounds: &Value, today: &str) -> Truth {
    let Some(bounds) = bounds.as_object() else {
        return Truth::Maybe;
    };
    bounds
        .iter()
        .map(|(bound, day)| {
            let Some(day) = day.as_str() else {
                return Truth::Maybe;
            };
            let holds_today = match bound.as_str() {
                "gte" => today >= day,
                "gt" => today > day,
                "lte" => today <= day,
                "lt" => today < day,
                _ => return Truth::Maybe,
            };
            let lower_bound = matches!(bound.as_str(), "gte" | "gt");
            // A lower bound, once reached, holds for good; an upper bound, once passed, never
            // holds again. The other two can change while a session lasts.
            match (lower_bound, holds_today) {
                (true, true) => Truth::Yes,
                (false, false) => Truth::No,
                (true, false) | (false, true) => Truth::Maybe,
            }
        })
        .fold(Truth::Yes, both)
}

/// Whether every bound of a condition on the prompt's length holds for one of `prompt` tokens.
fn context(bounds: &Value, prompt: u64) -> Truth {
    let Some(bounds) = bounds.as_object() else {
        return Truth::Maybe;
    };
    bounds
        .iter()
        .map(|(bound, tokens)| {
            let Some(tokens) = tokens.as_u64() else {
                return Truth::Maybe;
            };
            let holds = match bound.as_str() {
                "gt" => prompt > tokens,
                "gte" => prompt >= tokens,
                "lt" => prompt < tokens,
                "lte" => prompt <= tokens,
                _ => return Truth::Maybe,
            };
            if holds { Truth::Yes } else { Truth::No }
        })
        .fold(Truth::Yes, both)
}

/// Whether a condition on the day of the week holds on `day`. One that Halter can't read in full may
/// hold on any.
fn days(condition: &Value, day: Day) -> Truth {
    let Some(asked) = condition.as_object() else {
        return Truth::Maybe;
    };
    if asked.keys().any(|key| key != "equals" && key != "in") {
        return Truth::Maybe;
    }
    let listed = asked.get("in").and_then(Value::as_array);
    let named = listed.into_iter().flatten().chain(asked.get("equals"));
    let named: Option<Vec<Day>> = named.map(|name| Day::deserialize(name).ok()).collect();
    match named {
        Some(named) if named.contains(&day) => Truth::Yes,
        Some(named) if !named.is_empty() => Truth::No,
        Some(_) | None => Truth::Maybe,
    }
}

/// Whether a condition on the time of the day holds at `time` and up to the next bound. One whose
/// bounds Halter can't read, or that end before they start as when they go past midnight, may hold at
/// any.
fn hours(bounds: &Value, time: TimeOfDay) -> Truth {
    let Some(bounds) = bounds.as_object() else {
        return Truth::Maybe;
    };
    let from = bounds
        .get("gte")
        .map_or(Some(TimeOfDay::START), time_of_day);
    let to = bounds.get("lt").map_or(Some(TimeOfDay::END), time_of_day);
    let has_others = bounds.keys().any(|bound| bound != "gte" && bound != "lt");
    match from.zip(to) {
        Some((from, to)) if from < to && !has_others => {
            if (from..to).contains(&time) {
                Truth::Yes
            } else {
                Truth::No
            }
        }
        Some(_) | None => Truth::Maybe,
    }
}

fn each<'a>(conditions: &'a Value, call: Call<'a>) -> impl Iterator<Item = Truth> + 'a {
    conditions
        .as_array()
        .into_iter()
        .flatten()
        .map(move |when| truth(when, call))
}

fn both(left: Truth, right: Truth) -> Truth {
    match (left, right) {
        (Truth::No, _) | (_, Truth::No) => Truth::No,
        (Truth::Yes, Truth::Yes) => Truth::Yes,
        _ => Truth::Maybe,
    }
}

fn either(left: Truth, right: Truth) -> Truth {
    match (left, right) {
        (Truth::Yes, _) | (_, Truth::Yes) => Truth::Yes,
        (Truth::No, Truth::No) => Truth::No,
        _ => Truth::Maybe,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-12-16";

    fn profile(text: &str) -> Profile {
        Profile::from_toml(&format!("schema_version = 1\n{text}")).unwrap()
    }

    fn claude() -> Profile {
        profile(
            "[model]\nprovider = \"anthropic\"\nid = \"claude-opus-5-5\"\neffort = \"medium\"\n",
        )
    }

    /// Fills what `profile` leaves out from the built-in catalog, as a session would.
    fn fill_from_built_in(profile: &mut Profile, today: &str) -> Option<ProfileDefaults> {
        let provider = provider_to_ask(profile, Wanted::PricesAndWindow)?;
        fill_from(profile, &built_in(provider), today, Wanted::PricesAndWindow)
    }

    fn deepseek(base_url: &str) -> Profile {
        profile(&format!(
            "[model]\nprovider = \"openai-compatible\"\nid = \"deepseek-flash\"\nbase_url = \"{base_url}\"\n"
        ))
    }

    #[test]
    fn a_claude_profile_gets_its_prices_and_window_from_the_built_in_catalog() {
        let mut claude = claude();

        let defaults = fill_from_built_in(&mut claude, TODAY);

        // The fast, batch and US-only prices are left out: Halter asks for none of them.
        assert_eq!(
            claude.price_usd_per_million_tokens,
            Some(Prices {
                input: 4.0,
                output: 20.0,
                cache_read: 0.2,
                cache_write: 5.0,
                long_prompts: Vec::new(),
                peak_hours: Vec::new(),
            })
        );
        assert_eq!(claude.model.window_tokens, Some(1_000_000));
        assert_eq!(
            defaults,
            Some(ProfileDefaults {
                catalog: "models.dev, built into Halter".to_owned(),
                catalog_date: "2026-12-16".to_owned(),
                filled: vec![
                    "price_usd_per_million_tokens".to_owned(),
                    "model.window_tokens".to_owned()
                ],
                download_failed: None,
            })
        );
    }

    #[test]
    fn a_long_prompt_has_prices_of_its_own_and_a_cache_write_costs_what_openai_takes_for_30_minutes()
     {
        let mut sol = profile("[model]\nprovider = \"openai-responses\"\nid = \"gpt-6.2-sol\"\n");

        fill_from_built_in(&mut sol, TODAY);

        assert_eq!(
            sol.price_usd_per_million_tokens,
            Some(Prices {
                input: 2.0,
                output: 10.0,
                cache_read: 0.1,
                cache_write: 2.5,
                long_prompts: vec![LongPromptPrices {
                    over_tokens: 272_000,
                    input: 4.0,
                    output: 15.0,
                    cache_read: 0.2,
                    cache_write: 5.0,
                }],
                peak_hours: Vec::new(),
            })
        );
    }

    #[test]
    fn what_the_profile_gives_is_kept() {
        let own = Prices {
            input: 1.0,
            output: 2.0,
            cache_read: 0.5,
            cache_write: 1.5,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        };
        let mut claude = claude();
        claude.price_usd_per_million_tokens = Some(own.clone());

        let defaults = fill_from_built_in(&mut claude, TODAY);

        assert_eq!(claude.price_usd_per_million_tokens, Some(own));
        assert_eq!(
            defaults.map(|defaults| defaults.filled),
            Some(vec!["model.window_tokens".to_owned()])
        );

        claude.model.window_tokens = Some(200_000);
        assert_eq!(fill_from_built_in(&mut claude, TODAY), None);
        assert_eq!(claude.model.window_tokens, Some(200_000));
    }

    #[test]
    fn a_profile_with_its_own_window_still_gets_prices() {
        let mut claude = claude();
        claude.model.window_tokens = Some(200_000);

        let defaults = fill_from_built_in(&mut claude, TODAY);

        assert_eq!(claude.model.window_tokens, Some(200_000));
        assert_eq!(
            claude.price_usd_per_million_tokens.map(|p| p.input),
            Some(4.0)
        );
        assert_eq!(
            defaults.map(|defaults| defaults.filled),
            Some(vec!["price_usd_per_million_tokens".to_owned()])
        );
    }

    #[test]
    fn a_negative_factor_or_price_is_ignored() {
        let cost = r#"{"text": {"input": {"price": 1,
                "overrides": [{"when": {"batch": {"equals": false}}, "price": -5}]},
            "output": {"price": 2}},
            "multipliers": [{"when": {"batch": {"equals": false}}, "factor": -1}]}"#;

        assert_eq!(prices_of(cost, TODAY).map(|p| p.input), Some(1.0));
        assert_eq!(
            prices_of(
                r#"{"text": {"input": {"price": -1}, "output": {"price": 2}}}"#,
                TODAY
            ),
            None
        );
    }

    #[test]
    fn deepseek_costs_twice_as_much_in_its_peak_hours_on_weekdays() {
        let mut flash = deepseek("https://api.deepseek.com");

        fill_from_built_in(&mut flash, TODAY);

        // A Chinese public holiday has no peak hours, and Halter doesn't know which days are.
        let peak = |from: &str, to: &str| PeakHours {
            days: Day::ALL[..5].to_vec(),
            from: from.to_owned().try_into().unwrap(),
            to: to.to_owned().try_into().unwrap(),
            factor: 2.0,
        };
        assert_eq!(
            flash.price_usd_per_million_tokens,
            Some(Prices {
                input: 0.15,
                output: 0.6,
                cache_read: 0.003,
                // DeepSeek has no cache write price, so writes count as fresh input.
                cache_write: 0.15,
                long_prompts: Vec::new(),
                peak_hours: vec![peak("01:00", "04:00"), peak("06:00", "10:00")],
            })
        );
        assert_eq!(flash.model.window_tokens, Some(1_048_576));
    }

    #[test]
    fn a_server_halter_does_not_know_or_a_model_the_catalog_lacks_gets_nothing() {
        for url in ["http://127.0.0.1:8080/v1", "https://example.com/v1"] {
            let mut local = deepseek(url);
            assert_eq!(fill_from_built_in(&mut local, TODAY), None);
            assert_eq!(local.price_usd_per_million_tokens, None);
        }
        let mut unknown = claude();
        unknown.model.id = "claude-that-does-not-exist".to_owned();
        assert_eq!(fill_from_built_in(&mut unknown, TODAY), None);
    }

    #[test]
    fn the_record_names_the_catalog_and_any_failed_download() {
        let mut claude = claude();
        let list = ProviderList {
            download_failed: Some("the server could not be reached".to_owned()),
            ..built_in("anthropic")
        };

        let defaults = fill_from(&mut claude, &list, TODAY, Wanted::PricesAndWindow).unwrap();

        assert_eq!(defaults.catalog, "models.dev, built into Halter");
        assert_eq!(defaults.catalog_date, BUILT_IN_DATE);
        assert_eq!(
            defaults.download_failed.as_deref(),
            Some("the server could not be reached")
        );
        assert_eq!(provider_to_ask(&claude, Wanted::PricesAndWindow), None);
    }

    #[test]
    fn a_provider_that_passes_calls_on_gives_a_window_and_no_prices() {
        for (provider, base_url, id) in [
            (
                "openrouter",
                "https://openrouter.ai/api/v1",
                "openai/gpt-oss-120b",
            ),
            (
                "huggingface",
                "https://router.huggingface.co/v1",
                "openai/gpt-oss-120b",
            ),
        ] {
            let mut profile = profile(&format!(
                "[model]\nprovider = \"openai-compatible\"\nid = \"{id}\"\nbase_url = \"{base_url}\"\n"
            ));
            let list = built_in(provider);
            let wanted = Wanted::PricesAndWindow;
            assert_eq!(provider_to_ask(&profile, wanted), Some(provider));
            let filled = fill_from(&mut profile, &list, TODAY, wanted).unwrap();
            assert_eq!(filled.filled, ["model.window_tokens"]);
            assert_eq!(profile.price_usd_per_million_tokens, None);
            assert_eq!(provider_to_ask(&profile, wanted), None);
        }
    }

    #[test]
    fn every_provider_halter_knows_has_prices_in_the_built_in_list() {
        for provider in &halter_models::KNOWN_PROVIDERS {
            let list = built_in(provider.catalog_id).models;
            let models = list.as_object().unwrap();
            let priced = models
                .values()
                .filter(|model| model_facts(model, TODAY).prices.is_some());
            assert!(priced.count() > 0, "{}", provider.name);
        }
    }

    #[test]
    fn the_host_is_read_from_the_url_whatever_its_path_port_or_case() {
        assert_eq!(
            catalog_provider(&deepseek("https://API.DeepSeek.com:443/v1")),
            Some("deepseek")
        );
        assert_eq!(
            catalog_provider(&deepseek("https://api.groq.com/openai/v1")),
            Some("groq")
        );
        assert_eq!(
            catalog_provider(&deepseek("https://api.deepseek.com.example.org")),
            None
        );
    }

    #[test]
    fn a_responses_profile_is_priced_by_openai_or_by_the_host_it_names() {
        let gpt = |base_url: &str| {
            profile(&format!(
                "[model]\nprovider = \"openai-responses\"\nid = \"gpt-6-astra\"\n{base_url}"
            ))
        };
        assert_eq!(catalog_provider(&gpt("")), Some("openai"));
        assert_eq!(
            catalog_provider(&gpt("base_url = \"https://api.deepseek.com\"\n")),
            Some("deepseek")
        );
        assert_eq!(
            catalog_provider(&gpt("base_url = \"http://127.0.0.1:8080/v1\"\n")),
            None
        );

        let mut astra = gpt("");
        fill_from_built_in(&mut astra, TODAY);
        assert!(astra.price_usd_per_million_tokens.is_some());
    }

    /// A catalog with one model, `m` from provider `anthropic`, whose cost is `cost`.
    fn one_model(cost: &str) -> Value {
        serde_json::from_str(&format!(
            r#"{{"m": {{"cost": {cost}, "limit": {{"context": 1000}}}}}}"#
        ))
        .unwrap()
    }

    fn prices_of(cost: &str, today: &str) -> Option<Prices> {
        let mut model = claude();
        model.model.id = "m".to_owned();
        fill(&mut model, &one_model(cost), today, Wanted::PricesAndWindow);
        model.price_usd_per_million_tokens
    }

    #[test]
    fn a_dated_price_change_counts_for_any_day_the_session_may_reach() {
        let multiplier = |when: &str, factor: f64| {
            let cost = format!(
                r#"{{"text": {{"input": {{"price": 1}}, "output": {{"price": 2}}}},
                "multipliers": [{{"when": {{"date": {when}}}, "factor": {{"text": {factor}}}}}]}}"#
            );
            prices_of(&cost, "2026-12-31").map(|p| p.input)
        };

        // A rise from tomorrow, or one that has started, counts already.
        assert_eq!(multiplier(r#"{"gte": "2027-01-01"}"#, 2.0), Some(2.0));
        assert_eq!(multiplier(r#"{"gt": "2026-12-30"}"#, 2.0), Some(2.0));
        // A discount that has started counts, and one that has not yet started doesn't.
        assert_eq!(multiplier(r#"{"gte": "2026-12-31"}"#, 0.5), Some(0.5));
        assert_eq!(multiplier(r#"{"gte": "2027-01-01"}"#, 0.5), Some(1.0));
        // A discount that ends tomorrow may end mid-session, and one that ended is gone.
        assert_eq!(multiplier(r#"{"lt": "2027-01-01"}"#, 0.5), Some(1.0));
        assert_eq!(multiplier(r#"{"lte": "2026-12-30"}"#, 2.0), Some(1.0));
        // A rise that lasts past today counts.
        assert_eq!(multiplier(r#"{"lte": "2027-01-01"}"#, 2.0), Some(2.0));
        // Each bound's edge: a lower bound reached today holds, an upper one passed is gone.
        assert_eq!(multiplier(r#"{"gt": "2026-12-30"}"#, 0.5), Some(0.5));
        assert_eq!(multiplier(r#"{"gt": "2026-12-31"}"#, 0.5), Some(1.0));
        assert_eq!(multiplier(r#"{"lt": "2026-12-31"}"#, 2.0), Some(1.0));
        assert_eq!(multiplier(r#"{"lt": "2026-12-30"}"#, 2.0), Some(1.0));
    }

    #[test]
    fn a_discount_that_may_not_apply_is_left_out_and_a_rise_that_may_is_kept() {
        let cost = r#"{"text": {"input": {"price": 1}, "output": {"price": 2}},
            "multipliers": [
                {"when": {"holiday": {"equals": "CN"}}, "factor": 0.5},
                {"when": {"holiday": {"equals": "US"}}, "factor": 3}]}"#;

        assert_eq!(prices_of(cost, TODAY).map(|p| p.input), Some(3.0));
    }

    /// The usual price of input with a list of `multipliers`, and its peak hours in short.
    fn peaks_of(multipliers: &str) -> (f64, Vec<String>) {
        let cost = format!(
            r#"{{"text": {{"input": {{"price": 1}}, "output": {{"price": 2}}}},
            "multipliers": [{multipliers}]}}"#
        );
        let prices = prices_of(&cost, TODAY).unwrap();
        let short = |peak: &PeakHours| {
            let PeakHours {
                days,
                from,
                to,
                factor,
            } = peak;
            format!("{days:?} {from}-{to} x{factor}")
        };
        (prices.input, prices.peak_hours.iter().map(short).collect())
    }

    #[test]
    fn a_rise_by_the_hour_is_kept_apart_from_the_usual_prices() {
        let all = format!("{:?}", Day::ALL);
        for (multipliers, usual, peaks) in [
            (
                r#"{"when": {"utc_hours": {"gte": "22:30"}}, "factor": 2}"#,
                1.0,
                vec![format!("{all} 22:30-24:00 x2")],
            ),
            (
                r#"{"when": {"utc_days": {"in": ["sat", "sun"]}}, "factor": {"text": 2}}"#,
                1.0,
                vec!["[Sat, Sun] 00:00-24:00 x2".to_owned()],
            ),
            (
                r#"{"when": {"any": [{"utc_hours": {"lt": "02:00"}}, {"utc_hours": {"gte": "23:00"}}]},
                    "factor": 2}"#,
                1.0,
                vec![
                    format!("{all} 00:00-02:00 x2"),
                    format!("{all} 23:00-24:00 x2"),
                ],
            ),
            // Two that hold at once count together.
            (
                r#"{"when": {"utc_hours": {"lt": "02:00"}}, "factor": 2},
                   {"when": {"utc_days": {"equals": "mon"}, "utc_hours": {"lt": "01:00"}}, "factor": 3}"#,
                1.0,
                vec![
                    "[Mon] 00:00-01:00 x6".to_owned(),
                    "[Tue, Wed, Thu, Fri, Sat, Sun] 00:00-01:00 x2".to_owned(),
                    format!("{all} 01:00-02:00 x2"),
                ],
            ),
            // One that goes by nothing else stays in the usual prices.
            (
                r#"{"when": {"utc_hours": {"lt": "02:00"}}, "factor": 2},
                   {"when": {"holiday": {"equals": "CN"}}, "factor": 3}"#,
                3.0,
                vec![format!("{all} 00:00-02:00 x2")],
            ),
            // A discount by the hour is not counted on.
            (
                r#"{"when": {"utc_hours": {"lt": "02:00"}}, "factor": 0.5}"#,
                1.0,
                vec![],
            ),
            // Neither of the two can hold.
            (
                r#"{"when": {"utc_hours": {"lt": "02:00"}, "batch": {"equals": true}}, "factor": 2},
                   {"when": {"utc_hours": {"lt": "02:00"}, "date": {"lt": "2026-01-01"}}, "factor": 2}"#,
                1.0,
                vec![],
            ),
        ] {
            assert_eq!(peaks_of(multipliers), (usual, peaks), "{multipliers}");
        }
    }

    #[test]
    fn a_rise_in_hours_or_on_days_that_cannot_be_read_counts_at_any_time() {
        let all = format!("{:?}", Day::ALL);
        for (multipliers, usual, peaks) in [
            (
                r#"{"when": {"utc_hours": {"around": "02:00"}}, "factor": 2}"#,
                1.0,
                vec![
                    format!("{all} 00:00-02:00 x2"),
                    format!("{all} 02:00-24:00 x2"),
                ],
            ),
            (
                r#"{"when": {"utc_hours": {"gte": "2am"}}, "factor": 2}"#,
                1.0,
                vec![format!("{all} 00:00-24:00 x2")],
            ),
            // So may those that end before they start.
            (
                r#"{"when": {"utc_hours": {"gte": "22:00", "lt": "02:00"}}, "factor": 2}"#,
                1.0,
                vec![
                    format!("{all} 00:00-02:00 x2"),
                    format!("{all} 02:00-22:00 x2"),
                    format!("{all} 22:00-24:00 x2"),
                ],
            ),
            (
                r#"{"when": {"utc_hours": {"gte": "02:00", "lt": "02:00"}}, "factor": 2}"#,
                1.0,
                vec![
                    format!("{all} 00:00-02:00 x2"),
                    format!("{all} 02:00-24:00 x2"),
                ],
            ),
            // And so may days with a name that Halter doesn't know, or with none.
            (
                r#"{"when": {"utc_days": {"in": ["mon", "tuesday"]}}, "factor": 2}"#,
                1.0,
                vec![format!("{all} 00:00-24:00 x2")],
            ),
            (
                r#"{"when": {"utc_days": "mon"}, "factor": 2}"#,
                1.0,
                vec![format!("{all} 00:00-24:00 x2")],
            ),
            (
                r#"{"when": {"utc_days": {"in": []}}, "factor": 2}"#,
                1.0,
                vec![format!("{all} 00:00-24:00 x2")],
            ),
            (
                r#"{"when": {"utc_days": {"in": ["mon"], "or_after": "fri"}}, "factor": 2}"#,
                1.0,
                vec![format!("{all} 00:00-24:00 x2")],
            ),
            (
                r#"{"when": {"utc_hours": "night"}, "factor": 2}"#,
                1.0,
                vec![format!("{all} 00:00-24:00 x2")],
            ),
        ] {
            assert_eq!(peaks_of(multipliers), (usual, peaks), "{multipliers}");
        }
    }

    #[test]
    fn a_rise_by_the_hour_for_long_prompts_alone_counts_for_them_at_any_hour() {
        let cost = r#"{"text": {"input": {"price": 1}, "output": {"price": 1}},
            "multipliers": [{"when": {"utc_hours": {"lt": "02:00"}, "context": {"gt": 1000}},
                "factor": 2}]}"#;

        assert_eq!(input_steps(cost), [(0, 1.0), (1_000, 2.0)]);
        assert_eq!(prices_of(cost, TODAY).unwrap().peak_hours, []);
    }

    #[test]
    fn conditions_combine_as_written() {
        let cost = |when: &str| {
            format!(
                r#"{{"text": {{"input": {{"price": 1}}, "output": {{"price": 1}}}},
                "multipliers": [{{"when": {when}, "factor": 0.5}}]}}"#
            )
        };
        let input = |when: &str| prices_of(&cost(when), TODAY).map(|p| p.input);

        assert_eq!(input(r#"{"batch": {"equals": false}}"#), Some(0.5));
        assert_eq!(input(r#"{"batch": {"equals": true}}"#), Some(1.0));
        assert_eq!(
            input(r#"{"not": {"region": {"equals": "global"}}}"#),
            Some(1.0)
        );
        assert_eq!(input(r#"{"region": {"in": ["eu", "global"]}}"#), Some(0.5));
        assert_eq!(input(r#"{"service_tier": {"equals": "flex"}}"#), Some(1.0));
        assert_eq!(
            input(r#"{"any": [{"batch": {"equals": true}}, {"date": {"gte": "2026-01-01"}}]}"#),
            Some(0.5)
        );
        assert_eq!(
            input(r#"{"all": [{"batch": {"equals": false}}, {"date": {"gt": "2027-01-01"}}]}"#),
            Some(1.0)
        );
        // A discount that rests on something unknown is never counted on.
        assert_eq!(input(r#"{"holiday": {"equals": "CN"}}"#), Some(1.0));
        assert_eq!(input(r#"{"not": {"batch": {"equals": true}}}"#), Some(0.5));
        assert_eq!(
            input(r#"{"all": [{"batch": {"equals": false}}, {"region": {"equals": "global"}}]}"#),
            Some(0.5)
        );
        // A rise that surely doesn't apply is left out.
        let rise = r#"{"text": {"input": {"price": 1}, "output": {"price": 1}},
            "multipliers": [{"when": {"any": [{"batch": {"equals": true}},
                {"region": {"equals": "eu"}}]}, "factor": 2}]}"#;
        assert_eq!(prices_of(rise, TODAY).map(|p| p.input), Some(1.0));
    }

    #[test]
    fn a_longer_context_tier_is_kept_apart_from_the_prices_of_short_prompts() {
        let cost = r#"{"text": {
            "input": {"price": 1, "cache": {"read": 0.1, "write": {"1h": 4, "5m": 2}},
                "overrides": [{"when": {"context": {"gt": 200000}}, "price": 1.5,
                    "cache": {"read": 0.05, "write": 3}}]},
            "output": {"price": 2, "reasoning": 2.5,
                "overrides": [{"when": {"context": {"gt": 200000}}, "price": 3}]}}}"#;

        assert_eq!(
            prices_of(cost, TODAY),
            Some(Prices {
                input: 1.0,
                output: 2.5,
                cache_read: 0.1,
                cache_write: 2.0,
                long_prompts: vec![LongPromptPrices {
                    over_tokens: 200_000,
                    input: 1.5,
                    output: 3.0,
                    cache_read: 0.05,
                    cache_write: 3.0,
                }],
                peak_hours: Vec::new(),
            })
        );
    }

    #[test]
    fn cached_input_without_its_own_price_costs_what_input_costs_at_its_length() {
        let cost = r#"{"text": {
            "input": {"price": 30,
                "overrides": [{"when": {"context": {"gt": 272000}}, "price": 60}]},
            "output": {"price": 180}}}"#;

        let prices = prices_of(cost, TODAY).unwrap();
        assert_eq!((prices.cache_read, prices.cache_write), (30.0, 30.0));
        let long = prices.for_a_prompt_of(272_001);
        assert_eq!((long.cache_read, long.cache_write), (60.0, 60.0));
    }

    /// What input costs under `cost` past each length at which that changes, from 0 on.
    fn input_steps(cost: &str) -> Vec<(u64, f64)> {
        let prices = prices_of(cost, TODAY).unwrap();
        let long = prices.long_prompts.iter();
        let long = long.map(|long| (long.over_tokens, long.input));
        std::iter::once((0, prices.input)).chain(long).collect()
    }

    #[test]
    fn each_length_that_changes_a_price_is_a_step_whichever_way_its_bound_is_written() {
        let overrides = |list: &str| {
            format!(
                r#"{{"text": {{"input": {{"price": 1, "overrides": [{list}]}},
                "output": {{"price": 2}}}}}}"#
            )
        };
        for (list, steps) in [
            (
                r#"{"when": {"context": {"gt": 32000}}, "price": 2},
                   {"when": {"context": {"gt": 128000}}, "price": 3}"#,
                vec![(0, 1.0), (32_000, 2.0), (128_000, 3.0)],
            ),
            (
                r#"{"when": {"context": {"gte": 200000}}, "price": 2}"#,
                vec![(0, 1.0), (199_999, 2.0)],
            ),
            (
                r#"{"when": {"context": {"lt": 1000}}, "price": 0.5}"#,
                vec![(0, 0.5), (999, 1.0)],
            ),
            (
                r#"{"when": {"context": {"gt": 1000, "lte": 2000}}, "price": 2}"#,
                vec![(0, 1.0), (1_000, 2.0), (2_000, 1.0)],
            ),
            // The longest length counts, whichever comes first in the catalog.
            (
                r#"{"when": {"context": {"gt": 128000}}, "price": 3},
                   {"when": {"context": {"gt": 32000}}, "price": 2}"#,
                vec![(0, 1.0), (32_000, 2.0), (128_000, 3.0)],
            ),
            // A price that may count at any length is not lowered by one that surely does.
            (
                r#"{"when": {"utc_hours": {"gte": "01:00"}}, "price": 5},
                   {"when": {"context": {"gt": 1000}}, "price": 3},
                   {"when": {"context": {"gt": 2000}}, "price": 7}"#,
                vec![(0, 5.0), (2_000, 7.0)],
            ),
            (
                r#"{"when": {"context": {"gte": 1000}}, "price": 2},
                   {"when": {"context": {"gt": 1000}}, "price": 3}"#,
                vec![(0, 1.0), (999, 2.0), (1_000, 3.0)],
            ),
            // A step at which nothing changes is none.
            (
                r#"{"when": {"context": {"gt": 1000}}, "price": 1}"#,
                vec![(0, 1.0)],
            ),
            // A bound that Halter can't read may hold for any call.
            (
                r#"{"when": {"context": {"near": 1000}}, "price": 2}"#,
                vec![(0, 2.0)],
            ),
            (
                r#"{"when": {"context": "long"}, "price": 2}"#,
                vec![(0, 2.0)],
            ),
            (
                r#"{"when": {"context": {"gt": "long"}}, "price": 2}"#,
                vec![(0, 2.0)],
            ),
        ] {
            assert_eq!(input_steps(&overrides(list)), steps, "{list}");
        }
    }

    #[test]
    fn a_factor_counts_for_the_prices_of_long_prompts_too_and_can_depend_on_the_length_itself() {
        let cost = r#"{"text": {
                "input": {"price": 1,
                    "overrides": [{"when": {"context": {"gt": 1000}}, "price": 2}]},
                "output": {"price": 1}},
            "multipliers": [
                {"when": {"holiday": {"equals": "CN"}}, "factor": 2},
                {"when": {"context": {"gt": 5000}}, "factor": 3}]}"#;

        assert_eq!(input_steps(cost), [(0, 2.0), (1_000, 4.0), (5_000, 12.0)]);
    }

    #[test]
    fn output_costs_the_dearer_of_writing_and_thinking_at_each_length() {
        let cost = r#"{"text": {"input": {"price": 1}, "output": {"price": 1, "reasoning": 5,
            "overrides": [{"when": {"context": {"gt": 1000}}, "price": 2},
                {"when": {"context": {"gt": 2000}}, "price": 9},
                {"when": {"context": {"gt": 3000}}, "reasoning": 12}]}}}"#;

        let prices = prices_of(cost, TODAY).unwrap();
        let output = |tokens| prices.for_a_prompt_of(tokens).output;
        assert_eq!(
            [1_000, 1_001, 2_001, 3_001].map(output),
            [5.0, 5.0, 9.0, 12.0]
        );
    }

    #[test]
    fn a_model_with_no_text_prices_gets_only_its_window() {
        let mut model = claude();
        assert_eq!(
            fill(&mut model, &Value::Null, TODAY, Wanted::PicturesToo),
            Filled::default()
        );

        let audio_only: Value = serde_json::from_str(
            r#"{"claude-opus-5-5": {
            "cost": {"audio": {"input": {"price": 1}}}, "limit": {"context": 5}}}"#,
        )
        .unwrap();
        let filled = fill(&mut model, &audio_only, TODAY, Wanted::PicturesToo);
        assert_eq!(
            filled,
            Filled {
                prices: false,
                window_tokens: true,
                reads_pictures: false,
            }
        );
        assert_eq!(model.price_usd_per_million_tokens, None);
        assert_eq!(model.model.window_tokens, Some(5));
    }

    /// Whether the built-in catalog says that `id` at `base_url` reads pictures.
    #[test]
    fn a_model_is_found_on_the_list_of_the_provider_at_its_address() {
        let levels = |url: &str| {
            let found = listed_model(&deepseek(url), built_in, "2026-12-22");
            found.map(|model| (model.id, model.efforts.contains(&Effort::Max)))
        };
        let found = Some(("deepseek-flash".to_owned(), true));
        assert_eq!(levels("https://api.deepseek.com/v1"), found);
        assert_eq!(levels("http://localhost:8080/v1"), None);
    }

    fn reads_pictures(id: &str, base_url: &str) -> Option<bool> {
        let mut profile = profile(&format!(
            "[model]\nprovider = \"openai-compatible\"\nid = \"{id}\"\nbase_url = \"{base_url}\"\n"
        ));
        let provider = provider_to_ask(&profile, Wanted::PicturesToo).unwrap();
        fill_from(
            &mut profile,
            &built_in(provider),
            TODAY,
            Wanted::PicturesToo,
        );
        profile.model.reads_pictures
    }

    #[test]
    fn the_built_in_catalog_knows_which_models_read_pictures() {
        let deepinfra = "https://api.deepinfra.com/v1/openai";
        assert_eq!(reads_pictures("Qwen/Qwen4-35B-A3B", deepinfra), Some(true));
        let nvidia = "https://integrate.api.nvidia.com/v1";
        assert_eq!(
            reads_pictures("moonshotai/kimi-k3.1-pro", nvidia),
            Some(true)
        );
        let deepseek = "https://api.deepseek.com";
        assert_eq!(reads_pictures("deepseek-v4-pro", deepseek), Some(false));
        assert_eq!(reads_pictures("no-such-model", deepseek), None);
    }

    #[test]
    fn whether_a_model_reads_pictures_is_asked_only_where_it_counts_and_nobody_said() {
        let mut claude = claude();
        let own = Prices {
            input: 1.0,
            output: 2.0,
            cache_read: 0.1,
            cache_write: 1.5,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        };
        claude.price_usd_per_million_tokens = Some(own);
        claude.model.window_tokens = Some(200_000);
        let outside = Wanted::in_a_session(SandboxSetting::Outside);
        assert_eq!(provider_to_ask(&claude, outside), None);
        let list = built_in("anthropic");
        assert_eq!(fill_from(&mut claude, &list, TODAY, outside), None);
        assert_eq!(claude.model.reads_pictures, None);

        let os = Wanted::in_a_session(SandboxSetting::Os);
        assert_eq!(provider_to_ask(&claude, os), Some("anthropic"));
        let defaults = fill_from(&mut claude, &list, TODAY, os).unwrap();
        assert_eq!(defaults.filled, ["model.reads_pictures"]);
        assert_eq!(claude.model.reads_pictures, Some(true));

        assert_eq!(fill_pictures_from_built_in(&mut claude, TODAY, os), None);
        claude.model.reads_pictures = Some(false);
        assert_eq!(provider_to_ask(&claude, os), None);
        assert_eq!(fill_from(&mut claude, &list, TODAY, os), None);
        assert_eq!(claude.model.reads_pictures, Some(false));
    }

    #[test]
    fn each_part_of_the_built_in_catalog_says_when_it_was_taken() {
        assert_eq!(built_in("anthropic").date, "2026-12-16");
        assert_eq!(built_in("deepinfra").date, "2026-12-23");
        assert_eq!(built_in("nvidia").date, "2026-12-23");
    }

    #[test]
    fn a_picture_is_named_by_its_kind_or_by_its_type() {
        let reads = |kinds: &str| {
            let model = serde_json::from_str(kinds).unwrap();
            model_facts(&model, TODAY).reads_pictures
        };
        let input = |kinds: &str| format!(r#"{{"modalities": {{"input": {kinds}}}}}"#);
        assert_eq!(reads(&input(r#"["text", "image"]"#)), Some(true));
        assert_eq!(reads(&input(r#"["text", "image/png"]"#)), Some(true));
        assert_eq!(
            reads(&input(r#"["text", "video", "application/pdf", "imagery"]"#)),
            Some(false)
        );
        assert_eq!(reads("{}"), None);
    }
}
