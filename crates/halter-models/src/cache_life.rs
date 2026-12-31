//! How long each provider keeps a prompt cache that no request uses.

use std::time::Duration;

use halter_core::model::Provider;
use halter_core::profile::ModelSettings;

use crate::providers::KnownProvider;

const MINUTE: Duration = Duration::from_mins(1);

/// How long a prompt cache lasts, counted from the start of the last request that used it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheLife {
    /// The provider drops the cache after this time.
    Exactly(Duration),
    /// The provider keeps the cache for this time at least, and may keep it longer.
    AtLeast(Duration),
}

/// How long the provider of `model` keeps the cache of a request that Halter sent, by the
/// provider's own documentation.
///
/// It is none for a provider that states no fixed time, such as DeepSeek with "a few hours to a few
/// days", for a server Halter doesn't know, and for a model on this machine.
pub fn cache_life(model: &ModelSettings) -> Option<CacheLife> {
    let provider = match (model.base_url.as_deref(), model.provider) {
        (Some(url), _) => KnownProvider::at(url)?.catalog_id,
        (None, Provider::Anthropic) => "anthropic",
        (None, Provider::OpenaiResponses) => "openai",
        (None, Provider::OpenaiCompatible | Provider::Local) => return None,
    };
    match provider {
        // The time of a cache mark that names none, as Halter's don't.
        "anthropic" => Some(CacheLife::Exactly(5 * MINUTE)),
        "openai" if openai_states_a_time(&model.id) => Some(CacheLife::AtLeast(30 * MINUTE)),
        // Only this series has a documented time.
        "moonshotai" if model.id.starts_with("kimi-k3") => Some(CacheLife::Exactly(5 * MINUTE)),
        "groq" => Some(CacheLife::Exactly(120 * MINUTE)),
        "cerebras" => Some(CacheLife::AtLeast(5 * MINUTE)),
        _ => None,
    }
}

/// Whether `model` is GPT-5.6 or later. For earlier ones OpenAI gives only a usual time.
fn openai_states_a_time(model: &str) -> bool {
    let Some(version) = model
        .strip_prefix("gpt-")
        .and_then(|rest| rest.split('-').next())
    else {
        return false;
    };
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    major
        .parse::<u32>()
        .ok()
        .zip(minor.parse::<u32>().ok())
        .is_some_and(|version| version >= (5, 6))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn life(provider: Provider, base_url: Option<&str>, id: &str) -> Option<CacheLife> {
        cache_life(&ModelSettings {
            provider,
            id: id.to_owned(),
            base_url: base_url.map(str::to_owned),
            api_key_env: None,
            key: None,
            effort: None,
            max_output_tokens: 1_000,
            window_tokens: None,
            max_turns: None,
            reads_pictures: None,
            file_sha256: None,
        })
    }

    #[test]
    fn a_stated_time_is_known_at_the_providers_own_address() {
        let five = Duration::from_mins(5);
        for (url, id, stated) in [
            (
                "https://api.anthropic.com",
                "claude-opus-5-6",
                CacheLife::Exactly(five),
            ),
            (
                "https://api.openai.com/v1",
                "gpt-6.2-sol",
                CacheLife::AtLeast(6 * five),
            ),
            (
                "https://api.moonshot.ai/v1",
                "kimi-k3.1-pro",
                CacheLife::Exactly(five),
            ),
            (
                "https://api.groq.com/openai/v1",
                "openai/gpt-oss-120b",
                CacheLife::Exactly(Duration::from_hours(2)),
            ),
            (
                "https://api.cerebras.ai/v1",
                "gpt-oss-120b",
                CacheLife::AtLeast(five),
            ),
        ] {
            let found = life(Provider::OpenaiCompatible, Some(url), id);
            assert_eq!(found, Some(stated), "{url}");
        }
    }

    #[test]
    fn a_profile_without_an_address_goes_by_its_format() {
        let anthropic = life(Provider::Anthropic, None, "claude-opus-5-6");
        assert_eq!(anthropic, Some(CacheLife::Exactly(5 * MINUTE)));
        let openai = life(Provider::OpenaiResponses, None, "gpt-6");
        assert_eq!(openai, Some(CacheLife::AtLeast(30 * MINUTE)));
        assert_eq!(life(Provider::Local, None, "gpt-6"), None);
    }

    #[test]
    fn no_time_is_made_up_where_the_provider_states_none() {
        for (url, id) in [
            ("https://api.deepseek.com", "deepseek-flash"),
            ("https://api.openai.com/v1", "gpt-5.5"),
            ("https://openrouter.ai/api/v1", "openai/gpt-6"),
            ("https://api.moonshot.ai/v1", "kimi-k2.5"),
            ("http://localhost:8080/v1", "gpt-6"),
        ] {
            assert_eq!(
                life(Provider::OpenaiCompatible, Some(url), id),
                None,
                "{url}"
            );
        }
    }

    #[test]
    fn openai_states_a_time_from_gpt_5_6_on() {
        for (id, states) in [
            ("gpt-5.5", false),
            ("gpt-5.6", true),
            ("gpt-5.6-codex", true),
            ("gpt-5.10", true),
            ("gpt-6", true),
            ("gpt-6.2-sol", true),
            ("gpt-5-2025-08-07", false),
            ("gpt-4o", false),
            ("gpt-oss-120b", false),
            ("o3", false),
        ] {
            assert_eq!(openai_states_a_time(id), states, "{id}");
        }
    }
}
