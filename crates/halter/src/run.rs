//! `halter run`: starts a new session on a prompt and drives it until the prompt ends.

use crate::local_run::fill_local;
use halter_core::model::Provider;
use std::path::Path;

use halter_core::clock::{Clock, SystemClock};
use halter_core::manifest::ProfileDefaults;
use halter_core::person_at::PersonAt;
use halter_core::profile::Profile;
use halter_core::session::{SessionSetup, start};
use jiff::Timestamp;
use uuid::Uuid;

use crate::adapter::{Adapter, ForSession};
use crate::checkpoint_setup::{checkpoint_setup, warn_of_no_checkpoints};
use crate::credentials::Credentials;
use crate::drive::run_session;
use crate::environment_names::environment_names;
use crate::exit::Outcome;
use crate::extensions_setup::extensions_setup;
use crate::gate_environment::gate_environment;
use crate::halter_home::sessions_dir;
use crate::model_catalog::{self, ProviderList, Wanted};
use crate::new_session::added_tools;
use crate::only_local::check_is_local;
use crate::os_sandbox::{
    SandboxPlaces, checked_sandbox, clear_left_stand_ins, remove_session_temp, workspace_access,
};
use crate::policy_file::check_policy;
use crate::price_list;
use crate::prompt_text::read_prompt;
use halter_core::credential_files::{MOST_ENTRIES_SEARCHED, find as find_credential_files};

use crate::credential_warning::warn_of_credential_files;
use crate::grant_warning::warn_of_grants;
use crate::reviewer_choice::{fallback, hidden_keys, reviewer, warn_about_reviewer};
use crate::sandbox_choice::{sandbox_setting, warn_of_unapplied_settings};
use crate::skills_setup::{FoundAndApproved, sandbox_with, skills_in};
use crate::start_warnings::warn_before_the_start;
use crate::web_search_setup::AskingAboutSearch;
use crate::when_asked_choice::{about_who_answers, warn_of_allow, when_asked_setting};
use crate::{RunArgs, build_info};

/// Runs a new session's first prompt, and says how it ended.
pub(crate) fn run(args: RunArgs) -> Outcome {
    match try_run(args) {
        Ok(outcome) | Err(outcome) => outcome,
    }
}

