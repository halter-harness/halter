//! Finds the models that the open session can change to, from what is on this machine.

use std::sync::OnceLock;
use std::time::Duration;

use halter_core::changed_profile::profiles_so_far;
use halter_core::event::Line;
use halter_core::key_address::KeyAddress;
use halter_core::key_store::KeyOwner;
use halter_core::model_list::{AddedServer, ModelList};
use halter_core::policy::OnlyLocal;
use halter_core::profile::{ModelSettings, Profile};
use halter_core::sandbox_setting::SandboxSetting;
use halter_models::{KNOWN_PROVIDERS, KnownProvider, Machine, USUAL_PORTS, local_servers};
use jiff::Timestamp;
use tokio::runtime::Handle;

use crate::halter_home::{ProfilePlace, halter_home};
use crate::key_test::{KeyToAdd, owner_of};
use crate::local_run::{ready_here, runs_models};
use crate::model_catalog::listed_model;
use crate::model_choices::{
    KeyPlace, KeysToAdd, ModelChoices, OfNewSessions, Sources, WithKey, model_choices,
};
use crate::open_models::DownloadsHere;
use crate::price_list;
use crate::run::utc_day;
use crate::stored_keys::{address, stored_keys};

/// How long the servers on this machine get to answer.
const WAIT: Duration = Duration::from_millis(300);

/// What the session of `lines` can change to, and a sentence on what could not be read, if
/// anything. `setting` is its sandbox, and `profile` is where new sessions have theirs from.
///
/// It looks at the key variables of the providers Halter knows, its stored keys, the price lists
/// it kept, and the usual ports of model servers and those the user added. Nothing leaves this
/// machine. It takes about `WAIT` at most and waits on `runtime`, so it can't be called from there.
pub(crate) fn models_here(
    runtime: &Handle,
    lines: &[Line],
    setting: SandboxSetting,
    profile: Option<&ProfilePlace>,
    only_local: OnlyLocal,
    now: Timestamp,
) -> (ModelChoices, Option<String>) {
    let mut problem = None;
    let list = halter_home().map_or_else(Err, |home| {
        ModelList::read(&home).map_err(|error| error.to_string())
    });
    let list = list.unwrap_or_else(|why| {
        problem = Some(format!("The models used before are missing: {why}."));
        ModelList::default()
    });
    let usual = usual_ports(std::env::var(PORTS_VARIABLE).ok()).unwrap_or_else(|why| {
        problem = Some(why);
        Vec::new()
    });
    let ports = ports_to_ask(usual, &list.servers);
    let servers = runtime
        .block_on(local_servers(&ports, WAIT))
        .unwrap_or_else(|why| {
            problem = Some(format!("Halter can't look for model servers: {why}."));
            Vec::new()
        });
    let stored = stored_keys(setting).map(|store| store.accounts());
    let may_manage_keys = matches!(&stored, Some(Ok(_)));
    let is_set = |name: &str| std::env::var(name).is_ok_and(|key| !key.is_empty());
    let mut keys_to_add = KeysToAdd {
        providers: Vec::new(),
        place: KEYS_PLACE,
    };
    let stored = match stored {
        None => Vec::new(),
        Some(Ok(stored)) => {
            let unnamed: Vec<_> = stored
                .iter()
                .filter(|(_, names)| names.iter().any(|name| name == "default"))
                .map(|(address, _)| KeyOwner::Address(address.clone()))
                .collect();
            keys_to_add.providers = providers_to_add(is_set, &unnamed);
            stored
        }
        Some(Err(why)) => {
            problem = Some(format!("The stored keys can't be used: {why}."));
            Vec::new()
        }
    };
    let providers: Vec<_> = configured_providers(&stored, is_set)
        .map(|(provider, key)| WithKey {
            key,
            list: price_list::at_hand_in_home(provider.catalog_id),
            provider,
        })
        .collect();
    // One that can't be read stops the next new session, which says what is wrong with it.
    let of_new_sessions = profile
        .and_then(|place| std::fs::read_to_string(place.path()).ok())
        .and_then(|text| Profile::from_toml(&text).ok());
    let local = ready_here(&list, setting);
    let session: Vec<_> = profiles_so_far(lines).collect();
    let today = utc_day(now);
    let sources = Sources {
        session: &session,
        of_new_sessions: of_new_sessions.as_ref(),
        used: &list.used,
        providers: &providers,
        servers: &servers,
        agreed: &list.servers,
        local: &local,
        machine: MACHINE,
        listed: &|profile| listed_model(profile, price_list::at_hand_in_home, &today),
    };
    let mut choices = model_choices(&sources, &today);
    choices.keys_to_add = keys_to_add;
    choices.may_manage_keys = may_manage_keys;
    choices.accounts = stored;
    let named = session.iter().rev().map(|(profile, _)| &profile.model);
    choices.key_variables = key_variables(
        named.chain(of_new_sessions.as_ref().map(|profile| &profile.model)),
        is_set,
    );
    choices.downloads = downloads_here(runtime, &list, setting);
    if let Some(flag) = profile.and_then(ProfilePlace::flag) {
        choices = choices.with_nothing_saved(flag);
    } else {
        let model = of_new_sessions.map(|profile| profile.model);
        choices.of_new_sessions = OfNewSessions::Saved(model);
    }
    (choices.kept_to(only_local), problem)
}

