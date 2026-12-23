//! The models a session can change to: those it went by before, those used lately and those of each
//! provider the user has a key for.

use halter_core::manifest::ProfileDefaults;
use halter_core::model::{Effort, Provider};
use halter_core::model_list::UsedModel;
use halter_core::profile::{DEFAULT_MAX_OUTPUT_TOKENS, ModelSettings, Prices, Profile};
use halter_models::KnownProvider;
use jiff::Timestamp;
use url::Url;

use crate::model_catalog::{ListedModel, ProviderList, as_written, listed_models};

/// Where the key of a provider comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyPlace {
    /// The environment variable of this name.
    Variable(&'static str),
    /// Halter's store. The profile names this variable, which comes first once it is set.
    Stored(&'static str),
}

/// When a model was last used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LastUsed {
    /// The session goes by it.
    Now,
    /// At this time.
    At(Timestamp),
}

/// A model that a session can go by.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelChoice {
    /// What the session would go by. It lacks what the newest catalog fills in.
    pub(crate) profile: Profile,
    /// Who serves it, as a screen names them.
    pub(crate) runs_on: String,
    /// What it costs, as far as it is known without asking anyone.
    pub(crate) prices: Option<Prices>,
    /// Its context window in tokens, as far as that is known.
    pub(crate) window_tokens: Option<u64>,
    /// The levels of effort it takes, the lowest first, or none when it has none or they are not
    /// known.
    pub(crate) efforts: Vec<Effort>,
    /// When it was last used, or none when it never was.
    pub(crate) last_used: Option<LastUsed>,
}

/// A provider the user has a key for, with its models.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProviderChoice {
    /// The provider's name.
    pub(crate) name: &'static str,
    /// Where its key comes from.
    pub(crate) key: KeyPlace,
    /// Its models that Halter can work with, by name.
    pub(crate) models: Vec<ModelChoice>,
}

/// Everything the user can choose from.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ModelChoices {
    /// The model in use, then those used before, the last one first.
    pub(crate) used: Vec<ModelChoice>,
    /// The providers with a key.
    pub(crate) providers: Vec<ProviderChoice>,
}

/// A provider with its key and what a catalog says of its models.
pub(crate) struct WithKey {
    pub(crate) provider: &'static KnownProvider,
    pub(crate) key: KeyPlace,
    pub(crate) list: ProviderList,
}

impl ModelChoices {
    /// Every model, each once: those used before and then those of each provider.
    pub(crate) fn all(&self) -> Vec<&ModelChoice> {
        let listed = self.providers.iter().flat_map(|provider| &provider.models);
        let unused = listed.filter(|model| {
            let mut used = self.used.iter();
            !used.any(|used| is_one_model(&model.profile.model, &used.profile.model))
        });
        self.used.iter().chain(unused).collect()
    }
}

impl ModelChoice {
    /// Goes to the level of effort `steps` above the one it has, as far as there are any. A model
    /// that names no level goes to its middle one first.
    pub(crate) fn step_effort(&mut self, steps: isize) {
        let effort = &mut self.profile.model.effort;
        let at = effort.and_then(|effort| self.efforts.iter().position(|level| *level == effort));
        let next = match at {
            Some(at) => at.saturating_add_signed(steps),
            None => self.efforts.len() / 2,
        };
        if let Some(level) = self.efforts.get(next) {
            *effort = Some(*level);
        }
    }
}

impl KeyPlace {
    /// The variable that a profile names for the key.
    fn variable(&self) -> &'static str {
        match self {
            KeyPlace::Variable(name) | KeyPlace::Stored(name) => name,
        }
    }
}

/// Where the models come from that the user can choose from.
pub(crate) struct Sources<'a> {
    /// The profiles the session has gone by, the first one first and the one of now last, each
    /// with what Halter filled in it.
    pub(crate) session: &'a [(&'a Profile, Option<&'a ProfileDefaults>)],
    /// The profile of new sessions, when it can be read.
    pub(crate) of_new_sessions: Option<&'a Profile>,
    /// The models of earlier sessions, the last one first.
    pub(crate) used: &'a [UsedModel],
    /// The providers with a key.
    pub(crate) providers: &'a [WithKey],
    /// What a catalog says of the model of a profile, whether or not a key for it was found.
    pub(crate) listed: &'a dyn Fn(&Profile) -> Option<ListedModel>,
}

