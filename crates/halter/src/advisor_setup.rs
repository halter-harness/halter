//! The advisor of a session at the terminal: a stronger model that the user's policy file names, and
//! the tool that asks it.

use halter_core::added_tool::AddedTool;
use halter_core::advisor::{ASK_ADVISOR, advisor_tool};
use halter_core::helper::SharedModel;
use halter_core::manifest::Manifest;
use halter_core::model::Provider;
use halter_core::person_at::PersonAt;
use halter_core::policy::{AdvisorSettings, Policy};
use jiff::Timestamp;

use crate::adapter::{Adapter, ForSession};
use crate::exit::Outcome;
use crate::model_catalog::{ProviderList, Wanted};
use crate::only_local::check_is_local;
use crate::price_list;
use crate::run::{profile, utc_day};

/// The tool that asks the advisor in a new session, or none unless `policy` names one that is on and
/// a person is at the terminal. Its prices come from `list_for` as of `today`, where its profile has
/// none.
///
/// Fails with a sentence for the user when the profile can't be read, the policy forbids its model or
/// its key is nowhere.
/// The session can go on without it then.
pub(crate) fn advisor(
    policy: &Policy,
    person: &PersonAt,
    today: &str,
    session: &ForSession<'_>,
    list_for: impl FnOnce(&'static str) -> ProviderList,
) -> Result<Option<AddedTool>, String> {
    let Some(advisor) = named(policy).filter(|_| matches!(person, PersonAt::Terminal)) else {
        return Ok(None);
    };
    let none = |why: &str| format!("This session has no advisor: {why}.");
    let of_the_outcome = |outcome| match outcome {
        Outcome::CannotRun(why) => none(&why),
        _ => none("its profile can't be used"),
    };
    let path = &advisor.profile;
    let read = profile(path, None, None, today, Wanted::PricesAndWindow, list_for);
    let (profile, _) = read.map_err(of_the_outcome)?;
    if profile.model.provider == Provider::Local {
        return Err(none(
            "Halter runs one model at a time, and the advisor's would be a second one",
        ));
    }
    check_is_local(policy.only_local, &profile.model).map_err(of_the_outcome)?;
    // Nobody can add a key for the advisor on a page, as they can for the session's own model.
    let model = Adapter::new(&profile.model, session).map_err(|why| none(&why))?;
    Ok(Some(advisor_tool(profile, SharedModel::new(model))))
}

/// The tool that the session of `manifest` can still use, by the policy as it is now, as [`advisor`]
/// gives it. One that began without the tool gets none, since its model was never told of it.
pub(crate) fn advisor_for_a_resume(
    policy: &Policy,
    manifest: &Manifest,
    session: &ForSession<'_>,
    person: &PersonAt,
    now: Timestamp,
) -> Result<Option<AddedTool>, String> {
    let had_it = manifest.tools.iter().any(|spec| spec.name == ASK_ADVISOR);
    if !had_it {
        return Ok(None);
    }
    let list_for = |provider| price_list::newest_in_home(provider, now);
    advisor(policy, person, &utc_day(now), session, list_for)
}

/// The advisor that `policy` names, unless it is off.
fn named(policy: &Policy) -> Option<&AdvisorSettings> {
    policy.advisor.as_ref().filter(|advisor| advisor.enabled)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use halter_core::policy::OnlyLocal;
    use halter_core::sandbox_setting::SandboxSetting;

    use super::*;
    use crate::model_catalog;

    /// A profile in a fresh file named after `name`, with these lines under `[model]`.
    fn profile_file(name: &str, model: &str) -> PathBuf {
        let file = format!("halter-advisor-{}-{name}.toml", std::process::id());
        let path = std::env::temp_dir().join(file);
        std::fs::write(&path, format!("schema_version = 1\n[model]\n{model}")).unwrap();
        path
    }

    /// What a session at the terminal gets from a policy that names the profile at `path`.
    fn given(path: PathBuf, only_local: OnlyLocal) -> Result<Option<AddedTool>, String> {
        let policy = Policy {
            advisor: Some(AdvisorSettings {
                profile: path,
                enabled: true,
            }),
            only_local,
            ..Policy::default()
        };
        let session = ForSession {
            id: "made-up-session",
            setting: SandboxSetting::Os,
            stored: None,
        };
        let person = PersonAt::Terminal;
        advisor(
            &policy,
            &person,
            "2026-12-24",
            &session,
            model_catalog::built_in,
        )
    }

    #[test]
    fn an_advisor_that_cannot_be_used_is_none_with_the_reason() {
        let missing = std::env::temp_dir().join("halter-advisor-no-such-profile.toml");
        let why = given(missing, OnlyLocal::default()).unwrap_err();
        assert!(why.starts_with("This session has no advisor: cannot read the profile"));

        let local = format!(
            "provider = \"local\"\nid = \"example-local\"\nfile_sha256 = \"{}\"\n\
             window_tokens = 65536\n",
            "a".repeat(64)
        );
        let local = profile_file("local", &local);
        let why = given(local.clone(), OnlyLocal::default()).unwrap_err();
        std::fs::remove_file(local).unwrap();
        assert!(why.contains("runs one model at a time"), "{why}");

        let hosted = profile_file(
            "hosted",
            "provider = \"openai-compatible\"\nid = \"example-1\"\n\
             base_url = \"https://models.example/v1\"\n",
        );
        let no_key = profile_file(
            "no-key",
            "provider = \"openai-compatible\"\nid = \"example-1\"\n\
             base_url = \"https://models.example/v1\"\n\
             api_key_env = \"MADE_UP_KEY_THAT_NOBODY_SETS\"\n",
        );
        let why = given(no_key.clone(), OnlyLocal::default()).unwrap_err();
        std::fs::remove_file(no_key).unwrap();
        assert!(why.contains("MADE_UP_KEY_THAT_NOBODY_SETS"), "{why}");

        let only_local = OnlyLocal {
            by_user: true,
            ..OnlyLocal::default()
        };
        let why = given(hosted.clone(), only_local).unwrap_err();
        assert!(
            why.contains("allows only models that run on this machine"),
            "{why}"
        );
        let tool = given(hosted.clone(), OnlyLocal::default()).unwrap();
        std::fs::remove_file(hosted).unwrap();
        assert_eq!(
            tool.map(|tool| tool.spec.name).as_deref(),
            Some(ASK_ADVISOR)
        );
    }
}
