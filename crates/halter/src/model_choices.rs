//! The models a session can change to: those it went by before, those used lately and those of each
//! provider the user has a key for.

use halter_core::changed_profile::ChangedProfile;
use halter_core::compaction::{Compaction, due_after_change};
use halter_core::event::Line;
use halter_core::manifest::ProfileDefaults;
use halter_core::model::{Effort, Provider};
use halter_core::model_list::{
    AddedServer, LocalModel, ModelSpeed, ModelTest, ToolCalls, UsedModel,
};
use halter_core::policy::OnlyLocal;
use halter_core::profile::{DEFAULT_MAX_OUTPUT_TOKENS, ModelSettings, Prices, Profile};
use halter_core::server_url::ServerUrl;
use halter_models::{CannotUse, KnownProvider, LocalServer};
use jiff::Timestamp;
use url::Url;

use crate::key_test::KeyToAdd;
use crate::local_models::{Asks, OnThisMachine, WhyNot, provider_on_this_machine};
use crate::local_run::fill_local;
use crate::model_catalog::{ListedModel, ProviderList, as_written, listed_models};
use crate::models_here::MACHINE;
use crate::only_local::is_reached_here;
use crate::open_models::DownloadsHere;

/// Where the key of a provider comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyPlace {
    /// The environment variable of this name.
    Variable(&'static str),
    /// Halter's store. The variable name is the fallback when the stored key is missing;
    /// `accounts` names every stored key for this provider.
    Stored {
        /// The environment variable, for profiles that use one.
        variable: &'static str,
        /// Every account name stored for this provider, in alphabetical order.
        accounts: Vec<String>,
    },
    /// Stored accounts that can be chosen even when a variable is set.
    Accounts {
        /// The exact address of the accounts, even when the provider catalog has no models.
        address: halter_core::key_address::KeyAddress,
        /// The provider variable in the environment, if one is set.
        variable: Option<&'static str>,
        /// The accounts at this exact address.
        names: Vec<String>,
    },
    /// No key is needed, or the user named its variable for the server.
    NotNeeded,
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
    /// A hosted catalog row can inherit an account; a row from a profile has its own selector.
    pub(crate) inherits_key: bool,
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
    /// What there is to say of it when a server on this machine has it.
    pub(crate) on_this_machine: Option<OnThisMachine>,
    /// What its test told, when Halter runs it itself and tested it.
    pub(crate) test: Option<ModelTest>,
}

/// A provider the user has a key for or a server on this machine, with its models.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProviderChoice {
    /// The provider's name.
    pub(crate) name: String,
    /// Where its key comes from.
    pub(crate) key: KeyPlace,
    /// Its models by name. Only a server on this machine has some that Halter can't work with.
    pub(crate) models: Vec<ModelChoice>,
}

/// Everything the user can choose from.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ModelChoices {
    /// The model in use, those used before, the last one first, and then those that Halter can run
    /// itself and never did.
    pub(crate) used: Vec<ModelChoice>,
    /// The providers with a key, and then the servers on this machine.
    pub(crate) providers: Vec<ProviderChoice>,
    /// The model that new sessions start with.
    pub(crate) of_new_sessions: OfNewSessions,
    /// The keys that the user can give Halter.
    pub(crate) keys_to_add: KeysToAdd,
    /// Saved account labels by exact endpoint, without credentials.
    pub(crate) accounts: Vec<(halter_core::key_address::KeyAddress, Vec<String>)>,
    /// The environment variables that have a key, each with the exact endpoint it is for.
    pub(crate) key_variables: Vec<(halter_core::key_address::KeyAddress, String)>,
    /// Whether an open session can use the account manager.
    pub(crate) may_manage_keys: bool,
    /// What there is to know before a model is downloaded, or none where Halter runs no models.
    pub(crate) downloads: Option<DownloadsHere>,
    /// Whether only models that run on this machine are among them, and who asked for that.
    pub(crate) only_local: OnlyLocal,
}

/// The keys that Halter can store.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct KeysToAdd {
    /// The providers that a stored key would be used for. None when nothing can be stored.
    pub(crate) providers: Vec<KeyToAdd>,
    /// Where the keys are stored, as in `the macOS Keychain`.
    pub(crate) place: &'static str,
}

/// The model that new sessions start with, as far as it matters to a change of the open one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OfNewSessions {
    /// The one in the user's profile file, or none where that can't be read. A change is saved
    /// there.
    Saved(Option<ModelSettings>),
    /// The one that this flag decides, so that a change holds in the open session only.
    FromFlag(&'static str),
}

impl Default for OfNewSessions {
    fn default() -> OfNewSessions {
        OfNewSessions::Saved(None)
    }
}

/// Where a model that the user picked counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickedFor {
    /// In this session and in new ones.
    NewSessionsToo,
    /// In this session.
    ThisSession,
}