/// What there is to know before a model is downloaded, for a Halter whose models are in `list`. None
/// where Halter runs no models, or can't tell how much memory they would get.
fn downloads_here(
    runtime: &Handle,
    list: &ModelList,
    setting: SandboxSetting,
) -> Option<DownloadsHere> {
    if !runs_models(setting) {
        return None;
    }
    let machine = machine_here(runtime)?;
    Some(DownloadsHere::look(
        &halter_home().ok()?,
        list,
        machine,
        MACHINE,
    ))
}

/// This machine, or none when Halter runs no models here or that isn't known yet. A graphics card that
/// sleeps can take seconds to answer. It is waited for as long as for a server, and asked once.
fn machine_here(runtime: &Handle) -> Option<Machine> {
    static KNOWN: OnceLock<Option<Machine>> = OnceLock::new();
    if let Some(known) = KNOWN.get() {
        return *known;
    }
    // It ends by itself within seconds, or with the runtime. What comes late is there for the next
    // look.
    let asking = runtime.spawn(async {
        if let Ok(machine) = Machine::this_one().await {
            KNOWN.get_or_init(|| machine);
        }
    });
    let waited = runtime.block_on(async { tokio::time::timeout(WAIT, asking).await });
    waited.ok()?.ok()?;
    KNOWN.get().copied().flatten()
}

/// What a screen calls this machine.
pub(crate) const MACHINE: &str = if cfg!(target_os = "macos") {
    "this Mac"
} else {
    "this machine"
};

/// Where Halter stores a key, as a screen says it.
const KEYS_PLACE: &str = if cfg!(target_os = "macos") {
    "the macOS Keychain"
} else {
    "a file that only you can read"
};

/// Holds the ports to look for model servers on in place of the usual ones, with a comma between
/// two. Empty means none.
const PORTS_VARIABLE: &str = "HALTER_MODEL_PORTS";

/// The ports to look on when no server was added: those that the variable `set` names, else the
/// usual ones. Fails with a sentence for the user when it holds something else.
fn usual_ports(set: Option<String>) -> Result<Vec<u16>, String> {
    let Some(set) = set else {
        return Ok(USUAL_PORTS.to_vec());
    };
    let named = set
        .split(',')
        .map(str::trim)
        .filter(|port| !port.is_empty());
    let ports: Result<_, _> = named.map(str::parse).collect();
    ports.map_err(|_| {
        format!(
            "Halter didn't look for model servers: {PORTS_VARIABLE} has to hold port numbers with \
             a comma between two."
        )
    })
}

/// The `usual` ports, and those on this machine that the user added a server on.
fn ports_to_ask(usual: Vec<u16>, added: &[AddedServer]) -> Vec<u16> {
    let mut ports = usual;
    for port in added.iter().filter_map(|it| it.base_url.loopback_port()) {
        if !ports.contains(&port) {
            ports.push(port);
        }
    }
    ports
}

/// Where each provider's key is stored when it is.
#[cfg(test)]
fn owners() -> Vec<KeyOwner> {
    KNOWN_PROVIDERS.iter().filter_map(owner_of).collect()
}

/// Where `provider`'s key comes from: the first of its variables that `is_set`, or else the
/// store, when it is one of those `stored`.
fn key_place(
    provider: &KnownProvider,
    is_set: impl Fn(&str) -> bool,
    stored: &[KeyOwner],
) -> Option<KeyPlace> {
    let mut names = provider.key_names.iter().copied();
    if let Some(name) = names.clone().find(|name| is_set(name)) {
        return Some(KeyPlace::Variable(name));
    }
    let is_stored = owner_of(provider).is_some_and(|owner| stored.contains(&owner));
    let variable = names.next()?;
    if is_stored {
        Some(KeyPlace::Stored {
            variable,
            accounts: vec!["default".to_owned()],
        })
    } else {
        None
    }
}

