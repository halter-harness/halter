//! The inspector of a session at the terminal, which tries its work when the user asks for that.

use halter_core::clock::{Clock, SystemClock};
use halter_core::helper::{Helper, SharedModel};
use halter_core::inspector::inspector;
use halter_core::model::Provider;
use halter_core::person_at::PersonAt;
use halter_core::policy::Policy;
use halter_core::profile::Profile;

use crate::adapter::{Adapter, ForSession};
use crate::exit::Outcome;
use crate::model_catalog::Wanted;
use crate::only_local::check_is_local;
use crate::price_list;
use crate::run::{profile, utc_day};

/// The inspector for a session on the model `own`, which `own_profile` names. It goes by the profile
/// that `policy` names for it, or else by the session's own.
///
/// Fails with a sentence for the user when the profile can't be read, the policy forbids its model or
/// its key is nowhere. The session can go on without it.
pub(crate) fn inspector_of(
    policy: &Policy,
    own_profile: &Profile,
    own: &Adapter,
    session: &ForSession<'_>,
) -> Result<Helper, String> {
    let none = |why: &str| format!("Nothing can be inspected in this session: {why}.");
    let of_the_outcome = |outcome| match outcome {
        Outcome::CannotRun(why) => none(&why),
        _ => none("the inspector's profile can't be used"),
    };
    let profile = match &policy.inspector {
        None => own_profile.clone(),
        Some(path) => {
            let now = SystemClock.now();
            let list_for = |provider| price_list::newest_in_home(provider, now);
            let today = utc_day(now);
            let read = profile(path, None, None, &today, Wanted::PricesAndWindow, list_for);
            let (profile, _) = read.map_err(of_the_outcome)?;
            check_is_local(policy.only_local, &profile.model).map_err(of_the_outcome)?;
            profile
        }
    };
    let model = if profile.model.provider != Provider::Local {
        Adapter::new(&profile.model, session)
    } else if profile.model.file_sha256 == own_profile.model.file_sha256 {
        own.another(&profile.model, session, &PersonAt::Terminal)
    } else {
        Err("Halter runs one model at a time, and the inspector's would be a second one".to_owned())
    };
    let model = model.map_err(|why| none(&why))?;
    Ok(inspector(profile, SharedModel::new(model)))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use halter_core::policy::OnlyLocal;
    use halter_core::sandbox_setting::SandboxSetting;

    use super::*;

    const HOSTED: &str = "provider = \"openai-compatible\"\nid = \"example-1\"\n\
                          base_url = \"https://models.example/v1\"\n";

    /// The text of a profile with these lines under `[model]`.
    fn text(model: &str) -> String {
        format!("schema_version = 1\n[model]\n{model}")
    }

    /// A fresh file named after `name` with the profile of `model`.
    fn profile_file(name: &str, model: &str) -> PathBuf {
        let file = format!("halter-inspector-{}-{name}.toml", std::process::id());
        let path = std::env::temp_dir().join(file);
        std::fs::write(&path, text(model)).unwrap();
        path
    }

    /// The model that inspects in a session on `HOSTED`, when the policy names the profile at `path`.
    fn inspects(path: Option<&Path>, only_local: OnlyLocal) -> Result<String, String> {
        let own_profile = Profile::from_toml(&text(HOSTED)).unwrap();
        let session = ForSession {
            id: "made-up-session",
            setting: SandboxSetting::Os,
            stored: None,
        };
        let own = Adapter::new(&own_profile.model, &session).unwrap();
        let policy = Policy {
            inspector: path.map(Path::to_owned),
            only_local,
            ..Policy::default()
        };
        inspector_of(&policy, &own_profile, &own, &session).map(|helper| helper.profile.model.id)
    }

    #[test]
    fn the_sessions_own_model_inspects_unless_the_policy_names_another() {
        assert_eq!(inspects(None, OnlyLocal::default()).unwrap(), "example-1");
        let other = profile_file("other", &HOSTED.replace("example-1", "example-2"));
        let named = inspects(Some(&other), OnlyLocal::default());
        let only_local = OnlyLocal {
            by_user: true,
            ..OnlyLocal::default()
        };
        let forbidden = inspects(Some(&other), only_local).unwrap_err();
        std::fs::remove_file(other).unwrap();
        assert_eq!(named.unwrap(), "example-2");
        assert!(
            forbidden.contains("allows only models that run on this machine"),
            "{forbidden}"
        );
    }

    #[test]
    fn an_inspector_that_cannot_be_used_is_none_with_the_reason() {
        let missing = std::env::temp_dir().join("halter-inspector-no-such-profile.toml");
        let why = inspects(Some(&missing), OnlyLocal::default()).unwrap_err();
        let begins = "Nothing can be inspected in this session: cannot read the profile";
        assert!(why.starts_with(begins), "{why}");

        let keyed = format!("{HOSTED}api_key_env = \"MADE_UP_KEY_THAT_NOBODY_SETS\"\n");
        let keyed = profile_file("no-key", &keyed);
        let why = inspects(Some(&keyed), OnlyLocal::default()).unwrap_err();
        std::fs::remove_file(keyed).unwrap();
        assert!(why.contains("MADE_UP_KEY_THAT_NOBODY_SETS"), "{why}");

        let hash = "a".repeat(64);
        let local = format!(
            "provider = \"local\"\nid = \"example-local\"\nfile_sha256 = \"{hash}\"\n\
             window_tokens = 65536\n"
        );
        let local = profile_file("local", &local);
        let why = inspects(Some(&local), OnlyLocal::default()).unwrap_err();
        std::fs::remove_file(local).unwrap();
        assert!(why.contains("runs one model at a time"), "{why}");
    }
}
