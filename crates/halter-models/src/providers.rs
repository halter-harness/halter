//! The model providers Halter knows: where each one is reached and where its keys come from.

use halter_core::model::Provider;
use reqwest::Url;

use crate::key_check::{KeyCheck, KeyCheckKind};
use crate::{ANTHROPIC_BASE_URL, OPENAI_BASE_URL};

/// A company that serves models, with the address built into Halter.
///
/// The address is written here and never read from the network, so a downloaded price list can't
/// decide where a key or a conversation goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownProvider {
    /// The provider's name on a screen.
    pub name: &'static str,
    /// The id that models.dev lists its models under.
    pub catalog_id: &'static str,
    /// The API format its models are reached through.
    pub format: Provider,
    /// The endpoint, as a profile's `base_url` names it.
    pub base_url: &'static str,
    /// Another host name of the same API, which an older profile may use.
    pub other_host: Option<&'static str>,
    /// The environment variables that usually hold its key, the most usual one first.
    pub key_names: &'static [&'static str],
    /// The page where the user makes a key.
    pub key_page: &'static str,
    /// The free request that shows whether a key works.
    pub key_check: KeyCheck,
}

/// Every provider Halter knows, in the order a list shows them.
pub const KNOWN_PROVIDERS: [KnownProvider; 16] = [
    KnownProvider {
        name: "Anthropic",
        catalog_id: "anthropic",
        format: Provider::Anthropic,
        base_url: ANTHROPIC_BASE_URL,
        other_host: None,
        key_names: &["ANTHROPIC_API_KEY"],
        key_page: "https://platform.claude.com/settings/keys",
        key_check: plain_check("https://api.anthropic.com/v1/models"),
    },
    KnownProvider {
        name: "OpenAI",
        catalog_id: "openai",
        format: Provider::OpenaiResponses,
        base_url: OPENAI_BASE_URL,
        other_host: None,
        key_names: &["OPENAI_API_KEY"],
        key_page: "https://platform.openai.com/api-keys",
        key_check: plain_check("https://api.openai.com/v1/models"),
    },
    KnownProvider {
        name: "Google",
        catalog_id: "google",
        format: Provider::OpenaiCompatible,
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        other_host: None,
        key_names: &[
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GOOGLE_GENERATIVE_AI_API_KEY",
        ],
        key_page: "https://aistudio.google.com/api-keys",
        key_check: KeyCheck {
            url: "https://generativelanguage.googleapis.com/v1beta/openai/models",
            kind: KeyCheckKind::WrongKeyIsBadRequest,
        },
    },
    KnownProvider {
        name: "xAI",
        catalog_id: "xai",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.x.ai/v1",
        other_host: None,
        key_names: &["XAI_API_KEY"],
        key_page: "https://console.x.ai/team/default/api-keys",
        key_check: KeyCheck {
            url: "https://api.x.ai/v1/models",
            kind: KeyCheckKind::WrongKeyIsBadRequest,
        },
    },
    KnownProvider {
        name: "DeepSeek",
        catalog_id: "deepseek",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.deepseek.com",
        other_host: None,
        key_names: &["DEEPSEEK_API_KEY"],
        key_page: "https://platform.deepseek.com/api_keys",
        key_check: plain_check("https://api.deepseek.com/models"),
    },
    KnownProvider {
        name: "Mistral",
        catalog_id: "mistral",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.mistral.ai/v1",
        other_host: None,
        key_names: &["MISTRAL_API_KEY"],
        key_page: "https://console.mistral.ai/api-keys",
        key_check: plain_check("https://api.mistral.ai/v1/models"),
    },
    KnownProvider {
        name: "Groq",
        catalog_id: "groq",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.groq.com/openai/v1",
        other_host: None,
        key_names: &["GROQ_API_KEY"],
        key_page: "https://console.groq.com/keys",
        key_check: plain_check("https://api.groq.com/openai/v1/models"),
    },
    KnownProvider {
        name: "Together",
        catalog_id: "togetherai",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.together.ai/v1",
        other_host: Some("api.together.xyz"),
        key_names: &["TOGETHER_API_KEY"],
        key_page: "https://api.together.ai/settings/projects/~current/api-keys",
        key_check: plain_check("https://api.together.ai/v1/models"),
    },
    KnownProvider {
        name: "Fireworks",
        catalog_id: "fireworks-ai",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.fireworks.ai/inference/v1",
        other_host: None,
        key_names: &["FIREWORKS_API_KEY"],
        key_page: "https://app.fireworks.ai/settings/users/api-keys",
        key_check: plain_check("https://api.fireworks.ai/inference/v1/models"),
    },
    KnownProvider {
        name: "Moonshot",
        catalog_id: "moonshotai",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.moonshot.ai/v1",
        other_host: None,
        key_names: &["MOONSHOT_API_KEY"],
        key_page: "https://platform.kimi.ai/console/api-keys",
        key_check: plain_check("https://api.moonshot.ai/v1/models"),
    },
    KnownProvider {
        name: "Z.ai",
        catalog_id: "zai",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.z.ai/api/paas/v4",
        other_host: None,
        key_names: &["ZAI_API_KEY", "ZHIPU_API_KEY"],
        key_page: "https://z.ai/manage-apikey/apikey-list",
        key_check: plain_check("https://api.z.ai/api/paas/v4/models"),
    },
    KnownProvider {
        name: "Cerebras",
        catalog_id: "cerebras",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.cerebras.ai/v1",
        other_host: None,
        key_names: &["CEREBRAS_API_KEY"],
        key_page: "https://cloud.cerebras.ai",
        key_check: plain_check("https://api.cerebras.ai/v1/models"),
    },
    KnownProvider {
        name: "DeepInfra",
        catalog_id: "deepinfra",
        format: Provider::OpenaiCompatible,
        base_url: "https://api.deepinfra.com/v1/openai",
        other_host: None,
        key_names: &["DEEPINFRA_API_KEY"],
        key_page: "https://deepinfra.com/dash/api_keys",
        key_check: plain_check("https://api.deepinfra.com/v1/openai/models"),
    },
    KnownProvider {
        name: "NVIDIA",
        catalog_id: "nvidia",
        format: Provider::OpenaiCompatible,
        base_url: "https://integrate.api.nvidia.com/v1",
        other_host: None,
        key_names: &["NVIDIA_API_KEY"],
        key_page: "https://build.nvidia.com/settings/api-keys",
        // Its list of models is open to anyone, so only a call to a model tests a key. The models
        // it hosts are free.
        key_check: KeyCheck {
            url: "https://integrate.api.nvidia.com/v1/chat/completions",
            kind: KeyCheckKind::OneFreeToken("nvidia/nemotron-3.5-bolt-e4b"),
        },
    },
    KnownProvider {
        name: "Hugging Face",
        catalog_id: "huggingface",
        format: Provider::OpenaiCompatible,
        base_url: "https://router.huggingface.co/v1",
        other_host: None,
        key_names: &["HF_TOKEN"],
        key_page: "https://huggingface.co/settings/tokens",
        // The router's list of models is open to anyone.
        key_check: KeyCheck {
            url: "https://huggingface.co/api/whoami-v2",
            kind: KeyCheckKind::HuggingFaceToken,
        },
    },
    KnownProvider {
        name: "OpenRouter",
        catalog_id: "openrouter",
        format: Provider::OpenaiCompatible,
        base_url: "https://openrouter.ai/api/v1",
        other_host: None,
        key_names: &["OPENROUTER_API_KEY"],
        key_page: "https://openrouter.ai/settings/keys",
        // Its list of models is open to anyone.
        key_check: KeyCheck {
            url: "https://openrouter.ai/api/v1/key",
            kind: KeyCheckKind::OpenrouterKey,
        },
    },
];

/// A check that reads `url`, where only 401 means a refused key.
const fn plain_check(url: &'static str) -> KeyCheck {
    KeyCheck {
        url,
        kind: KeyCheckKind::Plain,
    }
}

impl KnownProvider {
    /// The provider whose server `url` reaches, by its host name, or none for a server Halter
    /// doesn't know.
    pub fn at(url: &str) -> Option<&'static KnownProvider> {
        let url = Url::parse(url).ok()?;
        let host = url.host_str()?;
        KNOWN_PROVIDERS
            .iter()
            .find(|provider| provider.is_reached_at(host))
    }

    /// The first of the provider's usual key variables that `is_set` says yes to. A key's value is
    /// never asked for.
    pub fn key_set(&self, is_set: impl Fn(&str) -> bool) -> Option<&'static str> {
        self.key_names.iter().copied().find(|name| is_set(name))
    }

    fn is_reached_at(&self, host: &str) -> bool {
        let own = Url::parse(self.base_url).ok();
        own.as_ref().and_then(Url::host_str) == Some(host) || self.other_host == Some(host)
    }
}
