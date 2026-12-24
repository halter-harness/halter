//! The model adapter a profile names, set up with its key.

use halter_core::key_store::KeyStore;
use halter_core::model::{
    DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest, Provider,
};
use halter_core::person_at::PersonAt;
use halter_core::profile::ModelSettings;
use halter_models::{AnthropicModel, OpenaiCompatibleModel, OpenaiResponsesModel};

use crate::stored_keys::key_for;

/// One of the model adapters, picked by the profile's provider.
#[derive(Debug)]
pub(crate) enum Adapter {
    Anthropic(AnthropicModel),
    OpenaiCompatible(OpenaiCompatibleModel),
    OpenaiResponses(OpenaiResponsesModel),
    /// None, since it could not be set up, for this reason.
    Missing(String),
}

impl Adapter {
    /// Sets up the adapter for `model` with its key from the environment, or else from `stored`.
    ///
    /// No message quotes the key, so a mistake cannot print it.
    pub(crate) fn new(model: &ModelSettings, stored: Option<&KeyStore>) -> Result<Adapter, String> {
        let key = key_for(model, stored)?;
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

    /// Does what [`Adapter::new`] does for a session where `person` is. At Halter's own terminal they can
    /// add a key or pick another model once the session is open, so there an adapter that can't be set
    /// up is `Missing`, and every call to it fails.
    pub(crate) fn for_a_person(
        model: &ModelSettings,
        stored: Option<&KeyStore>,
        person: &PersonAt,
    ) -> Result<Adapter, String> {
        let adapter = Adapter::new(model, stored);
        match person {
            PersonAt::Terminal => Ok(adapter.unwrap_or_else(Adapter::Missing)),
            PersonAt::Nowhere | PersonAt::Editor(_) | PersonAt::PerhapsEditor(_) => adapter,
        }
    }

    /// Why no call can be made, when none can.
    pub(crate) fn why_missing(&self) -> Option<&str> {
        match self {
            Adapter::Missing(why) => Some(why),
            Adapter::Anthropic(_) | Adapter::OpenaiCompatible(_) | Adapter::OpenaiResponses(_) => {
                None
            }
        }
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
            Adapter::Missing(_) => Err(ModelFailure::AuthFailed),
        }
    }
}