/// The model that the user picked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Picked {
    /// What the session is to go by.
    pub(crate) profile: Profile,
    /// The server on this machine that the user agreed to for it, to be remembered.
    pub(crate) agreed: Option<AddedServer>,
    /// Where it counts.
    pub(crate) counts: PickedFor,
    /// What it costs per million tokens, when that is known.
    pub(crate) prices: Option<Prices>,
    /// Its context window in tokens, when that is known.
    pub(crate) window_tokens: Option<u64>,
    /// How fast it is, when Halter runs it itself and measured it.
    pub(crate) speed: Option<ModelSpeed>,
}

impl Picked {
    /// What the session in `lines` takes out of the model's view once it goes on with this model, or
    /// none when the whole conversation stays in it.
    pub(crate) fn compacts(&self, lines: &[Line]) -> Option<Compaction> {
        due_after_change(lines, &self.change())
    }

    /// The change of the session to this model, as far as it is known before a catalog fills it.
    pub(crate) fn change(&self) -> ChangedProfile {
        let mut settings = self.profile.clone();
        settings.model.window_tokens = settings.model.window_tokens.or(self.window_tokens);
        ChangedProfile::new(settings, None)
    }
}

/// A provider with its key and what a catalog says of its models.
pub(crate) struct WithKey {
    pub(crate) provider: &'static KnownProvider,
    pub(crate) key: KeyPlace,
    pub(crate) list: ProviderList,
}

impl ModelChoices {
    /// The same choices where no file of the user's may change: a yes to a server is not
    /// remembered then, so it is asked for each time.
    pub(crate) fn with_nothing_saved(mut self, flag: &'static str) -> ModelChoices {
        self.of_new_sessions = OfNewSessions::FromFlag(flag);
        let listed = self.providers.iter_mut().flat_map(|it| &mut it.models);
        for choice in self.used.iter_mut().chain(listed) {
            if let Some(here) = &mut choice.on_this_machine
                && matches!(here.asks, Asks::Once(_))
            {
                here.asks = Asks::EachTime;
            }
        }
        self
    }

    /// The same choices without what runs elsewhere, where `only_local` asks for that. A model on
    /// this machine whose server sends the conversation on stays in the list and can't be picked.
    pub(crate) fn kept_to(mut self, only_local: OnlyLocal) -> ModelChoices {
        self.only_local = only_local;
        if !only_local.is_on() {
            return self;
        }
        self.keys_to_add = KeysToAdd::default();
        self.may_manage_keys = false;
        self.providers.retain(|it| it.key == KeyPlace::NotNeeded);
        self.used
            .retain(|choice| is_reached_here(&choice.profile.model));
        let listed = self.providers.iter_mut().flat_map(|it| &mut it.models);
        for choice in self.used.iter_mut().chain(listed) {
            if let Some(here) = &mut choice.on_this_machine
                && here.leaves == Some(true)
            {
                here.cannot = Some(WhyNot::OnlyLocal);
            }
        }
        self
    }

    /// Every model that Halter can work with, each once: those used before and then those of each provider.
    pub(crate) fn all(&self) -> Vec<&ModelChoice> {
        let listed = self.providers.iter().flat_map(ProviderChoice::usable);
        let unused = listed.filter(|model| {
            let mut used = self.used.iter();
            !used.any(|used| is_one_model(&model.profile.model, &used.profile.model))
        });
        let used = self.used.iter().filter(|model| model.cannot().is_none());
        used.chain(unused).collect()
    }
}

impl ProviderChoice {
    /// Its models that Halter can work with.
    pub(crate) fn usable(&self) -> impl Iterator<Item = &ModelChoice> {
        self.models.iter().filter(|model| model.cannot().is_none())
    }
}

impl ModelChoice {
    /// The choice as the user makes it when there is nothing to ask first. A model that Halter asks
    /// about each time is for one session, since a new session would start on it with no question.
    pub(crate) fn picked(&self, counts: PickedFor) -> Picked {
        let asks = self.on_this_machine.as_ref().map(|here| &here.asks);
        let counts = match asks {
            Some(Asks::EachTime) => PickedFor::ThisSession,
            Some(Asks::Once(_) | Asks::No) | None => counts,
        };
        Picked {
            profile: self.profile.clone(),
            agreed: None,
            counts,
            prices: self.prices.clone(),
            window_tokens: self.window_tokens,
            speed: self.test.and_then(|test| test.speed),
        }
    }

    /// Why Halter can't work with it, or none when it can.
    pub(crate) fn cannot(&self) -> Option<WhyNot> {
        if self
            .test
            .is_some_and(|test| test.tool_calls == ToolCalls::Fail)
        {
            return Some(WhyNot::Lacks(CannotUse::NoToolCalling));
        }
        self.on_this_machine.as_ref()?.cannot
    }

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
    fn variable(&self) -> Option<&'static str> {
        match self {
            KeyPlace::Variable(name) | KeyPlace::Stored { variable: name, .. } => Some(name),
            KeyPlace::Accounts { variable, .. } => *variable,
            KeyPlace::NotNeeded => None,
        }
    }
}

