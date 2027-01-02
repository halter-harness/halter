//! Changes the model of a session, which is closed and opened again for it.

use halter_core::model::Provider;
use std::path::Path;

use halter_core::changed_profile::ChangedProfile;
use halter_core::clock::{Clock, SystemClock};
use halter_core::event::{Entry, FIRST_VERSION_WITH_CHECKPOINTS, Line, SessionChange};
use halter_core::manifest::Manifest;
use halter_core::more_tools::manifest_now;
use halter_core::profile::{ModelSettings, Profile};
use halter_core::record::read_lines;
use halter_core::resume::StoppedSession;
use halter_core::session::SessionError;
use jiff::Timestamp;

use crate::adapter::{Adapter, ForSession};
use crate::additions::on_trial;
use crate::credentials::Credentials;
use crate::exit::Outcome;
use crate::granted_keys::GrantedKeys;
use crate::local_run::fill_local;
use crate::model_catalog::{Wanted, fill_from, provider_to_ask};
use crate::model_choices::is_one_model;
use crate::only_local::check_is_local;
use crate::price_list;
use crate::resume::recorded_sandbox;
use crate::run::utc_day;
use crate::sandbox_choice::setting_of;
use crate::when_asked_choice::WhoAnswers;

/// How Halter opens the session again after the change.
pub(crate) struct OpensWith<'a> {
    /// The names of the credentials its commands get.
    pub(crate) granted: &'a GrantedKeys,
    /// The flag `--when-asked`.
    pub(crate) when_asked: Option<WhoAnswers>,
    /// Whether the session has a cost cap, which needs prices.
    pub(crate) has_cost_cap: bool,
}

/// Checks that the open session `session_id` can change to the model of `to`, and returns the
/// change with what the newest catalog says of the model. On the same model and address, effort
/// and the credential selector can change without refitting the conversation.
///
/// It can take seconds. The session itself stays as it is, and when this fails nothing is left
/// behind.
pub(crate) fn check_change(
    to: &Profile,
    sessions_dir: &Path,
    session_id: &str,
    opens_with: &OpensWith,
) -> Result<ChangedProfile, Outcome> {
    let mut lines = read_lines(sessions_dir, session_id).map_err(SessionError::from)?;
    let Some(manifest) = manifest_now(&lines) else {
        return Err(Outcome::Bug("an open session has no first line".to_owned()));
    };
    let now = SystemClock.now();
    let change = filled(to, &manifest, now);
    if let Some(why) = why_not(&change.settings, &manifest, opens_with.has_cost_cap) {
        return Err(Outcome::CannotRun(why));
    }
    // As the record will be, so that the trial's sandbox hides the new model's key too.
    lines.extend(line_of(&change, &lines, now));
    let (granted, when_asked) = (opens_with.granted, opens_with.when_asked);
    on_trial(
        &manifest,
        &lines,
        sessions_dir,
        granted,
        &Credentials::of_this_user(),
        when_asked,
        |policy, sandbox, reviewer| {
            check_is_local(policy.only_local, &change.settings.model)?;
            let session = ForSession::of(session_id, setting_of(sandbox));
            Adapter::new(&change.settings.model, &session)
                .map_err(Outcome::CannotRun)?
                .share_with(reviewer)
        },
    )?;
    Ok(change)
}

/// Why the session of `manifest` can't go on with the profile `to`, or none when it can.
fn why_not(to: &Profile, manifest: &Manifest, has_cost_cap: bool) -> Option<String> {
    if manifest.schema_version < FIRST_VERSION_WITH_CHECKPOINTS {
        return Some(
            "an older Halter began this session, and it keeps its model. /new starts one that can \
             change it"
                .to_owned(),
        );
    }
    if let Err(error) = to.check() {
        return Some(error.to_string());
    }
    has_cost_cap.then(|| no_prices_for_the_cap(to)).flatten()
}

/// Why a session with a cost cap can't use the profile `to`, or none when it has prices.
pub(crate) fn no_prices_for_the_cap(to: &Profile) -> Option<String> {
    to.price_usd_per_million_tokens.is_none().then(|| {
        format!(
            "this session has a cost cap, and Halter has no prices for {}",
            to.model.id
        )
    })
}

/// What to say of a `change` that leaves the model `before` in place, or none for another model,
/// which the conversation itself says.
pub(crate) fn words_on_the_same_model(
    change: &ChangedProfile,
    before: &ModelSettings,
) -> Option<String> {
    let now = &change.settings.model;
    if !is_one_model(now, before) {
        return None;
    }
    if now.key != before.key || now.api_key_env != before.api_key_env {
        let source = now.key.as_deref().or(now.api_key_env.as_deref());
        return Some(source.map_or_else(
            || "This session changed its API key source.".to_owned(),
            |source| format!("This session uses the API key {source} now."),
        ));
    }
    let effort = now.effort?;
    Some(format!("The reasoning effort is {} now.", effort.name()))
}

/// Writes `change` into the record of the session `session_id`, which has closed. It is there
/// for good when this returns, and a failure leaves the session on its model.
pub(crate) fn make_change(
    change: &ChangedProfile,
    sessions_dir: &Path,
    session_id: &str,
) -> Result<(), Outcome> {
    let mut stopped = StoppedSession::open(sessions_dir, session_id)?;
    stopped.change_profile(change, SystemClock.now())?;
    Ok(())
}