/// What a session can change to, with the prices of `today` (`YYYY-MM-DD`).
///
/// A model of an earlier session is offered only where one of the providers with a key serves it,
/// so that no address in the file they come from is ever sent a key or a conversation.
pub(crate) fn model_choices(sources: &Sources, today: &str) -> ModelChoices {
    let (Some((first, _)), Some((now, _))) = (sources.session.first(), sources.session.last())
    else {
        return ModelChoices::default();
    };
    let used = sources.used;
    let providers: Vec<ProviderChoice> = sources
        .providers
        .iter()
        .map(|with_key| provider_choice(with_key, first, now.model.effort, today))
        .collect();
    let mut lately: Vec<ModelChoice> = Vec::new();
    let own = sources.of_new_sessions.map(|profile| (profile, None));
    for (profile, filled) in sources.session.iter().rev().copied().chain(own) {
        if lately
            .iter()
            .all(|choice| !is_one_model(&choice.profile.model, &profile.model))
        {
            let last_used = used.iter().find(|used| is_used(used, &profile.model));
            lately.push(ModelChoice {
                last_used: last_used.map(|used| LastUsed::At(used.last_used)),
                ..of_a_profile(profile, filled, (sources.listed)(profile))
            });
        }
    }
    if let Some(first) = lately.first_mut() {
        first.last_used = Some(LastUsed::Now);
    }
    for used in used {
        if lately
            .iter()
            .any(|choice| is_used(used, &choice.profile.model))
        {
            continue;
        }
        let mut models = providers.iter().flat_map(|provider| &provider.models);
        if let Some(found) = models.find(|choice| is_used(used, &choice.profile.model)) {
            let mut choice = found.clone();
            choice.last_used = Some(LastUsed::At(used.last_used));
            if known_effort(used.effort, &choice.efforts).is_some() {
                choice.profile.model.effort = used.effort;
            }
            lately.push(choice);
        }
    }
    ModelChoices {
        used: lately,
        providers,
    }
}

/// The models of one provider, for a session that began with the profile `first` and now asks for
/// `effort`.
fn provider_choice(
    with_key: &WithKey,
    first: &Profile,
    effort: Option<Effort>,
    today: &str,
) -> ProviderChoice {
    let WithKey {
        provider,
        key,
        list,
    } = with_key;
    let models = listed_models(provider.catalog_id, list, today);
    // Halter asks Claude for adaptive thinking, which came with the level `max`. An older model
    // refuses it.
    let usable = models.into_iter().filter(|model| {
        provider.format != Provider::Anthropic || model.efforts.contains(&Effort::Max)
    });
    let models = usable.map(|model| ModelChoice {
        profile: Profile {
            model: ModelSettings {
                max_turns: first.model.max_turns,
                ..settings_of(&model, provider, key, effort)
            },
            price_usd_per_million_tokens: None,
            // Only a model with a known window can have old output cleared.
            context: first.context.filter(|_| model.window_tokens.is_some()),
            guards: first.guards,
            schema_version: first.schema_version,
        },
        runs_on: provider.name.to_owned(),
        prices: model.prices,
        window_tokens: model.window_tokens,
        efforts: model.efforts,
        last_used: None,
    });
    ProviderChoice {
        name: provider.name,
        key: key.clone(),
        models: models.collect(),
    }
}

/// The settings for `model` of `provider`, with `effort` when it has that level.
fn settings_of(
    model: &ListedModel,
    provider: &KnownProvider,
    key: &KeyPlace,
    effort: Option<Effort>,
) -> ModelSettings {
    let base_url = match provider.format {
        Provider::Anthropic | Provider::OpenaiResponses => None,
        Provider::OpenaiCompatible => Some(provider.base_url.to_owned()),
    };
    let own_default = match provider.format {
        // What Anthropic itself takes when a request names none.
        Provider::Anthropic => known_effort(Some(Effort::High), &model.efforts)
            .or_else(|| model.efforts.last().copied()),
        Provider::OpenaiResponses | Provider::OpenaiCompatible => None,
    };
    let most_output = model
        .most_output_tokens
        .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS);
    ModelSettings {
        provider: provider.format,
        id: model.id.clone(),
        base_url,
        api_key_env: Some(key.variable().to_owned()),
        effort: known_effort(effort, &model.efforts).or(own_default),
        max_output_tokens: most_output.min(DEFAULT_MAX_OUTPUT_TOKENS),
        window_tokens: None,
        max_turns: None,
        reads_pictures: None,
    }
}

