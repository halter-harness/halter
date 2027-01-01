//! The model adapter a profile names, set up with its key.

use std::sync::Arc;

use halter_core::clock::SystemClock;
use halter_core::helper::SharedModel;
use halter_core::key_store::KeyStore;
use halter_core::model::{
    DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest, Provider,
};
use halter_core::person_at::PersonAt;
use halter_core::profile::{ModelSettings, Profile};
use halter_core::reviewer::Reviewer;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::server_url::is_close_by;
use halter_models::{AnthropicModel, LlamaModel, OpenaiCompatibleModel, OpenaiResponsesModel};

use crate::exit::Outcome;
use crate::held_prompts::HeldPrompts;
use crate::local_run::local_model;
use crate::stored_keys::{NoKey, key_for, stored_keys};

/// What a session gives the models it sets up.
#[derive(Debug)]
pub(crate) struct ForSession<'a> {
    /// Its id.
    pub(crate) id: &'a str,
    /// What is around its commands, and around a model that Halter runs.
    pub(crate) setting: SandboxSetting,
    /// The stored keys it may use.
    pub(crate) stored: Option<KeyStore>,
}

impl<'a> ForSession<'a> {
    /// The session `id` in `setting`, with the keys that Halter stores for such a session.
    pub(crate) fn of(id: &'a str, setting: SandboxSetting) -> ForSession<'a> {
        ForSession {
            id,
            setting,
            stored: stored_keys(setting),
        }
    }
}

/// One of the model adapters, picked by the profile's provider. A clone shares the connections.
#[derive(Debug, Clone)]
pub(crate) enum Adapter {
    Anthropic(AnthropicModel),
    OpenaiCompatible(OpenaiCompatibleModel),
    OpenaiResponses(OpenaiResponsesModel),
    /// A model that Halter runs, which the session and its reviewer can share.
    Local(Arc<LlamaModel<SystemClock>>),
    /// None, since the model's key or its file is nowhere.
    Missing(HeldPrompts),
}

impl Adapter {
    /// Sets up the adapter for `model` in `session`. Its key comes from the environment, or else from
    /// the session's stored ones. A model that Halter runs is started at its first call.
    ///
    /// No message quotes the key, so a mistake cannot print it.
    pub(crate) fn new(model: &ModelSettings, session: &ForSession<'_>) -> Result<Adapter, String> {
        if model.provider == Provider::Local {
            return Ok(Adapter::Local(Arc::new(local_model(model, session)?)));
        }
        let key = key_for(model, session.stored.as_ref()).map_err(|why| why.to_string())?;
        Adapter::with_key(model, key)
    }

    /// Sets up the adapter for `model` with `key`, or with none for a server that needs none.
    fn with_key(model: &ModelSettings, key: Option<String>) -> Result<Adapter, String> {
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
            Provider::Local => return Err("a local model has no server".to_owned()),
        };
        setup.map_err(|error| error.to_string())
    }

    /// Does what [`Adapter::new`] does for a session where `person` is. At Halter's own terminal they
    /// can add a key or pick another model once the session is open, so there the adapter for a
    /// model whose key or file is nowhere is `Missing`, and every call to it fails.
    pub(crate) fn for_a_person(
        model: &ModelSettings,
        session: &ForSession<'_>,
        person: &PersonAt,
    ) -> Result<Adapter, String> {
        let at_the_terminal = matches!(person, PersonAt::Terminal);
        if model.provider == Provider::Local {
            return match Adapter::new(model, session) {
                Err(why) if at_the_terminal => Ok(Adapter::Missing(HeldPrompts::DoesNotRun {
                    model: model.id.clone(),
                    why,
                })),
                set_up => set_up,
            };
        }
        match key_for(model, session.stored.as_ref()) {
            Ok(key) => Adapter::with_key(model, key),
            Err(NoKey::Missing(key)) if at_the_terminal => {
                Ok(Adapter::Missing(HeldPrompts::NoKey(key)))
            }
            Err(why) => Err(why.to_string()),
        }
    }

    /// Another client for `model`, which this one calls. A model that Halter runs is the same
    /// running one, so it is in memory once.
    pub(crate) fn another(
        &self,
        model: &ModelSettings,
        session: &ForSession<'_>,
        person: &PersonAt,
    ) -> Result<Adapter, String> {
        match self {
            Adapter::Local(running) => Ok(Adapter::Local(Arc::clone(running))),
            Adapter::Anthropic(_)
            | Adapter::OpenaiCompatible(_)
            | Adapter::OpenaiResponses(_)
            | Adapter::Missing(_) => Adapter::for_a_person(model, session, person),
        }
    }

