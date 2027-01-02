//! The advisor of a session at the terminal: a stronger model that the user's policy file names, and
//! the tool that asks it.

use std::path::Path;

use halter_core::added_tool::AddedTool;
use halter_core::advisor::{ASK_ADVISOR, advisor_tool};
use halter_core::clock::Clock;
use halter_core::helper::SharedModel;
use halter_core::manifest::Manifest;
use halter_core::model::Provider;
use halter_core::person_at::PersonAt;
use halter_core::policy::{AdvisorSettings, Policy};
use halter_core::profile::Profile;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::saved_model::save_model;
use jiff::Timestamp;
use tokio::runtime::Handle;

use crate::adapter::{Adapter, ForSession};
use crate::exit::Outcome;
use crate::halter_home::profile_path;
use crate::model_catalog::{ProviderList, Wanted, fill_from, provider_to_ask};
use crate::model_change::no_prices_for_the_cap;
use crate::model_choices::Picked;
use crate::only_local::check_is_local;
use crate::price_list;
use crate::run::{profile, utc_day};

/// Why a model that Halter runs itself can't advise.
const ONE_MODEL_AT_A_TIME: &str =
    "Halter runs one model at a time, and the advisor's would be a second one";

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
        return Err(none(ONE_MODEL_AT_A_TIME));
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

/// What the open session has that decides which model can advise it.
pub(crate) struct Advised<'a> {
    /// How its commands are held.
    pub(crate) setting: SandboxSetting,
    /// The names of the credentials its commands get.
    pub(crate) granted: &'a [String],
    /// Whether it has a cost cap, which needs prices.
    pub(crate) has_cost_cap: bool,
}

/// Saves the model that was `picked` in `file`, the advisor's own profile. Everything else that the
/// file says stays. It waits on `runtime`, so it can't be called from there.
///
/// Fails with the reason, the file as it was, when the model could not advise the session `advised`,
/// or when something else goes by the same file: the reviewer or the inspector of `policy`, or the
/// model of new sessions.
pub(crate) fn save_advisor(
    picked: &Picked,
    file: &Path,
    policy: &Policy,
    advised: &Advised<'_>,
    runtime: &Handle,
    clock: &impl Clock,
) -> Result<(), String> {
    if let Some(user) = other_user_of(file, policy) {
        return Err(format!(
            "{user} goes by {} too, so it would change with the advisor",
            file.display()
        ));
    }
    if let Some(why) = why_it_can_not_advise(&picked.profile, advised, clock.now()) {
        return Err(why);
    }
    let session = ForSession::of("of the settings page", advised.setting);
    Adapter::new(&picked.profile.model, &session)?;
    let saving = save_model(file, &picked.profile, picked.window_tokens, clock);
    let saved = runtime.block_on(saving);
    saved.map(drop).map_err(|why| why.to_string())
}

/// Who else goes by the profile `file`, also through a link.
fn other_user_of(file: &Path, policy: &Policy) -> Option<&'static str> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let of_new_sessions = profile_path(None).ok();
    let reviewer = policy.review.as_ref().map(|review| &review.profile);
    let users = [
        ("the reviewer", reviewer),
        ("the inspector", policy.inspector.as_ref()),
        ("the model of new sessions", of_new_sessions.as_ref()),
    ];
    let mut users = users.into_iter();
    users.find_map(|(user, path)| {
        path.is_some_and(|it| real(it) == real(file))
            .then_some(user)
    })
}

/// Why the model of `profile` can't advise the session `advised` at `now`, or none when it can.
fn why_it_can_not_advise(
    profile: &Profile,
    advised: &Advised<'_>,
    now: Timestamp,
) -> Option<String> {
    if profile.model.provider == Provider::Local {
        return Some(ONE_MODEL_AT_A_TIME.to_owned());
    }
    if let Some(name) = &profile.model.api_key_env
        && advised.granted.contains(name)
    {
        return Some(format!(
            "this session grants {name} to commands, and the advisor's key has to stay hidden from them"
        ));
    }
    if !advised.has_cost_cap {
        return None;
    }
    let mut filled = profile.clone();
    let wanted = Wanted::PricesAndWindow;
    if let Some(provider) = provider_to_ask(&filled, wanted) {
        let list = price_list::at_hand_in_home(provider);
        fill_from(&mut filled, &list, &utc_day(now), wanted);
    }
    no_prices_for_the_cap(&filled)
}

/// The advisor that `policy` names, unless it is off.
fn named(policy: &Policy) -> Option<&AdvisorSettings> {
    policy.advisor.as_ref().filter(|advisor| advisor.enabled)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use halter_core::clock::SystemClock;
    use halter_core::policy::OnlyLocal;
    use halter_core::sandbox_setting::SandboxSetting;

    use super::*;
    use crate::model_catalog;
    use crate::model_choices::PickedFor;
    use crate::model_choices::tests::made_up_choices;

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

    #[test]
    fn a_picked_model_is_saved_unless_it_cannot_advise_or_something_else_goes_by_the_file() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let folder =
            std::env::temp_dir().join(format!("halter-save-advisor-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("advisor.toml");
        let mut picked = made_up_choices().used[0].picked(PickedFor::NewSessionsToo);
        picked.profile.model.id = "example-advisor".to_owned();
        let (granted, setting) = (["DEPLOY_KEY".to_owned()], SandboxSetting::Os);
        let advised = |has_cost_cap| Advised {
            setting,
            granted: &granted,
            has_cost_cap,
        };
        let save = |picked: &Picked, policy: &Policy, has_cost_cap| {
            let advised = advised(has_cost_cap);
            save_advisor(
                picked,
                &file,
                policy,
                &advised,
                runtime.handle(),
                &SystemClock,
            )
        };
        let nothing_else = Policy::default();

        picked.profile.model.api_key_env = Some("MADE_UP_KEY_THAT_NOBODY_SETS".to_owned());
        let why = save(&picked, &nothing_else, false).unwrap_err();
        assert!(why.contains("MADE_UP_KEY_THAT_NOBODY_SETS"), "{why}");
        picked.profile.model.api_key_env = Some("DEPLOY_KEY".to_owned());
        let why = save(&picked, &nothing_else, false).unwrap_err();
        assert!(
            why.starts_with("this session grants DEPLOY_KEY to commands"),
            "{why}"
        );
        picked.profile.model.api_key_env = None;
        let why = save(&picked, &nothing_else, true).unwrap_err();
        assert!(why.contains("no prices for example-advisor"), "{why}");
        let mut own = picked.clone();
        own.profile.model.provider = Provider::Local;
        let why = save(&own, &nothing_else, false).unwrap_err();
        assert!(why.contains("runs one model at a time"), "{why}");
        assert!(!file.exists());

        // The inspector goes by another name of the same file.
        let shared = folder.join("strong.toml");
        std::fs::write(&shared, "made up").unwrap();
        std::os::unix::fs::symlink(&shared, &file).unwrap();
        let inspects = Policy {
            inspector: Some(shared.clone()),
            ..Policy::default()
        };
        let why = save(&picked, &inspects, false).unwrap_err();
        assert!(why.starts_with("the inspector goes by"), "{why}");
        assert_eq!(std::fs::read_to_string(&shared).unwrap(), "made up");
        std::fs::remove_file(&file).unwrap();

        save(&picked, &nothing_else, false).unwrap();
        let saved = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(saved.contains("example-advisor"), "{saved}");
    }
}
