//! The model adapter a profile names, set up with the key from the variable the profile names.

use halter_core::model::{
    DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest, Provider,
};
use halter_core::profile::ModelSettings;
use halter_models::{AnthropicModel, OpenaiCompatibleModel, OpenaiResponsesModel};

/// One of the model adapters, picked by the profile's provider.
#[derive(Debug)]
pub(crate) enum Adapter {
    Anthropic(AnthropicModel),
    OpenaiCompatible(OpenaiCompatibleModel),
    OpenaiResponses(OpenaiResponsesModel),
}

impl Adapter {
    /// Sets up the adapter for `model`, reading its key from the environment.
    ///
    /// No message quotes the key, so a mistake cannot print it.
    pub(crate) fn new(model: &ModelSettings) -> Result<Adapter, String> {
        let key = match &model.api_key_env {
            Some(name) => Some(std::env::var(name).map_err(|_| {
                format!("the profile's key variable {name} is not set, or not valid UTF-8")
            })?),
            None => None,
        };
        let base_url = model.base_url.as_deref();
        let setup = match model.provider {
            Provider::Anthropic => {
                let Some(key) = key else {
                    return Err(
                        "an anthropic profile must name its key variable in api_key_env".to_owned(),
                    );
                };
                AnthropicModel::new(&model.id, base_url, &key).map(Adapter::Anthropic)
            }
            Provider::OpenaiCompatible => {
                // The profile check refuses an OpenAI-compatible profile with no endpoint.
                let Some(base_url) = base_url else {
                    return Err(
                        "an openai-compatible profile must name its endpoint in base_url"
                            .to_owned(),
                    );
                };
                OpenaiCompatibleModel::new(&model.id, base_url, key.as_deref())
                    .map(Adapter::OpenaiCompatible)
            }
            Provider::OpenaiResponses => {
                OpenaiResponsesModel::new(&model.id, base_url, key.as_deref())
                    .map(Adapter::OpenaiResponses)
            }
        };
        setup.map_err(|error| error.to_string())
    }
}

impl ModelClient for Adapter {
    async fn call(
        &self,
        request: &ModelRequest,
        deltas: &DeltaSink,
    ) -> Result<ModelReply, ModelFailure> {
        match self {
            Adapter::Anthropic(model) => model.call(request, deltas).await,
            Adapter::OpenaiCompatible(model) => model.call(request, deltas).await,
            Adapter::OpenaiResponses(model) => model.call(request, deltas).await,
        }
    }
}