/// The variables that have a key, as `is_set` tells, each with the address it is for: those that
/// `models` name, and the first of each known provider's own.
fn key_variables<'a>(
    models: impl Iterator<Item = &'a ModelSettings>,
    is_set: impl Fn(&str) -> bool,
) -> Vec<(KeyAddress, String)> {
    let named = models.filter_map(|model| Some((address(model)?, model.api_key_env.as_deref()?)));
    let of_providers = KNOWN_PROVIDERS.iter().filter_map(|provider| {
        let KeyOwner::Address(address) = owner_of(provider)? else {
            return None;
        };
        let mut own = provider.key_names.iter().copied();
        Some((address, own.find(|name| is_set(name))?))
    });
    let mut variables: Vec<(KeyAddress, String)> = Vec::new();
    for (address, name) in named.chain(of_providers) {
        let variable = (address, name.to_owned());
        if is_set(name) && !variables.contains(&variable) {
            variables.push(variable);
        }
    }
    variables
}

/// The catalog providers with a saved key or a credential from an older setup.
pub(crate) fn configured_providers(
    stored: &[(halter_core::key_address::KeyAddress, Vec<String>)],
    is_set: impl Fn(&str) -> bool,
) -> impl Iterator<Item = (&'static KnownProvider, KeyPlace)> {
    KNOWN_PROVIDERS.iter().filter_map(move |provider| {
        let KeyOwner::Address(address) = owner_of(provider)? else {
            return None;
        };
        let accounts = stored
            .iter()
            .find(|(at, _)| at == &address)
            .map_or(&[][..], |(_, accounts)| accounts.as_slice());
        Some((provider, account_place(provider, &is_set, accounts)?))
    })
}

fn account_place(
    provider: &KnownProvider,
    is_set: impl Fn(&str) -> bool,
    accounts: &[String],
) -> Option<KeyPlace> {
    let variable = provider.key_names.iter().copied().find(|name| is_set(name));
    if accounts.iter().any(|name| name != "default") || (!accounts.is_empty() && variable.is_some())
    {
        let KeyOwner::Address(address) = owner_of(provider)? else {
            return None;
        };
        return Some(KeyPlace::Accounts {
            address,
            variable,
            names: accounts.to_vec(),
        });
    }
    let owner = owner_of(provider).filter(|_| !accounts.is_empty());
    key_place(provider, is_set, owner.as_slice())
}

/// The providers whose key would come from the store: those with no variable that `is_set`.
fn providers_to_add(is_set: impl Fn(&str) -> bool, stored: &[KeyOwner]) -> Vec<KeyToAdd> {
    let providers = KNOWN_PROVIDERS.iter().filter_map(|provider| {
        let is_stored = match key_place(provider, &is_set, stored) {
            Some(KeyPlace::Variable(_)) => return None,
            Some(KeyPlace::Stored { .. }) => true,
            Some(KeyPlace::NotNeeded | KeyPlace::Accounts { .. }) | None => false,
        };
        Some(KeyToAdd {
            provider,
            is_stored,
        })
    });
    providers.collect()
}

#[cfg(test)]
mod tests {
    use halter_core::model::Provider;
    use halter_core::server_url::ServerUrl;

    use super::*;

    #[test]
    fn configured_providers_include_both_saved_and_unsaved_keys() {
        let KeyOwner::Address(at) = owner_of(&KNOWN_PROVIDERS[0]).unwrap() else {
            panic!("Anthropic has no catalog address");
        };
        let accounts = [(at, vec!["personal".to_owned(), "work".to_owned()])];
        let providers: Vec<_> = configured_providers(&accounts, |name| {
            matches!(
                name,
                "ANTHROPIC_API_KEY" | "OPENAI_API_KEY" | "DEEPSEEK_API_KEY"
            )
        })
        .collect();
        let names: Vec<_> = providers
            .iter()
            .map(|(provider, _)| provider.name)
            .collect();
        assert_eq!(names, ["Anthropic", "OpenAI", "DeepSeek"]);
        assert!(matches!(&providers[0].1, KeyPlace::Accounts { names, .. }
            if names == &["personal", "work"]));
        assert!(matches!(providers[1].1, KeyPlace::Variable(_)));
        assert!(matches!(providers[2].1, KeyPlace::Variable(_)));
    }