/// The change to `to` for the session that goes by `manifest`.
fn filled(to: &Profile, manifest: &Manifest, now: Timestamp) -> ChangedProfile {
    let mut settings = to.clone();
    if is_one_model(&to.model, &manifest.profile.model)
        && crate::stored_keys::address(&to.model)
            == crate::stored_keys::address(&manifest.profile.model)
    {
        settings.clone_from(&manifest.profile);
        settings.model.effort = to.model.effort;
        settings.model.key.clone_from(&to.model.key);
        settings.model.api_key_env.clone_from(&to.model.api_key_env);
        return ChangedProfile::new(settings, manifest.profile_defaults.clone());
    }
    if settings.model.provider == Provider::Local {
        fill_local(&mut settings);
    }
    let wanted = Wanted::in_a_session(recorded_sandbox(manifest));
    let defaults = provider_to_ask(&settings, wanted).and_then(|provider| {
        let list = price_list::newest_in_home(provider, now);
        fill_from(&mut settings, &list, &utc_day(now), wanted)
    });
    ChangedProfile::new(settings, defaults)
}

/// The line of the record that `change` would be after `lines`.
fn line_of(change: &ChangedProfile, lines: &[Line], now: Timestamp) -> Option<Line> {
    let last = lines.last()?;
    let change = SessionChange {
        profile: Some(Box::new(change.clone())),
        ..SessionChange::default()
    };
    Some(Line {
        seq: last.seq + 1,
        parent: Some(last.seq),
        ts: now,
        entry: Entry::SessionChanged(Box::new(change)),
    })
}

#[cfg(test)]
mod tests {
    use halter_core::changed_profile::key_variables;
    use halter_core::model::Effort;

    use super::*;

    const RECORD: &str = include_str!("../../halter-core/tests/fixtures/record.jsonl");

    fn lines() -> Vec<Line> {
        let first = RECORD.lines().next().unwrap();
        vec![serde_json::from_str(first).unwrap()]
    }

    fn manifest() -> Manifest {
        manifest_now(&lines()).unwrap()
    }

    fn at_noon() -> Timestamp {
        "2026-12-22T12:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_session_with_no_place_for_a_change_or_a_cap_it_cannot_keep_stays_on_its_model() {
        let mut manifest = manifest();
        let mut to = manifest.profile.clone();
        assert_eq!(why_not(&to, &manifest, true), None);

        to.price_usd_per_million_tokens = None;
        assert_eq!(why_not(&to, &manifest, false), None);
        let why = why_not(&to, &manifest, true).unwrap();
        assert!(why.contains("no prices for example-model-1"), "{why}");

        to.model.max_output_tokens = 0;
        assert!(why_not(&to, &manifest, false).is_some());

        to.clone_from(&manifest.profile);
        manifest.schema_version = FIRST_VERSION_WITH_CHECKPOINTS - 1;
        let why = why_not(&to, &manifest, false).unwrap();
        assert!(why.contains("older Halter"), "{why}");
    }

    #[test]
    fn another_effort_of_the_same_model_changes_nothing_else() {
        let mut manifest = manifest();
        manifest.profile.model.window_tokens = Some(100_000);
        let mut to = manifest.profile.clone();
        to.model.base_url = Some("http://localhost:8080/v1".to_owned());
        to.model.window_tokens = None;
        to.price_usd_per_million_tokens = None;
        to.model.effort = Some(Effort::Low);

        let change = filled(&to, &manifest, at_noon());

        let mut wanted = manifest.profile.clone();
        wanted.model.effort = Some(Effort::Low);
        assert_eq!(change.settings, wanted);
        let words = words_on_the_same_model(&change, &manifest.profile.model);
        assert_eq!(words.as_deref(), Some("The reasoning effort is low now."));
    }

    #[test]
    fn selecting_a_stored_account_replaces_the_variable_without_changing_the_model() {
        let mut manifest = manifest();
        manifest.profile.model.api_key_env = Some("EXAMPLE_API_KEY".to_owned());
        let mut to = manifest.profile.clone();
        to.model.api_key_env = None;
        to.model.key = Some("work".to_owned());
        let change = filled(&to, &manifest, at_noon());
        assert_eq!(change.settings, to);
        change.settings.check().unwrap();
        assert_eq!(
            words_on_the_same_model(&change, &manifest.profile.model).as_deref(),
            Some("This session uses the API key work now.")
        );
    }

    #[test]
    fn a_change_of_model_says_nothing_of_its_effort() {
        let manifest = manifest();
        let mut to = manifest.profile.clone();
        "example-model-2".clone_into(&mut to.model.id);
        let change = filled(&to, &manifest, at_noon());
        assert_eq!(change.settings, to);
        assert_eq!(
            words_on_the_same_model(&change, &manifest.profile.model),
            None
        );
    }

    #[test]
    fn a_change_to_a_model_that_halter_runs_costs_nothing_and_keeps_a_cap() {
        let manifest = manifest();
        let text = format!(
            "schema_version = 1\n[model]\nprovider = \"local\"\nid = \"example-8b\"\n\
             file_sha256 = \"{}\"\nwindow_tokens = 65536\n",
            "a".repeat(64)
        );
        let to = Profile::from_toml(&text).unwrap();
        let change = filled(&to, &manifest, at_noon()).settings;
        assert_eq!(why_not(&change, &manifest, true), None);
        assert_eq!(change.price_usd_per_million_tokens.unwrap().output, 0.0);
        assert_eq!(change.model.reads_pictures, Some(false));
    }

    #[test]
    fn the_trial_hides_the_key_of_the_new_model_too() {
        let mut lines = lines();
        let mut to = manifest().profile;
        to.model.api_key_env = Some("OTHER_API_KEY".to_owned());
        let change = ChangedProfile::new(to, None);
        let line = line_of(&change, &lines, at_noon()).unwrap();
        assert_eq!((line.seq, line.parent), (1, Some(0)));
        lines.push(line);
        assert_eq!(key_variables(&lines), ["EXAMPLE_API_KEY", "OTHER_API_KEY"]);
    }
}