/// Where the models come from that the user can choose from.
pub(crate) struct Sources<'a> {
    /// The profiles the session has gone by, the first one first and the one of now last, each
    /// with what Halter filled in it. None before the first session.
    pub(crate) session: &'a [(&'a Profile, Option<&'a ProfileDefaults>)],
    /// The profile of new sessions, when it can be read.
    pub(crate) of_new_sessions: Option<&'a Profile>,
    /// The models of earlier sessions, the last one first.
    pub(crate) used: &'a [UsedModel],
    /// The providers with a key.
    pub(crate) providers: &'a [WithKey],
    /// The servers that answered on this machine.
    pub(crate) servers: &'a [LocalServer],
    /// The servers that the user agreed to send conversations to.
    pub(crate) agreed: &'a [AddedServer],
    /// The models that Halter can run itself.
    pub(crate) local: &'a [LocalModel],
    /// What a screen calls this machine.
    pub(crate) machine: &'static str,
    /// What a catalog says of the model of a profile, whether or not a key for it was found.
    pub(crate) listed: &'a dyn Fn(&Profile) -> Option<ListedModel>,
}

/// What a session can change to, with the prices of `today` (`YYYY-MM-DD`).
///
/// A model of an earlier session is offered only where one of these providers and servers has it,
/// so that no address in the file they come from is ever sent a key or a conversation.
pub(crate) fn model_choices(sources: &Sources, today: &str) -> ModelChoices {
    let starts = new_profile();
    let first = sources
        .session
        .first()
        .map_or(&starts, |(profile, _)| *profile);
    let effort = sources.session.last().and_then(|(now, _)| now.model.effort);
    let used = sources.used;
    let hosted = sources
        .providers
        .iter()
        .map(|with_key| provider_choice(with_key, first, effort, today));
    let here = sources
        .servers
        .iter()
        .map(|server| provider_on_this_machine(server, sources.agreed, first, sources.machine));
    let providers: Vec<ProviderChoice> = hosted.chain(here).collect();
    let local = sources.local.iter();
    let local: Vec<ModelChoice> = local
        .filter_map(|model| local_choice(model, first, sources.machine))
        .collect();
    let mut lately: Vec<ModelChoice> = Vec::new();
    let own = sources.of_new_sessions.map(|profile| (profile, None));
    for (profile, filled) in sources.session.iter().rev().copied().chain(own) {
        if lately
            .iter()
            .all(|choice| !is_one_model(&choice.profile.model, &profile.model))
        {
            let last_used = used.iter().find(|used| is_used(used, &profile.model));
            let mut here = providers
                .iter()
                .filter(|provider| provider.key == KeyPlace::NotNeeded)
                .flat_map(|provider| &provider.models)
                .chain(&local);
            let here = here.find(|choice| is_one_model(&choice.profile.model, &profile.model));
            lately.push(ModelChoice {
                last_used: last_used.map(|used| LastUsed::At(used.last_used)),
                ..of_a_profile(profile, filled, (sources.listed)(profile), here)
            });
        }
    }
    if let (Some(first), Some(_)) = (lately.first_mut(), sources.session.last()) {
        first.last_used = Some(LastUsed::Now);
    }
    for used in used {
        if lately
            .iter()
            .any(|choice| is_used(used, &choice.profile.model))
        {
            continue;
        }
        let models = providers.iter().flat_map(ProviderChoice::usable);
        let mut models = models.chain(&local);
        if let Some(found) = models.find(|choice| is_used(used, &choice.profile.model)) {
            let mut choice = found.clone();
            choice.last_used = Some(LastUsed::At(used.last_used));
            if known_effort(used.effort, &choice.efforts).is_some() {
                choice.profile.model.effort = used.effort;
            }
            lately.push(choice);
        }
    }
    for choice in local {
        let mut listed = lately.iter();
        if !listed.any(|it| is_one_model(&it.profile.model, &choice.profile.model)) {
            lately.push(choice);
        }
    }
    ModelChoices {
        used: lately,
        providers,
        of_new_sessions: OfNewSessions::default(),
        keys_to_add: KeysToAdd::default(),
        accounts: Vec::new(),
        key_variables: Vec::new(),
        may_manage_keys: false,
        downloads: None,
        only_local: OnlyLocal::default(),
    }
}

