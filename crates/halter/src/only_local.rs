//! Keeps sessions to models that run on this machine, where a policy file asks for that.

use std::time::Duration;

use halter_core::model::Provider;
use halter_core::person_at::PersonAt;
use halter_core::policy::OnlyLocal;
use halter_core::profile::ModelSettings;
use halter_core::server_url::ServerUrl;
use halter_models::{LocalServer, LocalServerKind, local_server_at};

use crate::exit::Outcome;

/// How long the server of a model has to say what it runs.
const WAIT: Duration = Duration::from_secs(2);

/// Fails when a policy file allows only models that run on this machine and `model` isn't known to.
///
/// It asks the model's server, which gets no key and nothing of the session, and waits `WAIT` at
/// most. It can't be called inside an async runtime's own thread.
pub(crate) fn check_is_local(only_local: OnlyLocal, model: &ModelSettings) -> Result<(), Outcome> {
    if !only_local.is_on() {
        return Ok(());
    }
    match why_not_local(model) {
        None => Ok(()),
        Some(why) => Err(Outcome::CannotRun(format!(
            "{} allows only models that run on this machine, and {why}",
            whose_file(only_local)
        ))),
    }
}

/// Fails as [`check_is_local`] does for a session where nobody can pick another model. At Halter's
/// own terminal somebody can, so there the session opens and takes no prompt for the same reason,
/// which [`why_prompts_wait`] gives.
pub(crate) fn check_unless_at_the_terminal(
    only_local: OnlyLocal,
    model: &ModelSettings,
    person: &PersonAt,
) -> Result<(), Outcome> {
    match person {
        PersonAt::Terminal => Ok(()),
        PersonAt::Nowhere | PersonAt::Editor(_) | PersonAt::PerhapsEditor(_) => {
            check_is_local(only_local, model)
        }
    }
}

/// Why a session on `model` may take no prompt while a policy file asks for `only_local`, as the end
/// of a sentence, or none when it may. Asks the server as [`check_is_local`] does.
pub(crate) fn why_prompts_wait(only_local: OnlyLocal, model: &ModelSettings) -> Option<String> {
    only_local.is_on().then(|| why_not_local(model)).flatten()
}

/// The policy file that asks for it, as a sentence names it. The project's comes first, since the
/// user's own file can't lift that one.
pub(crate) fn whose_file(only_local: OnlyLocal) -> &'static str {
    if only_local.by_project {
        "the project's policy file"
    } else {
        "your policy file"
    }
}

/// Why `model` is not known to run on this machine, as the end of a sentence, or none when it is. A
/// server that Halter can't see through counts as local, since the user chose it. Asks the server
/// as [`check_is_local`] does.
fn why_not_local(model: &ModelSettings) -> Option<String> {
    if model.provider == Provider::Local {
        return None;
    }
    let Some((address, port)) = address_here(model) else {
        return Some(format!("{} runs elsewhere", model.id));
    };
    match server_at(&address) {
        Ok(server) => why_not_on(server.as_ref(), port, &model.id),
        Err(why) => Some(format!(
            "Halter can't ask the server of {}: {why}",
            model.id
        )),
    }
}

/// Whether `model` is reached on this machine. Its server may still send it on.
pub(crate) fn is_reached_here(model: &ModelSettings) -> bool {
    model.provider == Provider::Local || address_here(model).is_some()
}

/// The address and the port on this machine that `model` is reached on, or none for one that runs
/// elsewhere.
fn address_here(model: &ModelSettings) -> Option<(ServerUrl, u16)> {
    let address = ServerUrl::parse(model.base_url.as_deref()?).ok()?;
    let port = address.loopback_port()?;
    Some((address, port))
}

/// The server at `address`, or none when nothing answers there.
fn server_at(address: &ServerUrl) -> Result<Option<LocalServer>, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let server = runtime.block_on(local_server_at(address, WAIT));
    server.map_err(|error| error.to_string())
}

/// Why the model `id` of `server`, which was asked on `port`, is not known to run on this machine.
/// Ollama lists the models that run on its own servers beside the others, so it has to say that
/// this one doesn't.
fn why_not_on(server: Option<&LocalServer>, port: u16, id: &str) -> Option<String> {
    let Some(server) = server else {
        return Some(format!(
            "no server answers on port {port}. Start the one that runs {id} first"
        ));
    };
    // Ollama takes a name without a tag for its latest version.
    let latest = format!("{id}:latest");
    let mut models = server.models.iter();
    let leaves = models
        .find(|model| model.id == id || model.id == latest)
        .and_then(|model| model.leaves_this_machine);
    match (leaves, server.kind) {
        (Some(true), Some(LocalServerKind::Ollama)) => {
            Some(format!("{id} runs on Ollama's servers"))
        }
        (Some(true), _) => Some(format!("{id} runs elsewhere")),
        (None, Some(LocalServerKind::Ollama)) => {
            Some(format!("Ollama doesn't say that {id} runs here"))
        }
        (Some(false) | None, _) => None,
    }
}

#[cfg(test)]
mod tests {
    use halter_models::LocalModel;

    use super::*;

    fn server(kind: Option<LocalServerKind>, leaves: Option<bool>) -> LocalServer {
        LocalServer {
            kind,
            port: 8000,
            base_url: "http://127.0.0.1:8000/v1".to_owned(),
            models: vec![LocalModel {
                id: "example-coder:latest".to_owned(),
                size_bytes: None,
                window_tokens: None,
                calls_tools: None,
                leaves_this_machine: leaves,
            }],
        }
    }

    #[test]
    fn a_model_counts_as_local_unless_its_server_may_send_it_on() {
        let ollama = Some(LocalServerKind::Ollama);
        for (kind, leaves, id, why) in [
            (ollama, Some(false), "example-coder:latest", None),
            (ollama, Some(false), "example-coder", None),
            (
                ollama,
                Some(true),
                "example-coder",
                Some("example-coder runs on Ollama's servers"),
            ),
            (
                ollama,
                Some(false),
                "example-coder:cloud",
                Some("Ollama doesn't say that example-coder:cloud runs here"),
            ),
            (None, None, "example-coder", None),
            (None, None, "another-name", None),
            (
                None,
                Some(true),
                "example-coder",
                Some("example-coder runs elsewhere"),
            ),
        ] {
            let server = server(kind, leaves);
            assert_eq!(why_not_on(Some(&server), 8000, id).as_deref(), why, "{id}");
        }
        let silent = why_not_on(None, 8000, "example-coder").unwrap();
        assert!(
            silent.contains("no server answers on port 8000"),
            "{silent}"
        );
    }

    #[test]
    fn a_model_elsewhere_is_refused_only_where_a_file_asks_for_local_ones() {
        let profile = |base_url: Option<&str>| ModelSettings {
            base_url: base_url.map(str::to_owned),
            ..crate::model_choices::new_profile().model
        };
        let (off, by_user) = (
            OnlyLocal::default(),
            OnlyLocal {
                by_user: true,
                by_project: false,
            },
        );
        let both = OnlyLocal {
            by_project: true,
            ..by_user
        };
        for address in [None, Some("https://models.example/v1")] {
            let hosted = profile(address);
            assert!(check_is_local(off, &hosted).is_ok());
            for (only_local, file) in [
                (by_user, "your policy file"),
                (both, "the project's policy file"),
            ] {
                let Err(Outcome::CannotRun(why)) = check_is_local(only_local, &hosted) else {
                    panic!("a hosted model is used");
                };
                let says = "allows only models that run on this machine, and none runs elsewhere";
                assert_eq!(why, format!("{file} {says}"));
            }
        }
    }
}