    /// The client that writes titles beside the work of a session with this `profile`, or none for a
    /// model that can't: one that runs on this machine or close by takes one call at a time and would
    /// have to read the conversation again after each, and one with no key or file takes none.
    pub(crate) fn for_titles(&self, profile: &Profile) -> Option<SharedModel> {
        match self {
            Adapter::Local(_) | Adapter::Missing(_) => None,
            Adapter::Anthropic(_) | Adapter::OpenaiCompatible(_) | Adapter::OpenaiResponses(_) => {
                (!is_served_close_by(profile)).then(|| SharedModel::new(self.clone()))
            }
        }
    }

    /// Why no call can be made, when none can.
    pub(crate) fn missing(&self) -> Option<&HeldPrompts> {
        match self {
            Adapter::Missing(why) => Some(why),
            Adapter::Anthropic(_)
            | Adapter::OpenaiCompatible(_)
            | Adapter::OpenaiResponses(_)
            | Adapter::Local(_) => None,
        }
    }

    /// Gives `reviewer` the running model of its session when both go by one file, so it is in
    /// memory once. Fails when Halter would have to run two models, which rarely fit.
    pub(crate) fn share_with(
        &self,
        reviewer: &mut Option<Reviewer<Adapter>>,
    ) -> Result<(), Outcome> {
        reviewer
            .as_mut()
            .map_or(Ok(()), |reviewer| self.share_with_this(reviewer))
    }

    /// Does what [`Adapter::share_with`] does with a reviewer that is there.
    pub(crate) fn share_with_this(&self, reviewer: &mut Reviewer<Adapter>) -> Result<(), Outcome> {
        if let (Adapter::Local(own), Adapter::Local(its)) = (self, &reviewer.model) {
            if own.file_sha256() != its.file_sha256() {
                return Err(Outcome::CannotRun(
                    "the reviewer: Halter runs one model at a time on this machine, and the \
                     session has another one. Give both the same model, or one of them a server"
                        .to_owned(),
                ));
            }
            reviewer.model = Adapter::Local(Arc::clone(own));
        }
        Ok(())
    }
}