/// What a profile that Halter makes says beside its model, which every choice brings along.
pub(crate) fn new_profile() -> Profile {
    let text = "schema_version = 1\n[model]\nprovider = \"openai-responses\"\nid = \"none\"";
    Profile::from_toml(text).expect("this text is a whole profile")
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
        inherits_key: true,
        profile: Profile {
            model: ModelSettings {
                max_turns: first.model.max_turns,
                ..settings_of(&model, provider, key, effort)
            },
            price_usd_per_million_tokens: None,
            // Only a model with a known window can have old output cleared.
            context: first.context.filter(|_| model.window_tokens.is_some()),
            compaction: first.compaction,
            guards: first.guards,
            schema_version: first.schema_version,
        },
        runs_on: provider.name.to_owned(),
        prices: model.prices,
        window_tokens: model.window_tokens,
        efforts: model.efforts,
        last_used: None,
        on_this_machine: None,
        test: None,
    });
    ProviderChoice {
        name: provider.name.to_owned(),
        key: key.clone(),
        models: models.collect(),
    }
}

/// The choice of `model`, which Halter runs itself, for a session that began with the profile
/// `first`. None when it has no file.
fn local_choice(model: &LocalModel, first: &Profile, machine: &'static str) -> Option<ModelChoice> {
    let settings = ModelSettings {
        provider: Provider::Local,
        id: model.id.clone(),
        base_url: None,
        api_key_env: None,
        key: None,
        effort: None,
        max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
        window_tokens: Some(model.window_tokens),
        max_turns: first.model.max_turns,
        reads_pictures: None,
        file_sha256: Some(model.file_sha256()?.to_owned()),
    };
    let mut profile = Profile {
        model: settings,
        price_usd_per_million_tokens: None,
        context: first.context,
        compaction: first.compaction,
        guards: first.guards,
        schema_version: first.schema_version,
    };
    fill_local(&mut profile);
    Some(ModelChoice {
        inherits_key: false,
        prices: profile.price_usd_per_million_tokens.take(),
        profile,
        runs_on: machine.to_owned(),
        window_tokens: Some(model.window_tokens),
        efforts: Vec::new(),
        last_used: None,
        on_this_machine: None,
        test: model.test,
    })
}

/// The settings for `model` of `provider`, with `effort` when it has that level.
fn settings_of(
    model: &ListedModel,
    provider: &KnownProvider,
    key: &KeyPlace,
    effort: Option<Effort>,
) -> ModelSettings {
    let base_url = match provider.format {
        Provider::Anthropic | Provider::OpenaiResponses | Provider::Local => None,
        Provider::OpenaiCompatible => Some(provider.base_url.to_owned()),
    };
    let own_default = match provider.format {
        // What Anthropic itself takes when a request names none.
        Provider::Anthropic => known_effort(Some(Effort::High), &model.efforts)
            .or_else(|| model.efforts.last().copied()),
        Provider::OpenaiResponses | Provider::OpenaiCompatible | Provider::Local => None,
    };
    let most_output = model
        .most_output_tokens
        .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS);
    ModelSettings {
        provider: provider.format,
        id: model.id.clone(),
        base_url,
        api_key_env: key.variable().map(str::to_owned),
        key: None,
        effort: known_effort(effort, &model.efforts).or(own_default),
        max_output_tokens: most_output.min(DEFAULT_MAX_OUTPUT_TOKENS),
        window_tokens: None,
        max_turns: None,
        reads_pictures: None,
        file_sha256: None,
    }
}

/// The model of `profile`, without what Halter `filled` in it, since a catalog may know better by
/// now. What is not known otherwise comes from its entry in a list, or from the server on this
/// machine that has it `here`.
fn of_a_profile(
    profile: &Profile,
    filled: Option<&ProfileDefaults>,
    listed: Option<ListedModel>,
    here: Option<&ModelChoice>,
) -> ModelChoice {
    let mut written = as_written(profile, filled);
    // The server may give the model another window than it had when the profile was made.
    let window_here = here.and_then(|here| here.window_tokens);
    written.model.window_tokens = window_here.or(written.model.window_tokens);
    ModelChoice {
        inherits_key: false,
        prices: (written.price_usd_per_million_tokens.clone())
            .or_else(|| listed.as_ref()?.prices.clone())
            .or_else(|| profile.price_usd_per_million_tokens.clone())
            .or_else(|| here?.prices.clone()),
        profile: written,
        runs_on: here.map_or_else(|| server_name(&profile.model), |here| here.runs_on.clone()),
        window_tokens: window_here
            .or(profile.model.window_tokens)
            .or(listed.as_ref().and_then(|it| it.window_tokens)),
        efforts: listed.map_or_else(Vec::new, |it| it.efforts),
        last_used: None,
        on_this_machine: here
            .and_then(|here| here.on_this_machine.clone())
            .map(|facts| OnThisMachine {
                // The user named it in a profile or agreed to it before, which is their yes.
                asks: match facts.asks {
                    Asks::Once(_) | Asks::No => Asks::No,
                    Asks::EachTime => Asks::EachTime,
                },
                ..facts
            }),
        test: here.and_then(|here| here.test),
    }
}