fn try_run(args: RunArgs) -> Result<Outcome, Outcome> {
    let prompt = read_prompt(&args.prompt)?;
    clear_left_stand_ins(&args.workspace);
    let policy = check_policy(&args.workspace)?;
    let sandbox = sandbox_setting(args.sandbox, &policy)?;
    let now = SystemClock.now();
    let (profile, profile_defaults) = profile(
        &args.profile,
        args.model,
        args.base_url,
        &utc_day(now),
        Wanted::in_a_session(sandbox),
        |provider| price_list::newest_in_home(provider, now),
    )?;
    check_is_local(policy.only_local, &profile.model)?;
    // A version 7 id starts with the time, so session folders list in the order they began.
    let session_id = Uuid::now_v7().to_string();
    let session = ForSession::of(&session_id, sandbox);
    let model = Adapter::new(&profile.model, &session).map_err(Outcome::CannotRun)?;
    warn_of_unapplied_settings(sandbox, &policy);
    let when_asked = when_asked_setting(args.who_answers.given(), &policy, &PersonAt::Nowhere)?;
    warn_of_allow(when_asked, sandbox);
    let about = about_who_answers(args.who_answers.given(), &policy, &PersonAt::Nowhere);
    warn_before_the_start(about.as_slice());
    let mut reviewer = reviewer(
        when_asked,
        &policy,
        fallback(args.who_answers.given(), &PersonAt::Nowhere),
        &utc_day(now),
        &session,
        |provider| price_list::newest_in_home(provider, now),
    )?;
    model.share_with(&mut reviewer)?;
    warn_about_reviewer(reviewer.as_ref(), &profile.model.id);
    let sessions_dir = sessions_dir(args.common.session_dir).map_err(Outcome::CannotRun)?;
    let workspace = args.workspace.canonicalize().unwrap_or(args.workspace);
    let skills = FoundAndApproved::in_workspace(&workspace, &policy);
    let credentials = Credentials::of_this_user();
    let places = SandboxPlaces {
        workspace: &workspace,
        sessions_dir: &sessions_dir,
        session_id: &session_id,
        profile: &args.profile,
        workspace_access: workspace_access(args.read_only),
        may_have_skills: skills.any_approved(),
        may_have_pages: false,
        credentials: &credentials,
    };
    let hidden_env = hidden_keys(profile.model.api_key_env.iter().cloned().collect(), &policy);
    let os_sandbox = checked_sandbox(sandbox, &places, &policy, &hidden_env, &args.grant)?;
    let added = added_tools(
        &policy,
        &places,
        os_sandbox.as_ref(),
        AskingAboutSearch::NotPossible,
        &PersonAt::Nowhere,
    )?;
    let credential_files = find_credential_files(&workspace, MOST_ENTRIES_SEARCHED);
    warn_of_credential_files(&credential_files, &workspace, &policy, sandbox);
    if let Some(sandbox) = &os_sandbox {
        warn_of_grants(sandbox.grants());
    }
    let in_sandbox = os_sandbox.as_ref();
    let (checkpoints, no_checkpoints) =
        checkpoint_setup(args.no_checkpoints, &policy, &workspace, in_sandbox);
    warn_of_no_checkpoints(no_checkpoints);
    let (extensions, about_extensions) =
        extensions_setup(&workspace, &skills, in_sandbox, &sessions_dir, &session_id);
    warn_before_the_start(&about_extensions);
    warn_before_the_start(&added.notices);
    let caps = &args.common.caps;
    let setup = SessionSetup {
        limits: caps.limits(&profile.model, &policy, &PersonAt::Nowhere),
        profile,
        workspace,
        sessions_dir,
        halter: build_info(),
        session_id: session_id.clone(),
        clock: SystemClock,
        profile_defaults,
        sandbox,
        when_asked,
        policy,
        environment_names: environment_names(),
        gate_environment: gate_environment(),
        os_sandbox: sandbox_with(skills_in(extensions.as_ref()), os_sandbox),
        credential_files,
        checkpoints,
        extensions: added.listed_in(extensions),
        added_tools: added.tools,
        hooks: added.hooks,
        person: PersonAt::Nowhere,
        job_tool: true,
        check: args.common.check,
    };
    let folder = setup.sessions_dir.clone();
    let start = || start(setup, prompt, model, reviewer);
    let outcome = run_session(start, args.common.output, Vec::new());
    remove_session_temp(&folder, &session_id);
    Ok(outcome)
}

/// Reads the profile, applies the flags that replace its values and fills what of `wanted` it
/// leaves out from the list of models `list_for` gives for its provider, as of
/// `today` (`YYYY-MM-DD`), with what it filled for the record. The session checks the result
/// again before it starts.
pub(crate) fn profile(
    path: &Path,
    model: Option<String>,
    base_url: Option<String>,
    today: &str,
    wanted: Wanted,
    list_for: impl FnOnce(&'static str) -> ProviderList,
) -> Result<(Profile, Option<ProfileDefaults>), Outcome> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        Outcome::CannotRun(format!(
            "cannot read the profile {}: {error}",
            path.display()
        ))
    })?;
    let mut profile = Profile::from_toml(&text)
        .map_err(|error| Outcome::CannotRun(format!("{}: {error}", path.display())))?;
    if let Some(model) = model {
        profile.model.id = model;
    }
    if let Some(base_url) = base_url {
        let before = crate::stored_keys::address(&profile.model);
        profile.model.base_url = Some(base_url);
        if profile.model.key.is_some() && crate::stored_keys::address(&profile.model) != before {
            return Err(Outcome::CannotRun(
                "--base-url changes the address of a named API key. Choose a profile for that address instead.".to_owned(),
            ));
        }
    }
    if profile.model.provider == Provider::Local {
        fill_local(&mut profile);
    }
    // A start that needs no price waits for no download, unless the model is a new one.
    let mut defaults = model_catalog::fill_pictures_from_built_in(&mut profile, today, wanted);
    if let Some(provider) = model_catalog::provider_to_ask(&profile, wanted) {
        let list = list_for(provider);
        defaults = model_catalog::fill_from(&mut profile, &list, today, wanted);
    }
    profile
        .check()
        .map_err(|error| Outcome::CannotRun(error.to_string()))?;
    Ok((profile, defaults))
}