/// Whether the model of `profile` runs on this machine or close by, as far as it says: its server is
/// there and has no price. One with a price passes the calls on to a model elsewhere.
fn is_served_close_by(profile: &Profile) -> bool {
    let server = profile.model.base_url.as_deref();
    let prices = profile.price_usd_per_million_tokens.as_ref();
    server.is_some_and(is_close_by)
        && prices.is_none_or(|prices| prices.input == 0.0 && prices.output == 0.0)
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
            Adapter::Local(model) => model.call(request, deltas).await,
            Adapter::Missing(HeldPrompts::DoesNotRun { why, .. }) => {
                Err(ModelFailure::LocalModelStopped {
                    message: why.clone(),
                })
            }
            Adapter::Missing(HeldPrompts::NoKey(_) | HeldPrompts::NotLocal { .. }) => {
                Err(ModelFailure::AuthFailed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use halter_core::model_list::{LocalFile, LocalModel};
    use halter_core::policy::OnlyLocal;
    use halter_core::profile::Prices;
    use halter_core::reviewer::Fallback;
    use halter_core::sandbox::session_sandbox::SandboxProgram;
    use halter_core::used_words::WordsCount;
    use halter_models::{LlamaSetup, ProgramArchive, ProgramSource};

    use crate::model_choices::new_profile;

    use super::*;

    /// A model that Halter would run, whose file's checksum repeats `digit`.
    fn running(digit: &str) -> Adapter {
        let archive = ProgramArchive {
            name: "made-up.tar.gz".to_owned(),
            bytes: 1,
            sha256: String::new(),
        };
        let setup = LlamaSetup {
            model: LocalModel {
                id: "example-8b".to_owned(),
                files: vec![LocalFile {
                    path: "/made/up.gguf".into(),
                    bytes: 1,
                    sha256: digit.repeat(64),
                    changed: "2026-01-02T03:04:05Z".parse().unwrap(),
                }],
                window_tokens: 65_536,
                template: None,
                test: None,
            },
            program: ProgramSource::new(archive).unwrap(),
            window_tokens: 65_536,
            home: "/made/up".into(),
            sandbox: SandboxProgram::Seatbelt {
                entry: "/made/up/halter".into(),
            },
            session: "made-up-session".to_owned(),
        };
        Adapter::Local(Arc::new(LlamaModel::new(setup, SystemClock)))
    }

    fn reviewer(model: Adapter) -> Reviewer<Adapter> {
        Reviewer {
            model,
            profile_path: "reviewer.toml".to_owned(),
            profile: new_profile(),
            fallback: Fallback::Person,
            send_files: false,
            words_count: WordsCount::Always,
        }
    }

    fn server() -> Adapter {
        let model = OpenaiCompatibleModel::new("example-1", "http://127.0.0.1:9/v1", None);
        Adapter::OpenaiCompatible(model.unwrap())
    }

    #[test]
    fn a_reviewer_with_the_file_of_its_session_uses_the_same_running_model() {
        let own = running("a");
        let mut its = Some(reviewer(running("a")));
        own.share_with(&mut its).unwrap();
        let (Adapter::Local(own), Adapter::Local(its)) = (own, its.unwrap().model) else {
            panic!("both are run by Halter");
        };
        assert!(Arc::ptr_eq(&own, &its));
    }

    #[test]
    fn a_model_that_runs_here_or_close_by_writes_no_titles() {
        let price = |output| Prices {
            input: 0.0,
            output,
            cache_read: 0.0,
            cache_write: 0.0,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        };
        let here = Some("http://localhost:11434/v1");
        for (url, prices, writes) in [
            (here, None, false),
            (here, Some(price(0.0)), false),
            (Some("http://192.168.1.20:11434/v1"), None, false),
            // It passes the calls on to a model that someone pays for.
            (here, Some(price(2.0)), true),
            (Some("https://example.com/v1"), None, true),
            (None, None, true),
        ] {
            let mut profile = new_profile();
            profile.model.base_url = url.map(str::to_owned);
            profile.price_usd_per_million_tokens = prices;
            let titles = server().for_titles(&profile);
            assert_eq!(titles.is_some(), writes, "{url:?}");
            assert!(running("a").for_titles(&profile).is_none(), "{url:?}");
        }
    }

    #[test]
    fn halter_runs_no_second_model_for_a_reviewer() {
        let shared = running("a").share_with(&mut Some(reviewer(running("b"))));
        let Err(Outcome::CannotRun(why)) = shared else {
            panic!("two models would run");
        };
        assert!(why.contains("one model at a time"), "{why}");
        for (own, its) in [
            (running("a"), Some(reviewer(server()))),
            (server(), Some(reviewer(running("a")))),
            (running("a"), None),
        ] {
            let mut its = its;
            own.share_with(&mut its).unwrap();
        }
    }

    #[test]
    fn a_model_whose_key_is_nowhere_opens_only_at_the_terminal() {
        let profile = Profile::from_toml(
            "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\nid = \"example\"\n\
             base_url = \"https://models.example/v1\"\napi_key_env = \"HALTER_MADE_UP_KEY\"\n",
        );
        let model = profile.unwrap().model;
        let session = ForSession {
            id: "made-up-session",
            setting: SandboxSetting::Outside,
            stored: None,
        };
        let nowhere = Adapter::for_a_person(&model, &session, &PersonAt::Nowhere);
        assert!(nowhere.unwrap_err().contains("HALTER_MADE_UP_KEY"));
        let here = Adapter::for_a_person(&model, &session, &PersonAt::Terminal).unwrap();
        assert!(matches!(here.missing(), Some(HeldPrompts::NoKey(_))));
    }

    #[tokio::test]
    async fn a_local_model_that_can_not_run_opens_only_at_the_terminal() {
        let profile = Profile::from_toml(&format!(
            "schema_version = 1\n[model]\nprovider = \"local\"\nid = \"example-8b\"\n\
             file_sha256 = \"{}\"\nwindow_tokens = 65536\n",
            "0".repeat(64)
        ));
        let model = profile.unwrap().model;
        let session = ForSession {
            id: "made-up-session",
            setting: SandboxSetting::Outside,
            stored: None,
        };
        let why = "Halter runs no model where a container is the boundary";
        let nowhere = Adapter::for_a_person(&model, &session, &PersonAt::Nowhere);
        assert_eq!(nowhere.unwrap_err(), why);
        let here = Adapter::for_a_person(&model, &session, &PersonAt::Terminal).unwrap();
        let held = HeldPrompts::of(&model, here.missing(), OnlyLocal::default()).unwrap();
        assert_eq!(held.note(), "example-8b can't run. /model says why.");
        assert_eq!(
            held.on_the_page(),
            format!(
                "Nothing can be sent yet: example-8b can't run, since {why}. Pick another model."
            )
        );
        let request = ModelRequest {
            system: String::new(),
            tools: Vec::new(),
            messages: Vec::new(),
            max_output_tokens: 1,
            effort: None,
        };
        let (deltas, _text) = DeltaSink::channel();
        let message = why.to_owned();
        assert_eq!(
            here.call(&request, &deltas).await,
            Err(ModelFailure::LocalModelStopped { message })
        );
    }
}