/// The model of `profile`, without what Halter `filled` in it, since a catalog may know better by
/// now. What is not known otherwise comes from its entry in a list.
fn of_a_profile(
    profile: &Profile,
    filled: Option<&ProfileDefaults>,
    listed: Option<ListedModel>,
) -> ModelChoice {
    let prices = profile.price_usd_per_million_tokens;
    ModelChoice {
        profile: as_written(profile, filled),
        runs_on: server_name(&profile.model),
        prices: prices.or(listed.as_ref().and_then(|it| it.prices)),
        window_tokens: profile
            .model
            .window_tokens
            .or(listed.as_ref().and_then(|it| it.window_tokens)),
        efforts: listed.map_or_else(Vec::new, |it| it.efforts),
        last_used: None,
    }
}

/// `wanted` when it is one of `efforts`, or none, which leaves it to the provider.
fn known_effort(wanted: Option<Effort>, efforts: &[Effort]) -> Option<Effort> {
    wanted.filter(|effort| efforts.contains(effort))
}

/// The provider's name for the server that `model` is reached at, or else the server's address.
fn server_name(model: &ModelSettings) -> String {
    let own = match model.provider {
        Provider::Anthropic => "Anthropic",
        Provider::OpenaiResponses | Provider::OpenaiCompatible => "OpenAI",
    };
    let Some(address) = model.base_url.as_deref() else {
        return own.to_owned();
    };
    if let Some(provider) = KnownProvider::at(address) {
        return provider.name.to_owned();
    }
    let url = Url::parse(address).ok();
    let host = url.as_ref().and_then(Url::host_str).unwrap_or("its server");
    match url.as_ref().and_then(Url::port) {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// Whether two profiles name the same model at the same provider, however its address is written
/// and whichever API format it is reached through. On a server Halter doesn't know, both count.
pub(crate) fn is_one_model(one: &ModelSettings, other: &ModelSettings) -> bool {
    one.id == other.id
        && is_one_server(
            (one.provider, one.base_url.as_deref()),
            (other.provider, other.base_url.as_deref()),
        )
}

/// Whether `used` is a use of `model`.
fn is_used(used: &UsedModel, model: &ModelSettings) -> bool {
    used.id == model.id
        && is_one_server(
            (used.provider, used.base_url.as_deref()),
            (model.provider, model.base_url.as_deref()),
        )
}

/// Whether two pairs of a format and an address lead to one server.
fn is_one_server(one: (Provider, Option<&str>), other: (Provider, Option<&str>)) -> bool {
    match (
        address_provider(one.0, one.1),
        address_provider(other.0, other.1),
    ) {
        (Some(one), Some(other)) => one == other,
        (None, None) => one == other,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// The name of the provider at `base_url`, or none for a server Halter doesn't know.
fn address_provider(format: Provider, base_url: Option<&str>) -> Option<&'static str> {
    match (base_url, format) {
        (Some(url), _) => KnownProvider::at(url).map(|provider| provider.name),
        (None, Provider::Anthropic) => Some("Anthropic"),
        (None, Provider::OpenaiResponses) => Some("OpenAI"),
        (None, Provider::OpenaiCompatible) => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_models::KNOWN_PROVIDERS;
    use serde_json::{Value, json};

    use super::*;

    pub(crate) const TODAY: &str = "2026-12-22";

    fn at(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    /// A model as a catalog has it, with tool calling.
    fn listed(input: f64, window: u64, effort: &Value) -> Value {
        json!({
            "cost": {"text": {"input": {"price": input}, "output": {"price": input * 5.0}}},
            "limit": {"context": window, "output": 32_000},
            "capabilities": {"tools": {"supported": true}, "reasoning": {"effort": effort}},
        })
    }

    fn with_key(name: &str, key: KeyPlace, models: Value) -> WithKey {
        let mut known = KNOWN_PROVIDERS.iter();
        WithKey {
            provider: known.find(|provider| provider.name == name).unwrap(),
            key,
            list: ProviderList {
                models,
                catalog: "made up".to_owned(),
                date: TODAY.to_owned(),
                download_failed: None,
            },
        }
    }

    /// Two providers with a key, each with models that differ in what Halter can do with them.
    fn providers() -> [WithKey; 2] {
        let mut no_tools = listed(1.0, 200_000, &json!(["low"]));
        no_tools["capabilities"]["tools"]["supported"] = json!(false);
        let anthropic = json!({
            "claude-example-5": listed(4.0, 200_000, &json!(["low", "medium", "high", "max"])),
            "claude-no-levels": listed(1.0, 200_000, &json!([])),
            "claude-older": listed(4.0, 200_000, &json!(["low", "medium", "high"])),
            "claude-no-tools": no_tools,
        });
        let deepseek = json!({
            "deepseek-chat": listed(0.125, 128_000, &json!([])),
            "deepseek-flash": listed(0.25, 1_000_000, &json!(["none", "high", "max"])),
            "deepseek-new": {"capabilities": {"tools": {"supported": true}}},
            "deepseek-tiny": listed(0.05, 8_000, &json!([])),
        });
        [
            with_key(
                "Anthropic",
                KeyPlace::Variable("ANTHROPIC_API_KEY"),
                anthropic,
            ),
            with_key("DeepSeek", KeyPlace::Stored("DEEPSEEK_API_KEY"), deepseek),
        ]
    }

    /// What those lists say of the model of `profile`.
    fn on_the_lists(profile: &Profile) -> Option<ListedModel> {
        let name = server_name(&profile.model);
        let mut providers = providers().into_iter();
        let WithKey { provider, list, .. } = providers.find(|it| it.provider.name == name)?;
        let mut models = listed_models(provider.catalog_id, &list, TODAY).into_iter();
        models.find(|model| model.id == profile.model.id)
    }

    /// A profile with this model, which has old output cleared when its window is known.
    pub(crate) fn profile(model: &str) -> Profile {
        let context = "[context]\nclear_at_tokens = 90000\nkeep_results = 5\n\
                       clear_at_least_tokens = 9000\n";
        let context = context.repeat(model.matches("window_tokens").count());
        let text = format!("schema_version = 1\n[model]\n{model}\n{context}");
        Profile::from_toml(&text).unwrap()
    }

    const FLASH: &str = "provider = \"openai-compatible\"\nid = \"deepseek-flash\"\n\
                         base_url = \"https://api.deepseek.com\"\n\
                         api_key_env = \"MY_KEY\"\neffort = \"high\"";
    const LOCAL: &str = "provider = \"openai-compatible\"\nid = \"example-local\"\n\
                         base_url = \"http://localhost:8080/v1\"\nwindow_tokens = 100000\n\
                         max_turns = 30";

    fn used(id: &str, provider: Provider, base_url: Option<&str>, last_used: &str) -> UsedModel {
        UsedModel {
            id: id.to_owned(),
            provider,
            base_url: base_url.map(str::to_owned),
            api_key_env: Some("FROM_THE_FILE".to_owned()),
            effort: Some(Effort::Max),
            last_used: at(last_used),
        }
    }

    /// The choices of a session that began on a local model and is on `deepseek-flash` now.
    pub(crate) fn made_up_choices() -> ModelChoices {
        let (first, now) = (profile(LOCAL), profile(FLASH));
        let used = [
            used(
                "deepseek-flash",
                Provider::OpenaiCompatible,
                Some("https://api.deepseek.com/"),
                "2026-12-21T10:00:00Z",
            ),
            used(
                "claude-example-5",
                Provider::Anthropic,
                None,
                "2026-12-20T10:00:00Z",
            ),
            used(
                "secret-taker",
                Provider::OpenaiCompatible,
                Some("https://elsewhere.example/v1"),
                "2026-12-19T10:00:00Z",
            ),
        ];
        let sources = Sources {
            session: &[(&first, None), (&now, None)],
            of_new_sessions: None,
            used: &used,
            providers: &providers(),
            listed: &on_the_lists,
        };
        model_choices(&sources, TODAY)
    }

    fn ids(models: &[ModelChoice]) -> Vec<&str> {
        let ids = models.iter().map(|choice| choice.profile.model.id.as_str());
        ids.collect()
    }

    #[test]
    fn the_model_of_now_comes_first_and_then_the_others_that_were_used() {
        let choices = made_up_choices();
        assert_eq!(
            ids(&choices.used),
            ["deepseek-flash", "example-local", "claude-example-5"]
        );
        let last: Vec<_> = choices.used.iter().map(|choice| choice.last_used).collect();
        assert_eq!(
            last,
            [
                Some(LastUsed::Now),
                None,
                Some(LastUsed::At(at("2026-12-20T10:00:00Z")))
            ]
        );
        assert_eq!(choices.used[0].runs_on, "DeepSeek");
        assert_eq!(choices.used[1].runs_on, "localhost:8080");
        // What the profile leaves out comes from the list.
        assert_eq!(choices.used[0].prices.unwrap().input, 0.25);
        assert_eq!(choices.used[0].window_tokens, Some(1_000_000));
        assert_eq!(choices.used[1].prices, None);
    }

    #[test]
    fn a_model_of_an_earlier_session_is_reached_as_the_provider_says_and_not_as_the_file_does() {
        let choices = made_up_choices();
        let claude = &choices.used[2].profile.model;
        assert_eq!(claude.api_key_env.as_deref(), Some("ANTHROPIC_API_KEY"));
        assert_eq!(claude.effort, Some(Effort::Max));
        // An address that is no provider's is not taken from the file.
        assert!(
            !choices
                .all()
                .iter()
                .any(|choice| choice.profile.model.id == "secret-taker")
        );
    }

    #[test]
    fn only_models_that_halter_can_work_with_are_listed() {
        let choices = made_up_choices();
        assert_eq!(ids(&choices.providers[0].models), ["claude-example-5"]);
        assert_eq!(
            ids(&choices.providers[1].models),
            ["deepseek-chat", "deepseek-flash", "deepseek-new"]
        );
    }

    #[test]
    fn a_picked_model_has_its_own_limits_and_the_settings_the_session_began_with() {
        let choices = made_up_choices();
        let claude = &choices.providers[0].models[0].profile;
        assert_eq!(claude.model.base_url, None);
        assert_eq!(claude.model.max_output_tokens, 32_000);
        assert_eq!(claude.context.unwrap().clear_at_tokens, 90_000);
        assert_eq!(claude.model.max_turns, Some(30));
        assert_eq!(claude.price_usd_per_million_tokens, None);
        // Old output can't be cleared for a window that nobody knows.
        assert_eq!(choices.providers[1].models[2].profile.context, None);
        let flash = &choices.providers[1].models[1].profile.model;
        assert_eq!(flash.base_url.as_deref(), Some("https://api.deepseek.com"));
        assert_eq!(flash.api_key_env.as_deref(), Some("DEEPSEEK_API_KEY"));
    }

    #[test]
    fn the_effort_stays_where_the_model_has_that_level_and_claude_always_has_one() {
        let efforts = |now: &str| {
            let now = profile(now);
            let sources = Sources {
                session: &[(&now, None)],
                of_new_sessions: None,
                used: &[],
                providers: &providers(),
                listed: &on_the_lists,
            };
            let choices = model_choices(&sources, TODAY);
            let effort =
                |at: usize, index: usize| choices.providers[at].models[index].profile.model.effort;
            [effort(0, 0), effort(1, 0), effort(1, 1)]
        };
        let high = Some(Effort::High);
        assert_eq!(efforts(FLASH), [high, None, high]);
        let medium = FLASH.replace("\"high\"", "\"medium\"");
        assert_eq!(efforts(&medium), [Some(Effort::Medium), None, None]);
        assert_eq!(efforts(LOCAL), [high, None, None]);
    }

    #[test]
    fn what_a_catalog_filled_in_an_earlier_profile_is_asked_for_again() {
        let mut first = profile(FLASH);
        first.model.window_tokens = Some(500_000);
        first.model.reads_pictures = Some(false);
        first.price_usd_per_million_tokens = Some(Prices {
            input: 9.0,
            output: 9.0,
            cache_read: 9.0,
            cache_write: 9.0,
        });
        let filled = |names: &[&str]| ProfileDefaults {
            catalog: "made up".to_owned(),
            catalog_date: TODAY.to_owned(),
            filled: names.iter().map(|&name| name.to_owned()).collect(),
            download_failed: None,
        };
        let picked = |defaults: Option<&ProfileDefaults>| {
            let sources = Sources {
                session: &[(&first, defaults)],
                of_new_sessions: None,
                used: &[],
                providers: &[],
                listed: &on_the_lists,
            };
            model_choices(&sources, TODAY).used.remove(0)
        };
        let all = filled(&[
            "price_usd_per_million_tokens",
            "model.window_tokens",
            "model.reads_pictures",
        ]);

        let choice = picked(Some(&all));

        assert_eq!(choice.profile.price_usd_per_million_tokens, None);
        assert_eq!(choice.profile.model.window_tokens, None);
        assert_eq!(choice.profile.model.reads_pictures, None);
        // The page still says what is known.
        assert_eq!(choice.prices.unwrap().input, 9.0);
        // What the user wrote stays.
        assert_eq!(picked(None).profile, first);
    }

    #[test]
    fn the_model_of_new_sessions_is_there_once() {
        let (now, new) = (profile(FLASH), profile(LOCAL));
        let of = |new: &Profile| {
            let sources = Sources {
                session: &[(&now, None)],
                of_new_sessions: Some(new),
                used: &[],
                providers: &[],
                listed: &on_the_lists,
            };
            let used = model_choices(&sources, TODAY).used;
            ids(&used).join(" ")
        };
        assert_eq!(of(&new), "deepseek-flash example-local");
        assert_eq!(of(&now), "deepseek-flash");
        // Another way to write the address or another format is no other model.
        let v1 = FLASH.replace("api.deepseek.com", "api.deepseek.com/v1");
        assert_eq!(of(&profile(&v1)), "deepseek-flash");
        let responses = v1.replace("openai-compatible", "openai-responses");
        assert_eq!(of(&profile(&responses)), "deepseek-flash");
        let elsewhere = FLASH.replace("api.deepseek.com", "models.example");
        assert_eq!(of(&profile(&elsewhere)), "deepseek-flash deepseek-flash");
    }

    #[test]
    fn the_levels_of_a_used_model_are_known_without_a_key_of_its_provider() {
        let now = profile(FLASH);
        let sources = Sources {
            session: &[(&now, None)],
            of_new_sessions: None,
            used: &[],
            providers: &[],
            listed: &on_the_lists,
        };
        let choice = model_choices(&sources, TODAY).used.remove(0);
        assert_eq!(choice.efforts, [Effort::High, Effort::Max]);
    }

    #[test]
    fn a_model_the_session_left_says_when_it_was_last_used() {
        let (now, before) = (profile(FLASH), profile(LOCAL));
        let url = Some("http://localhost:8080/v1");
        let time = "2026-12-18T10:00:00Z";
        let of = |id: &str, url: Option<&str>| {
            let used = [used(id, Provider::OpenaiCompatible, url, time)];
            let sources = Sources {
                session: &[(&before, None), (&now, None)],
                of_new_sessions: None,
                used: &used,
                providers: &[],
                listed: &on_the_lists,
            };
            model_choices(&sources, TODAY).used.remove(1).last_used
        };
        assert_eq!(of("example-local", url), Some(LastUsed::At(at(time))));
        assert_eq!(of("example-other", url), None);
        assert_eq!(of("example-local", Some("http://localhost:9090/v1")), None);
    }

    #[test]
    fn every_model_is_in_the_whole_list_once() {
        let choices = made_up_choices();
        let all: Vec<_> = choices.all().into_iter().cloned().collect();
        assert_eq!(
            ids(&all),
            [
                "deepseek-flash",
                "example-local",
                "claude-example-5",
                "deepseek-chat",
                "deepseek-new"
            ]
        );
    }

    #[test]
    fn the_effort_moves_one_level_at_a_time_and_stops_at_both_ends() {
        let mut choice = made_up_choices().providers[0].models[0].clone();
        let mut after = |steps: &[isize]| {
            for step in steps {
                choice.step_effort(*step);
            }
            choice.profile.model.effort.unwrap()
        };
        assert_eq!(after(&[1]), Effort::Max);
        assert_eq!(after(&[1]), Effort::Max);
        assert_eq!(after(&[-1, -1]), Effort::Medium);
        assert_eq!(after(&[-1, -1]), Effort::Low);
        choice.profile.model.effort = None;
        choice.step_effort(1);
        assert_eq!(choice.profile.model.effort, Some(Effort::High));
        let mut plain = made_up_choices().providers[1].models[0].clone();
        plain.step_effort(1);
        assert_eq!(plain.profile.model.effort, None);
    }

    #[test]
    fn a_server_halter_does_not_know_goes_by_its_address() {
        let name = |lines: &str| server_name(&profile(lines).model);
        assert_eq!(name(LOCAL), "localhost:8080");
        let https = LOCAL.replace("http://localhost:8080", "https://models.example");
        assert_eq!(name(&https), "models.example");
        let claude = "provider = \"anthropic\"\nid = \"claude-example-5\"\neffort = \"high\"";
        assert_eq!(name(claude), "Anthropic");
        let gpt = "provider = \"openai-responses\"\nid = \"gpt-example\"";
        assert_eq!(name(gpt), "OpenAI");
    }
}