/// The day `now` falls on in UTC, as `YYYY-MM-DD`.
pub(crate) fn utc_day(now: Timestamp) -> String {
    now.strftime("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `text` as a profile in a fresh file named after `name`, and reads it as on
    /// 16 December 2026.
    fn read(name: &str, text: &str) -> (Profile, Option<ProfileDefaults>) {
        let path = std::env::temp_dir().join(format!("halter-run-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        let read = profile(
            &path,
            None,
            None,
            "2026-12-16",
            Wanted::PricesAndWindow,
            model_catalog::built_in,
        );
        std::fs::remove_file(&path).unwrap();
        read.unwrap()
    }

    const CLAUDE: &str = "schema_version = 1\n[model]\nprovider = \"anthropic\"\n\
                          id = \"claude-opus-5-5\"\napi_key_env = \"EXAMPLE_API_KEY\"\neffort = \"high\"\n";

    #[test]
    fn a_profile_with_only_the_model_gets_its_prices_and_window_from_the_catalog() {
        let (profile, defaults) = read("bare", CLAUDE);

        let prices = profile.price_usd_per_million_tokens.unwrap();
        assert_eq!((prices.input, prices.output), (4.0, 20.0));
        assert_eq!(profile.model.window_tokens, Some(1_000_000));
        let defaults = defaults.unwrap();
        assert_eq!(defaults.catalog_date, "2026-12-16");
        assert_eq!(
            defaults.filled,
            ["price_usd_per_million_tokens", "model.window_tokens"]
        );
    }

    #[test]
    fn prices_the_profile_gives_are_kept() {
        let text = format!(
            "{CLAUDE}[price_usd_per_million_tokens]\n\
             input = 1.0\noutput = 2.0\ncache_read = 0.1\ncache_write = 1.5\n"
        );
        let (profile, defaults) = read("priced", &text);

        assert_eq!(profile.price_usd_per_million_tokens.unwrap().input, 1.0);
        assert_eq!(defaults.unwrap().filled, ["model.window_tokens"]);
    }

    /// Reads a profile that gives everything but whether its model `id` reads pictures, and says
    /// for which providers it asked for a list.
    fn asked_for(name: &str, id: &str) -> (Option<bool>, Vec<&'static str>) {
        let text = format!(
            "{}window_tokens = 200000\n[price_usd_per_million_tokens]\n\
             input = 1.0\noutput = 2.0\ncache_read = 0.1\ncache_write = 1.5\n",
            CLAUDE.replace("claude-opus-5-5", id)
        );
        let path = std::env::temp_dir().join(format!("halter-run-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        let mut asked = Vec::new();
        let list = |provider| {
            asked.push(provider);
            model_catalog::built_in(provider)
        };
        let read = profile(&path, None, None, "2026-12-16", Wanted::PicturesToo, list);
        std::fs::remove_file(&path).unwrap();
        (read.unwrap().0.model.reads_pictures, asked)
    }

    #[test]
    fn a_list_is_downloaded_for_pictures_alone_only_for_a_model_halter_does_not_know() {
        assert_eq!(asked_for("known", "claude-opus-5-5"), (Some(true), vec![]));
        assert_eq!(asked_for("new", "claude-new"), (None, vec!["anthropic"]));
    }

    #[test]
    fn the_day_is_the_utc_one() {
        let now: Timestamp = "2026-12-16T23:30:00-08:00".parse().unwrap();
        assert_eq!(utc_day(now), "2026-12-17");
    }
}