    #[test]
    fn the_variables_of_an_address_are_those_that_profiles_name_and_the_providers_own() {
        let model = |url: &str, variable: &str| {
            let text = format!(
                "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\nid = \"example\"\n\
                 base_url = \"{url}\"\n{variable}"
            );
            Profile::from_toml(&text).unwrap().model
        };
        let deepseek = KNOWN_PROVIDERS.iter().find(|it| it.name == "DeepSeek");
        let deepseek = deepseek.unwrap().base_url;
        let own = "https://models.example/v1";
        let models = [
            model(deepseek, "key = \"work\""),
            model(deepseek, "api_key_env = \"UNSET_KEY\""),
            model(deepseek, "api_key_env = \"NEWEST_KEY\""),
            model(deepseek, "api_key_env = \"OLDER_KEY\""),
            model(deepseek, "api_key_env = \"NEWEST_KEY\""),
            model(own, "api_key_env = \"OWN_KEY\""),
        ];
        let at = |url: &str| KeyAddress::of(url).unwrap();
        let variables = key_variables(models.iter(), |name| name != "UNSET_KEY");
        let of = |url: &str| -> Vec<&str> {
            let here = variables.iter().filter(|(address, _)| *address == at(url));
            here.map(|(_, name)| name.as_str()).collect()
        };
        assert_eq!(
            of(deepseek),
            ["NEWEST_KEY", "OLDER_KEY", "DEEPSEEK_API_KEY"]
        );
        assert_eq!(of(own), ["OWN_KEY"]);
        assert_eq!(of("https://api.anthropic.com"), ["ANTHROPIC_API_KEY"]);

        let one = key_variables(models[..1].iter(), |name| name == "DEEPSEEK_API_KEY");
        assert_eq!(one, [(at(deepseek), "DEEPSEEK_API_KEY".to_owned())]);
        assert_eq!(key_variables(models.iter(), |_| false), []);
    }

    #[test]
    fn an_added_server_on_this_machine_is_asked_too_and_one_elsewhere_is_not() {
        let added = |url: &str| AddedServer {
            base_url: ServerUrl::parse(url).unwrap(),
            name: "made up".to_owned(),
            provider: Provider::OpenaiCompatible,
            api_key_env: None,
        };
        let added = [
            added("http://localhost:9999/v1"),
            added("http://127.0.0.1:11434/v1"),
            added("https://models.example:7777/v1"),
        ];
        let usual = usual_ports(None).unwrap();
        assert_eq!(
            ports_to_ask(usual, &added),
            [11434, 1234, 8080, 8000, 12434, 9999]
        );
        assert_eq!(ports_to_ask(Vec::new(), &added), [9999, 11434]);
    }

    #[test]
    fn the_variable_names_other_ports_or_none() {
        let ports = |set: &str| usual_ports(Some(set.to_owned()));
        assert_eq!(ports(""), Ok(Vec::new()));
        assert_eq!(ports("8000, 11500"), Ok(vec![8000, 11500]));
        for wrong in ["localhost:8000", "70000"] {
            assert!(
                ports(wrong).unwrap_err().contains(PORTS_VARIABLE),
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_stored_key_is_looked_for_at_the_address_of_every_provider() {
        let owners = owners();
        assert_eq!(owners.len(), KNOWN_PROVIDERS.len());
        assert!(owners.contains(&owner_of(&KNOWN_PROVIDERS[0]).unwrap()));
    }

    #[test]
    fn a_key_can_be_added_where_no_variable_is_set() {
        let (first, second) = (&KNOWN_PROVIDERS[0], &KNOWN_PROVIDERS[1]);
        let stored = [owner_of(second).unwrap()];
        let to_add = providers_to_add(|name| name == first.key_names[0], &stored);
        assert_eq!(to_add.len(), KNOWN_PROVIDERS.len() - 1);
        assert_eq!((to_add[0].provider, to_add[0].is_stored), (second, true));
        assert!(to_add[1..].iter().all(|of| !of.is_stored));
    }

    #[test]
    fn a_variable_that_is_set_comes_before_a_stored_key() {
        let google = KNOWN_PROVIDERS
            .iter()
            .find(|provider| provider.key_names.len() > 1)
            .unwrap();
        let (first, second) = (google.key_names[0], google.key_names[1]);
        let stored = [owner_of(google).unwrap()];

        let place = |set: &str, stored: &[KeyOwner]| key_place(google, |name| name == set, stored);

        assert_eq!(place(second, &stored), Some(KeyPlace::Variable(second)));
        assert_eq!(
            place("OTHER", &stored),
            Some(KeyPlace::Stored {
                variable: first,
                accounts: vec!["default".to_owned()]
            })
        );
        assert_eq!(place("OTHER", &[]), None);
        let another = owner_of(&KNOWN_PROVIDERS[0]).unwrap();
        assert_eq!(place("OTHER", &[another]), None);
    }
}