/// `wanted` when it is one of `efforts`, or none, which leaves it to the provider.
fn known_effort(wanted: Option<Effort>, efforts: &[Effort]) -> Option<Effort> {
    wanted.filter(|effort| efforts.contains(effort))
}

/// The provider's name for the server that `model` is reached at, or else the server's address.
pub(crate) fn server_name(model: &ModelSettings) -> String {
    let own = match model.provider {
        Provider::Anthropic => "Anthropic",
        Provider::OpenaiResponses | Provider::OpenaiCompatible => "OpenAI",
        Provider::Local => MACHINE,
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
        && one.file_sha256 == other.file_sha256
        && is_one_server(
            (one.provider, one.base_url.as_deref()),
            (other.provider, other.base_url.as_deref()),
        )
}

/// Whether `used` is a use of `model`.
fn is_used(used: &UsedModel, model: &ModelSettings) -> bool {
    used.id == model.id
        && used.file_sha256 == model.file_sha256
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
        (None, None) => one == other || (one.0 == other.0 && is_one_address(one.1, other.1)),
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// Whether both addresses lead to one server on this machine or elsewhere.
fn is_one_address(one: Option<&str>, other: Option<&str>) -> bool {
    let read = |url: Option<&str>| ServerUrl::parse(url?).ok();
    read(one)
        .zip(read(other))
        .is_some_and(|(one, other)| one.is_same_server(&other))
}

/// The name of the provider at `base_url`, or none for a server Halter doesn't know.
fn address_provider(format: Provider, base_url: Option<&str>) -> Option<&'static str> {
    match (base_url, format) {
        (Some(url), _) => KnownProvider::at(url).map(|provider| provider.name),
        (None, Provider::Anthropic) => Some("Anthropic"),
        (None, Provider::OpenaiResponses) => Some("OpenAI"),
        (None, Provider::OpenaiCompatible | Provider::Local) => None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_models::{KNOWN_PROVIDERS, LocalModel, LocalServerKind};
    use serde_json::{Value, json};

    use halter_models::CannotUse;

    use halter_core::model_list::{LocalFile, LocalModel as RunByHalter};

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
    pub(crate) fn providers() -> [WithKey; 2] {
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
            with_key(
                "DeepSeek",
                KeyPlace::Stored {
                    variable: "DEEPSEEK_API_KEY",
                    accounts: Vec::new(),
                },
                deepseek,
            ),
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
        let text =
            format!("schema_version = 1\n[model]\n{model}\n{context}\n[compaction]\non = false\n");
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
            file_sha256: None,
            effort: Some(Effort::Max),
            last_used: at(last_used),
        }
    }

    /// Ollama with five models that differ in what Halter can do with them, and a program that
    /// can't be told.
    pub(crate) fn servers() -> [LocalServer; 2] {
        let model = |id: &str, gigabytes: Option<u64>, window, calls_tools, leaves| LocalModel {
            id: id.to_owned(),
            size_bytes: gigabytes.map(|size| size * 100_000_000),
            window_tokens: window,
            calls_tools,
            leaves_this_machine: leaves,
        };
        let here = Some(false);
        let ollama = vec![
            model(
                "example-coder:35b",
                Some(361),
                Some(65_536),
                Some(true),
                here,
            ),
            model("example-cloud:397b", None, None, Some(true), Some(true)),
            model("example-old:8b", Some(47), Some(8_192), Some(false), here),
            model(
                "example-small:35b",
                Some(190),
                Some(4_096),
                Some(true),
                here,
            ),
            model("example-idle:9b", Some(66), None, Some(true), here),
        ];
        [
            LocalServer {
                kind: Some(LocalServerKind::Ollama),
                port: 11434,
                base_url: "http://127.0.0.1:11434/v1".to_owned(),
                models: ollama,
            },
            LocalServer {
                kind: None,
                port: 8000,
                base_url: "http://127.0.0.1:8000/v1".to_owned(),
                models: vec![model("example-unknown", None, None, None, None)],
            },
        ]
    }

    /// Those of `made_up_choices` with every provider but Anthropic to add a key for. Halter
    /// stores one for DeepSeek.
    pub(crate) fn made_up_choices_with_keys_to_add() -> ModelChoices {
        let providers = KNOWN_PROVIDERS.iter().skip(1);
        let providers = providers.map(|provider| KeyToAdd {
            provider,
            is_stored: provider.name == "DeepSeek",
        });
        ModelChoices {
            keys_to_add: KeysToAdd {
                providers: providers.collect(),
                place: "the macOS Keychain",
            },
            ..made_up_choices()
        }
    }

    /// The choices of a session that began on a local model and is on `deepseek-flash` now.
    pub(crate) fn made_up_choices() -> ModelChoices {
        choices_with(&[], &[])
    }

    /// The same choices, with two servers on this machine that the user has not agreed to.
    pub(crate) fn made_up_choices_with_servers() -> ModelChoices {
        choices_with(&servers(), &[])
    }

    fn choices_with(servers: &[LocalServer], agreed: &[AddedServer]) -> ModelChoices {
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
                "example-coder:35b",
                Provider::OpenaiCompatible,
                Some("http://localhost:11434/v1"),
                "2026-12-19T12:00:00Z",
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
            servers,
            agreed,
            local: &[],
            machine: "this Mac",
            listed: &on_the_lists,
        };
        ModelChoices {
            of_new_sessions: OfNewSessions::Saved(Some(now.model.clone())),
            ..model_choices(&sources, TODAY)
        }
    }

    #[test]
    fn before_the_first_session_every_model_makes_a_whole_profile() {
        let sources = Sources {
            session: &[],
            of_new_sessions: None,
            used: &[],
            providers: &providers(),
            servers: &servers(),
            agreed: &[],
            local: &[],
            machine: "this Mac",
            listed: &on_the_lists,
        };
        let choices = model_choices(&sources, TODAY);
        assert_eq!(choices.used, []);
        assert_eq!(choices.providers.len(), 4);
        for choice in choices.all() {
            let model = &choice.profile.model;
            assert_eq!(
                choice.profile.check().map_err(|why| why.to_string()),
                Ok(())
            );
            assert_eq!(
                (model.max_turns, choice.last_used),
                (None, None),
                "{}",
                model.id
            );
        }
        // The last model used stays on top, without being the one in use.
        let used = [used(
            "deepseek-flash",
            Provider::OpenaiCompatible,
            Some("https://api.deepseek.com"),
            "2026-12-19T10:00:00Z",
        )];
        let choices = model_choices(
            &Sources {
                used: &used,
                ..sources
            },
            TODAY,
        );
        assert_eq!(
            choices.used[0].last_used,
            Some(LastUsed::At(used[0].last_used))
        );
    }

    /// A model that Halter runs itself, with a file whose checksum repeats `digit`.
    fn run_by_halter(id: &str, digit: &str) -> RunByHalter {
        RunByHalter {
            id: id.to_owned(),
            files: vec![LocalFile {
                path: format!("/models/{digit}.gguf").into(),
                bytes: 1,
                sha256: digit.repeat(64),
                changed: at("2026-12-20T10:00:00Z"),
            }],
            window_tokens: 65_536,
            template: None,
            test: None,
        }
    }

    #[test]
    fn a_model_that_halter_runs_is_listed_once_with_the_window_it_has_now() {
        let local = [
            run_by_halter("example-8b", "a"),
            run_by_halter("example-8b", "b"),
            run_by_halter("example-30b", "c"),
        ];
        let text = format!(
            "provider = \"local\"\nid = \"example-8b\"\nfile_sha256 = \"{}\"\n\
             window_tokens = 131072\nmax_turns = 9",
            "b".repeat(64)
        );
        let now = profile(&text);
        let mut before = used("example-30b", Provider::Local, None, "2026-12-19T10:00:00Z");
        before.file_sha256 = Some("c".repeat(64));
        let sources = Sources {
            session: &[(&now, None)],
            of_new_sessions: None,
            used: &[before],
            providers: &[],
            servers: &[],
            agreed: &[],
            local: &local,
            machine: "this Mac",
            listed: &on_the_lists,
        };
        let choices = model_choices(&sources, TODAY);
        let facts = choices.used.iter().map(|choice| {
            let file = choice.profile.model.file_sha256.as_deref().unwrap();
            (&file[..1], choice.last_used)
        });
        assert_eq!(
            facts.collect::<Vec<_>>(),
            [
                ("b", Some(LastUsed::Now)),
                ("c", Some(LastUsed::At(at("2026-12-19T10:00:00Z")))),
                ("a", None),
            ]
        );
        for choice in choices.all() {
            assert_eq!(choice.window_tokens, Some(65_536));
            assert_eq!(choice.profile.model.window_tokens, Some(65_536));
            assert_eq!(choice.profile.model.max_turns, Some(9));
            assert_eq!(choice.runs_on, "this Mac");
            assert_eq!(choice.prices.as_ref().unwrap().output, 0.0);
            let checked = choice.profile.check().map_err(|why| why.to_string());
            assert_eq!(checked, Ok(()));
        }
    }

    #[test]
    fn a_yes_that_can_not_be_saved_is_asked_for_each_time() {
        let choices = made_up_choices_with_servers();
        let asked_once = |choices: &ModelChoices| {
            let models = choices.providers.iter().flat_map(|it| &it.models);
            let here = models.filter_map(|model| model.on_this_machine.as_ref());
            here.filter(|here| matches!(here.asks, Asks::Once(_)))
                .count()
        };
        assert_ne!(asked_once(&choices), 0);
        let choices = choices.with_nothing_saved("--profile");
        assert_eq!(asked_once(&choices), 0);
        assert_eq!(
            choices.of_new_sessions,
            OfNewSessions::FromFlag("--profile")
        );
        let ollama = choices.providers[2].models[0].on_this_machine.as_ref();
        assert_eq!(ollama.unwrap().asks, Asks::EachTime);
    }

    fn ids_of<'a>(models: &[&'a ModelChoice]) -> Vec<&'a str> {
        let ids = models.iter().map(|choice| choice.profile.model.id.as_str());
        ids.collect()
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
        assert_eq!(choices.used[0].prices.as_ref().unwrap().input, 0.25);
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
        assert!(!claude.compaction.unwrap().on);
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
                servers: &[],
                agreed: &[],
                local: &[],
                machine: "this Mac",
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
            long_prompts: Vec::new(),
        });
        let filled = |names: &[&str]| ProfileDefaults {
            catalog: "made up".to_owned(),
            catalog_date: TODAY.to_owned(),
            filled: names.iter().map(|&name| name.to_owned()).collect(),
            download_failed: None,
        };
        let picked = |defaults: Option<&ProfileDefaults>,
                      listed: &dyn Fn(&Profile) -> Option<ListedModel>| {
            let sources = Sources {
                session: &[(&first, defaults)],
                of_new_sessions: None,
                used: &[],
                providers: &[],
                servers: &[],
                agreed: &[],
                local: &[],
                machine: "this Mac",
                listed,
            };
            model_choices(&sources, TODAY).used.remove(0)
        };
        let all = filled(&[
            "price_usd_per_million_tokens",
            "model.window_tokens",
            "model.reads_pictures",
        ]);

        let choice = picked(Some(&all), &on_the_lists);

        assert_eq!(choice.profile.price_usd_per_million_tokens, None);
        assert_eq!(choice.profile.model.window_tokens, None);
        assert_eq!(choice.profile.model.reads_pictures, None);
        // The page says what the list has now, and else what is known.
        assert_eq!(choice.prices.unwrap().input, 0.25);
        let unlisted = picked(Some(&all), &|_| None);
        assert_eq!(unlisted.prices.unwrap().input, 9.0);
        // What the user wrote stays.
        let own = picked(None, &on_the_lists);
        assert_eq!(own.prices.unwrap().input, 9.0);
        assert_eq!(own.profile, first);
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
                servers: &[],
                agreed: &[],
                local: &[],
                machine: "this Mac",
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
        // On a server Halter doesn't know, the format says which part of it answers.
        let here = |format: &str| profile(&LOCAL.replace("openai-compatible", format));
        let on = here("openai-compatible").model;
        assert!(!is_one_model(&on, &here("openai-responses").model));
        // Two files can go by one name.
        let of_file = |digit: &str| ModelSettings {
            provider: Provider::Local,
            base_url: None,
            file_sha256: Some(digit.repeat(64)),
            ..on.clone()
        };
        assert!(is_one_model(&of_file("a"), &of_file("a")));
        assert!(!is_one_model(&of_file("a"), &of_file("b")));
        assert_eq!(server_name(&of_file("a")), MACHINE);
    }

    #[test]
    fn the_levels_of_a_used_model_are_known_without_a_key_of_its_provider() {
        let now = profile(FLASH);
        let sources = Sources {
            session: &[(&now, None)],
            of_new_sessions: None,
            used: &[],
            providers: &[],
            servers: &[],
            agreed: &[],
            local: &[],
            machine: "this Mac",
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
                servers: &[],
                agreed: &[],
                local: &[],
                machine: "this Mac",
                listed: &on_the_lists,
            };
            model_choices(&sources, TODAY).used.remove(1).last_used
        };
        assert_eq!(of("example-local", url), Some(LastUsed::At(at(time))));
        assert_eq!(of("example-other", url), None);
        assert_eq!(of("example-local", Some("http://localhost:9090/v1")), None);
    }

    #[test]
    fn models_on_this_machine_come_after_the_hosted_ones_and_say_what_rules_them_out() {
        let choices = made_up_choices_with_servers();
        let names: Vec<_> = choices
            .providers
            .iter()
            .map(|it| it.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "Anthropic",
                "DeepSeek",
                "Ollama on this Mac",
                "port 8000 on this Mac"
            ]
        );
        let cannot: Vec<_> = choices.providers[2]
            .models
            .iter()
            .map(ModelChoice::cannot)
            .collect();
        let small = CannotUse::SmallWindow { tokens: 4_096 };
        assert_eq!(
            cannot,
            [
                None,
                None,
                Some(WhyNot::Lacks(CannotUse::NoToolCalling)),
                Some(WhyNot::Lacks(small)),
                Some(WhyNot::NotLoaded),
            ]
        );
        let all = choices.all();
        assert!(all.iter().all(|choice| choice.cannot().is_none()));
        // One that was used before is offered again.
        assert_eq!(ids(&choices.used)[3], "example-coder:35b");
    }

    #[test]
    fn a_model_on_this_machine_is_free_only_when_it_surely_runs_here() {
        let choices = made_up_choices_with_servers();
        let free = |at: usize, index: usize| {
            let prices = &choices.providers[at].models[index].prices;
            prices.as_ref().map(|prices| prices.input)
        };
        assert_eq!(free(2, 0), Some(0.0));
        assert_eq!(free(2, 1), None);
        assert_eq!(free(3, 0), None);
        let coder = &choices.providers[2].models[0].profile;
        assert_eq!(coder.model.window_tokens, Some(65_536));
        assert_eq!(coder.context.unwrap().clear_at_tokens, 90_000);
        assert!(!coder.compaction.unwrap().on);
        assert_eq!(coder.model.max_turns, Some(30));
        assert_eq!(choices.providers[3].models[0].profile.context, None);
    }

    #[test]
    fn a_server_is_asked_about_until_the_user_agreed_and_a_model_that_leaves_every_time() {
        let asks = |choices: &ModelChoices, index: usize| {
            let facts = choices.providers[2].models[index].on_this_machine.clone();
            facts.unwrap().asks
        };
        let Asks::Once(agreed) = asks(&made_up_choices_with_servers(), 0) else {
            panic!("the user has not agreed to it");
        };
        assert_eq!(agreed.base_url.as_str(), "http://127.0.0.1:11434/v1");
        let by_another_name = AddedServer {
            base_url: ServerUrl::parse("http://localhost:11434/v1").unwrap(),
            api_key_env: Some("MADE_UP_KEY".to_owned()),
            ..agreed.clone()
        };

        let choices = choices_with(&servers(), &[by_another_name]);
        // Another program can answer under that name.
        assert_eq!(asks(&choices, 0), Asks::Once(agreed.clone()));
        let key = &choices.providers[2].models[0].profile.model.api_key_env;
        assert_eq!(*key, None);

        let choices = choices_with(&servers(), &[agreed]);
        assert_eq!(asks(&choices, 0), Asks::No);
        assert_eq!(asks(&choices, 1), Asks::EachTime);
        let other = choices.providers[3].models[0].on_this_machine.as_ref();
        assert!(
            matches!(other.unwrap().asks, Asks::Once(_)),
            "it is another server"
        );
    }

    #[test]
    fn a_model_the_session_used_on_this_machine_goes_by_what_its_server_says_now() {
        let on_ollama = |id: &str| {
            let model = LOCAL.replace("8080", "11434").replace("example-local", id);
            profile(&model)
        };
        let [cloud, small] = ["example-cloud:397b", "example-small:35b"].map(on_ollama);
        let now = profile(FLASH);
        let sources = Sources {
            session: &[(&cloud, None), (&small, None), (&now, None)],
            of_new_sessions: None,
            used: &[],
            providers: &[],
            servers: &servers(),
            agreed: &[],
            local: &[],
            machine: "this Mac",
            listed: &on_the_lists,
        };
        let choices = model_choices(&sources, TODAY);
        let [_, small, cloud] = &choices.used[..] else {
            panic!("three models were used");
        };
        assert_eq!(small.window_tokens, Some(4_096));
        assert_eq!(small.profile.model.window_tokens, Some(4_096));
        let is_small = Some(WhyNot::Lacks(CannotUse::SmallWindow { tokens: 4_096 }));
        assert_eq!(small.cannot(), is_small);
        let asks = &cloud.on_this_machine.as_ref().unwrap().asks;
        assert_eq!(*asks, Asks::EachTime);
        assert!(!ids_of(&choices.all()).contains(&"example-small:35b"));
    }

    #[test]
    fn a_profile_on_a_server_of_this_machine_takes_its_name_and_window_from_it() {
        let now = LOCAL
            .replace("8080", "11434")
            .replace("example-local", "example-coder:35b");
        let now = profile(&now.replace("\nwindow_tokens = 100000", ""));
        let sources = Sources {
            session: &[(&now, None)],
            of_new_sessions: None,
            used: &[],
            providers: &[],
            servers: &servers(),
            agreed: &[],
            local: &[],
            machine: "this Mac",
            listed: &on_the_lists,
        };
        let choice = model_choices(&sources, TODAY).used.remove(0);
        assert_eq!(choice.runs_on, "Ollama on this Mac");
        assert_eq!(choice.window_tokens, Some(65_536));
        assert_eq!(choice.prices.unwrap().input, 0.0);
        assert_eq!(choice.profile.model.window_tokens, Some(65_536));
        assert_eq!(choice.on_this_machine.unwrap().asks, Asks::No);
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
