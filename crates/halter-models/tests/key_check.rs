//! Checks API keys against a local server that sends stored, made-up replies.

#[path = "support/scripted_server.rs"]
mod scripted_server;

use std::time::Duration;

use halter_core::model::ModelFailure;
use halter_models::{
    KNOWN_PROVIDERS, KeyCheck, KeyCheckKind, KeyVerdict, KnownProvider, SetupError, check_key,
};
use scripted_server::{Reply, ScriptedServer};

const WAIT: Duration = Duration::from_secs(10);
const KEY: &str = "example-key";

fn named(name: &str) -> KnownProvider {
    *KNOWN_PROVIDERS
        .iter()
        .find(|provider| provider.name == name)
        .expect("the test names a provider in the list")
}

/// The provider called `name`, with its key check sent to `server` instead.
fn at(server: &ScriptedServer, name: &str) -> KnownProvider {
    let provider = named(name);
    KnownProvider {
        key_check: KeyCheck {
            url: format!("{}/check", server.base_url()).leak(),
            ..provider.key_check
        },
        ..provider
    }
}

/// What `name` says about a key when its server answers with `status` and `body`.
async fn verdict_on(name: &str, status: u16, body: &str) -> Result<KeyVerdict, SetupError> {
    let server = ScriptedServer::start(vec![Reply::status(status, body)]).await;
    check_key(&at(&server, name), KEY, WAIT).await
}

#[tokio::test]
async fn every_provider_accepts_with_200_and_refuses_with_401() {
    for provider in &KNOWN_PROVIDERS {
        let name = provider.name;
        assert_eq!(
            verdict_on(name, 200, "{}").await,
            Ok(KeyVerdict::Accepted),
            "{name}"
        );
        assert_eq!(
            verdict_on(name, 401, "{}").await,
            Ok(KeyVerdict::Refused),
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_bad_request_is_a_refused_key_only_when_it_names_the_key() {
    let wrong_key = r#"{"error": {"message": "Incorrect API key provided"}}"#;
    let wrong_place = r#"{"error": {"message": "User location is not supported"}}"#;
    let unclear = Ok(KeyVerdict::Unclear { status: 400 });
    for name in ["Google", "xAI"] {
        let refused = verdict_on(name, 400, wrong_key).await;
        assert_eq!(refused, Ok(KeyVerdict::Refused), "{name}");
        assert_eq!(verdict_on(name, 400, wrong_place).await, unclear, "{name}");
    }
    assert_eq!(verdict_on("OpenAI", 400, wrong_key).await, unclear);
}

#[tokio::test]
async fn a_key_without_the_right_to_call_models_is_told_apart_from_a_wrong_one() {
    let limited = Ok(KeyVerdict::MayNotCallModels);
    assert_eq!(verdict_on("NVIDIA", 403, "{}").await, limited);
    // An OpenAI key can be limited to some requests and still work for the models.
    assert_eq!(
        verdict_on("OpenAI", 403, "{}").await,
        Ok(KeyVerdict::Unclear { status: 403 })
    );

    let token = |role: &str, permission: &str| {
        format!(
            r#"{{"auth": {{"accessToken": {{"role": "{role}", "fineGrained": {{"scoped": [{{"permissions": ["{permission}"]}}]}}}}}}}}"#
        )
    };
    let hugging_face = |body: String| async move { verdict_on("Hugging Face", 200, &body).await };
    let reads_only = token("fineGrained", "repo.content.read");
    assert_eq!(hugging_face(reads_only).await, limited);
    let calls = token("fineGrained", "inference.serverless.write");
    assert_eq!(hugging_face(calls).await, Ok(KeyVerdict::Accepted));
    let older = r#"{"auth": {"accessToken": {"role": "read"}}}"#.to_owned();
    assert_eq!(hugging_face(older).await, Ok(KeyVerdict::Accepted));

    let manages = r#"{"data": {"is_management_key": true}}"#;
    assert_eq!(verdict_on("OpenRouter", 200, manages).await, limited);
    let calls = r#"{"data": {"is_management_key": false}}"#;
    assert_eq!(
        verdict_on("OpenRouter", 200, calls).await,
        Ok(KeyVerdict::Accepted)
    );
}

#[tokio::test]
async fn only_the_start_of_a_long_answer_is_read() {
    let long = format!("{}API key", "x".repeat(1024 * 1024));
    assert_eq!(
        verdict_on("Google", 400, &long).await,
        Ok(KeyVerdict::Unclear { status: 400 })
    );
}

#[tokio::test]
async fn a_server_error_or_a_redirect_says_nothing_about_the_key() {
    assert_eq!(
        verdict_on("DeepSeek", 503, "{}").await,
        Ok(KeyVerdict::Unclear { status: 503 })
    );
    let elsewhere = ScriptedServer::start(vec![Reply::stream("{}")]).await;
    let server = ScriptedServer::start(vec![
        Reply::status(302, "").with_header("location", elsewhere.base_url()),
    ])
    .await;
    assert_eq!(
        check_key(&at(&server, "DeepSeek"), KEY, WAIT).await,
        Ok(KeyVerdict::Unclear { status: 302 })
    );
    assert!(elsewhere.requests().is_empty());
}

#[tokio::test]
async fn each_format_sends_the_key_in_its_own_header() {
    let server = ScriptedServer::start(vec![Reply::stream("{}"), Reply::stream("{}")]).await;
    for name in ["Anthropic", "OpenAI"] {
        check_key(&at(&server, name), KEY, WAIT).await.unwrap();
    }

    let [anthropic, openai] = &server.requests()[..] else {
        panic!("two requests were expected");
    };
    assert_eq!(anthropic.path, "/check");
    assert_eq!(anthropic.header("x-api-key"), Some(KEY));
    assert!(anthropic.header("anthropic-version").is_some());
    assert_eq!(anthropic.header("authorization"), None);
    assert_eq!(openai.header("authorization"), Some("Bearer example-key"));
    assert_eq!(openai.header("x-api-key"), None);
    assert_eq!(openai.body, serde_json::Value::Null);
}

#[tokio::test]
async fn a_provider_with_an_open_model_list_is_asked_for_one_token() {
    let server = ScriptedServer::start(vec![Reply::stream("{}")]).await;
    check_key(&at(&server, "NVIDIA"), KEY, WAIT).await.unwrap();

    let body = &server.requests()[0].body;
    assert_eq!(body["max_tokens"], 1);
    let KeyCheckKind::OneFreeToken(model) = named("NVIDIA").key_check.kind else {
        panic!("NVIDIA's model list is open to anyone");
    };
    assert_eq!(body["model"], model);
}

#[tokio::test]
async fn a_provider_that_stays_silent_gives_no_verdict() {
    let server = ScriptedServer::start(vec![Reply::silence()]).await;
    let provider = at(&server, "Groq");
    let started = tokio::time::Instant::now();
    let (verdict, _) = server
        .call_pausing_time_once_quiet(check_key(&provider, KEY, WAIT))
        .await;
    assert_eq!(verdict, Ok(KeyVerdict::NoAnswer(ModelFailure::Stalled)));
    // The adapters' own limit for a silent server is minutes.
    assert!(started.elapsed() < WAIT * 2);
}

#[tokio::test]
async fn a_key_no_header_can_carry_is_never_sent() {
    for name in ["Anthropic", "OpenAI"] {
        assert_eq!(
            check_key(&named(name), "two\nlines", WAIT).await,
            Err(SetupError::InvalidApiKey)
        );
    }
}
