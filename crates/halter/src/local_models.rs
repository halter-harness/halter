//! The models of the servers that run on this machine, as the user can choose them.

use halter_core::model::Provider;
use halter_core::model_list::AddedServer;
use halter_core::profile::{DEFAULT_MAX_OUTPUT_TOKENS, ModelSettings, Prices, Profile};
use halter_core::server_url::ServerUrl;
use halter_models::{CannotUse, LocalModel, LocalServer, LocalServerKind};

use crate::model_choices::{KeyPlace, ModelChoice, ProviderChoice};

/// What a model on this machine has that one of a hosted provider doesn't.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OnThisMachine {
    /// Its size on disk, if the server says.
    pub(crate) size_bytes: Option<u64>,
    /// Whether the server passes the conversation on to another machine, or none when that can't
    /// be told.
    pub(crate) leaves: Option<bool>,
    /// Why Halter can't work with it, or none when it can.
    pub(crate) cannot: Option<WhyNot>,
    /// The program that serves it, or none when it can't be told.
    pub(crate) program: Option<&'static str>,
    /// The port the program answers on.
    pub(crate) port: u16,
    /// What the user has to agree to before a conversation goes there.
    pub(crate) asks: Asks,
}

/// Whether the user is asked before a model on this machine is used.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Asks {
    /// They agreed to its server.
    No,
    /// They are asked, and a yes to this server is remembered.
    Once(AddedServer),
    /// They are asked each time, since the conversation leaves the machine. Nothing is remembered.
    EachTime,
}

/// Why a model on this machine can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhyNot {
    /// What the server says of it rules it out.
    Lacks(CannotUse),
    /// Its window is known only once it is loaded, and it may be too small. A server drops the
    /// start of a conversation that is too long for it without an error.
    NotLoaded,
    /// The user is asked about it each time, and there is no session yet that it could be for.
    AskedEachTime,
    /// The user is asked about it each time, and the advisor is asked with no question.
    NoAdvisor,
    /// Its server sends the conversation on, and only models on this machine are allowed.
    OnlyLocal,
}

/// What a list calls the program that serves models.
pub(crate) fn program_name(kind: LocalServerKind) -> &'static str {
    match kind {
        LocalServerKind::Ollama => "Ollama",
        LocalServerKind::LmStudio => "LM Studio",
        LocalServerKind::LlamaCpp => "llama.cpp",
        LocalServerKind::Vllm => "vLLM",
        LocalServerKind::Docker => "Docker",
    }
}

/// The models of `server` for a session that began with the profile `first`. The user has said yes
/// to those `agreed`, and `machine` is what a screen calls this machine.
pub(crate) fn provider_on_this_machine(
    server: &LocalServer,
    agreed: &[AddedServer],
    first: &Profile,
    machine: &str,
) -> ProviderChoice {
    let program = server.kind.map(program_name);
    let name = match program {
        Some(program) => format!("{program} on {machine}"),
        None => format!("port {} on {machine}", server.port),
    };
    let address = ServerUrl::parse(&server.base_url).ok();
    let known = address.as_ref().and_then(|address| {
        let mut agreed = agreed.iter();
        agreed.find(|known| known.base_url == *address)
    });
    let models = server.models.iter().map(|model| {
        let window_tokens = model.window_tokens;
        // A program that can't be told, or one that asks another machine, may cost something.
        let is_free = model.leaves_this_machine == Some(false);
        let prices = is_free.then_some(Prices {
            input: 0.0,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        });
        let asks = match (&address, known) {
            _ if model.leaves_this_machine == Some(true) => Asks::EachTime,
            (_, Some(_)) => Asks::No,
            (None, None) => Asks::EachTime,
            (Some(address), None) => Asks::Once(AddedServer {
                base_url: address.clone(),
                name: name.clone(),
                provider: Provider::OpenaiCompatible,
                api_key_env: None,
            }),
        };
        ModelChoice {
            inherits_key: false,
            profile: Profile {
                model: ModelSettings {
                    provider: Provider::OpenaiCompatible,
                    id: model.id.clone(),
                    base_url: Some(server.base_url.clone()),
                    api_key_env: known.and_then(|known| known.api_key_env.clone()),
                    key: None,
                    effort: None,
                    max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
                    window_tokens,
                    max_turns: first.model.max_turns,
                    reads_pictures: None,
                    file_sha256: None,
                },
                price_usd_per_million_tokens: prices.clone(),
                // Only a model with a known window can have old output cleared.
                context: first.context.filter(|_| window_tokens.is_some()),
                compaction: first.compaction,
                guards: first.guards,
                schema_version: first.schema_version,
            },
            runs_on: name.clone(),
            prices,
            window_tokens,
            efforts: Vec::new(),
            last_used: None,
            test: None,
            on_this_machine: Some(OnThisMachine {
                size_bytes: model.size_bytes,
                leaves: model.leaves_this_machine,
                cannot: why_not(server.kind, model),
                program,
                port: server.port,
                asks,
            }),
        }
    });
    ProviderChoice {
        models: models.collect(),
        name,
        key: KeyPlace::NotNeeded,
    }
}

/// Why Halter can't work with `model` of a server of this `kind`, or none when it can.
fn why_not(kind: Option<LocalServerKind>, model: &LocalModel) -> Option<WhyNot> {
    let loads_on_demand = matches!(
        kind,
        Some(LocalServerKind::Ollama | LocalServerKind::LmStudio)
    );
    let stays_here = model.leaves_this_machine != Some(true);
    let is_not_loaded = loads_on_demand && stays_here && model.window_tokens.is_none();
    let lacks = model.cannot_use().map(WhyNot::Lacks);
    lacks.or(is_not_loaded.then_some(WhyNot::NotLoaded))
}
