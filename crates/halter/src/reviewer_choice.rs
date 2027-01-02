//! The reviewer a session set to `review` asks: read from the profile the user's policy names,
//! with who answers in its place.

use std::path::Path;

use halter_core::manifest::ProfileDefaults;
use halter_core::person_at::PersonAt;
use halter_core::policy::{OnlyLocal, Policy, ReviewSettings};
use halter_core::profile::Profile;
use halter_core::reviewer::{Fallback, Reviewer};
use halter_core::used_words::WordsCount;
use halter_core::when_asked::WhenAsked;
use jiff::Timestamp;

use crate::adapter::{Adapter, ForSession};
use crate::exit::Outcome;
use crate::model_catalog::{ProviderList, Wanted};
use crate::only_local::check_is_local;
use crate::policy_profiles::policy_profiles;
use crate::price_list;
use crate::run::{profile, utc_day};
use crate::when_asked_choice::{NobodyThere, WhenAskedChoice, WhoAnswers};

/// Said when the reviewer is the session's own model.
pub(crate) const SAME_MODEL_WARNING: &str = "the reviewer is the model the session \
runs on; a reviewer at least as strong, from another family, catches more";

/// The warning that the reviewer is sent script files, which may be at another provider.
pub(crate) const FILES_SENT_WARNING: &str = "the reviewer is sent the whole text of \
the script files a questioned command runs, up to 64 KiB, at its own provider; send_files = \
false under [review] in the policy file stops that";

/// Who answers a question the reviewer gives no answer to: the refuse setting when the flag
/// says `review,refuse` or `--nobody-there refuse`, or an editor runs the session, else the person, at the terminal or later.
pub(crate) fn fallback(flag: Option<WhoAnswers>, person: &PersonAt) -> Fallback {
    match (flag, person) {
        (
            Some(
                WhoAnswers::WhenAsked(WhenAskedChoice::ReviewRefuse)
                | WhoAnswers::Mode(_, NobodyThere::Refuse),
            ),
            _,
        )
        | (_, PersonAt::Editor(_) | PersonAt::PerhapsEditor(_)) => Fallback::Refuse,
        (_, PersonAt::Terminal) => Fallback::Person,
        (_, PersonAt::Nowhere) => Fallback::Wait,
    }
}

/// How often the user's words back an allow of the reviewer: once for what can't be undone in the
/// mode `allow`, and every time where the older setting named it.
pub(crate) fn words_count(flag: Option<WhoAnswers>) -> WordsCount {
    match flag {
        Some(WhoAnswers::Mode(..)) => WordsCount::Once,
        Some(WhoAnswers::WhenAsked(_)) | None => WordsCount::Always,
    }
}

/// The reviewer for a session set to `when_asked`, or none for any setting but `review`. Reads
/// the profile the policy's `[review]` table names, fills its prices from `list_for` as of
/// `today`, and sets up its adapter for `session` with its own key. Fails when the policy names no
/// reviewer, or its profile or key can't be read, so the session doesn't start.
pub(crate) fn reviewer(
    when_asked: WhenAsked,
    policy: &Policy,
    fallback: Fallback,
    today: &str,
    session: &ForSession<'_>,
    list_for: impl FnOnce(&'static str) -> ProviderList,
) -> Result<Option<Reviewer<Adapter>>, Outcome> {
    match when_asked {
        WhenAsked::Review => {}
        WhenAsked::Ask
        | WhenAsked::Wait
        | WhenAsked::Refuse
        | WhenAsked::Allow
        | WhenAsked::Bypass => return Ok(None),
    }
    let Some(review) = &policy.review else {
        return Err(Outcome::CannotRun(
            "the review setting needs a reviewer: name its profile under [review] in the \
             policy file"
                .to_owned(),
        ));
    };
    named_reviewer(
        review,
        policy.only_local,
        fallback,
        today,
        session,
        list_for,
    )
    .map(Some)
}

/// The reviewer whose profile `review` names, set up as [`reviewer`] sets one up.
fn named_reviewer(
    review: &ReviewSettings,
    only_local: OnlyLocal,
    fallback: Fallback,
    today: &str,
    session: &ForSession<'_>,
    list_for: impl FnOnce(&'static str) -> ProviderList,
) -> Result<Reviewer<Adapter>, Outcome> {
    let (profile, _) = read_profile(&review.profile, today, list_for)?;
    check_is_local(only_local, &profile.model).map_err(of_the_reviewer)?;
    let model = Adapter::new(&profile.model, session)
        .map_err(|error| Outcome::CannotRun(format!("the reviewer: {error}")))?;
    Ok(Reviewer {
        model,
        profile_path: review.profile.display().to_string(),
        profile,
        fallback,
        send_files: review.send_files,
        words_count: WordsCount::Always,
    })
}

/// `reviewer`, or in its place the one that `person` can switch their session to while it runs, or why
/// there is none, as the end of a sentence. The session runs on `model`.
pub(crate) fn or_one_to_switch_to(
    reviewer: Option<Reviewer<Adapter>>,
    policy: &Policy,
    model: &Adapter,
    session: &ForSession<'_>,
    person: &PersonAt,
    now: Timestamp,
) -> Result<Reviewer<Adapter>, String> {
    if let Some(reviewer) = reviewer {
        return Ok(reviewer);
    }
    if *person != PersonAt::Terminal {
        return Err("only a person at the terminal switches the mode".to_owned());
    }
    let Some(review) = &policy.review else {
        return Err("your policy file names no reviewer model under [review]".to_owned());
    };
    let why_not = |outcome: Outcome| {
        let (_, why) = outcome.status_and_last_line();
        why.trim_end_matches('.').to_owned()
    };
    let list_for = |provider| price_list::newest_in_home(provider, now);
    let only_local = policy.only_local;
    let mut reviewer = named_reviewer(
        review,
        only_local,
        Fallback::Person,
        &utc_day(now),
        session,
        list_for,
    )
    .map_err(why_not)?;
    model.share_with_this(&mut reviewer).map_err(why_not)?;
    Ok(reviewer)
}

/// Reads the reviewer's profile as a session's profile is read, with each failure saying it
/// is the reviewer's.
fn read_profile(
    path: &Path,
    today: &str,
    list_for: impl FnOnce(&'static str) -> ProviderList,
) -> Result<(Profile, Option<ProfileDefaults>), Outcome> {
    profile(path, None, None, today, Wanted::PricesAndWindow, list_for).map_err(of_the_reviewer)
}

/// `outcome` with its text saying that it is about the reviewer.
fn of_the_reviewer(outcome: Outcome) -> Outcome {
    match outcome {
        Outcome::CannotRun(text) => Outcome::CannotRun(format!("the reviewer: {text}")),
        other => other,
    }
}

/// The warnings about `reviewer` before the first prompt: `SAME_MODEL_WARNING` when it runs on
/// `session_model`, the model id the session runs on, and `FILES_SENT_WARNING` when it is sent
/// script files.
pub(crate) fn reviewer_warnings<M>(
    reviewer: Option<&Reviewer<M>>,
    session_model: &str,
) -> Vec<String> {
    let Some(reviewer) = reviewer else {
        return Vec::new();
    };
    let mut warnings = Vec::new();
    if reviewer.profile.model.id == session_model {
        warnings.push(SAME_MODEL_WARNING.to_owned());
    }
    if reviewer.send_files {
        warnings.push(FILES_SENT_WARNING.to_owned());
    }
    warnings
}

/// Says the `reviewer_warnings` on standard error.
#[expect(
    clippy::print_stderr,
    reason = "the warnings go to the terminal before the session starts"
)]
pub(crate) fn warn_about_reviewer<M>(reviewer: Option<&Reviewer<M>>, session_model: &str) {
    for warning in reviewer_warnings(reviewer, session_model) {
        eprintln!("halter: {warning}");
    }
}

/// The key variables a sandboxed command must not see: the session's own, and the keys of the
/// reviewer, the advisor and the inspector the policy names, whichever setting the session runs with
/// and whether or not the advisor is on. A profile that can't be read names no key here; a session set
/// to `review` then fails to start on the reviewer's, and one with an advisor starts without it.
pub(crate) fn hidden_keys(session_keys: Vec<String>, policy: &Policy) -> Vec<String> {
    let named = policy_profiles(policy).into_iter();
    let named = named.filter_map(|profile| profile.model.ok()?.api_key_env);
    session_keys.into_iter().chain(named).collect()
}

#[cfg(test)]
mod tests {
    use halter_core::sandbox_setting::SandboxSetting;
    use std::path::PathBuf;

    use halter_core::policy::AdvisorSettings;

    use super::*;
    use crate::model_catalog;
    use crate::when_asked_choice::Mode;

    /// A reviewer profile in a fresh file named after `name`, with no key variable, since a
    /// test must not depend on the machine's environment.
    fn profile_file(name: &str, id: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "halter-reviewer-{}-{name}.toml",
            std::process::id()
        ));
        std::fs::write(
            &path,
            format!(
                "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\nid = \"{id}\"\n\
                 base_url = \"http://localhost:8081/v1\"\n"
            ),
        )
        .unwrap();
        path
    }

    fn policy_naming(profile: Option<PathBuf>) -> Policy {
        Policy {
            review: profile.map(|profile| ReviewSettings {
                profile,
                send_files: true,
            }),
            ..Policy::default()
        }
    }

    fn read(when_asked: WhenAsked, policy: &Policy) -> Result<Option<Reviewer<Adapter>>, Outcome> {
        reviewer(
            when_asked,
            policy,
            Fallback::Wait,
            "2026-12-17",
            &ForSession {
                id: "made-up-session",
                setting: SandboxSetting::Os,
                stored: None,
            },
            model_catalog::built_in,
        )
    }

    #[test]
    fn review_with_no_reviewer_named_does_not_start() {
        let Err(Outcome::CannotRun(text)) = read(WhenAsked::Review, &policy_naming(None)) else {
            panic!("a session set to review needs a reviewer");
        };
        assert!(text.contains("[review]"), "{text}");
    }

    #[test]
    fn a_reviewer_profile_that_cant_be_read_stops_the_session_and_says_whose_it_is() {
        let missing = std::env::temp_dir().join("halter-reviewer-no-such-profile.toml");
        let Err(Outcome::CannotRun(text)) = read(WhenAsked::Review, &policy_naming(Some(missing)))
        else {
            panic!("an unreadable reviewer profile stops the session");
        };
        assert!(
            text.starts_with("the reviewer: cannot read the profile"),
            "{text}"
        );
    }

    #[test]
    fn the_named_reviewer_is_read_only_under_review() {
        let path = profile_file("named", "example-reviewer-1");
        let policy = policy_naming(Some(path.clone()));
        let read_one = read(WhenAsked::Review, &policy);
        let none = read(WhenAsked::Wait, &policy);
        std::fs::remove_file(&path).unwrap();
        let named = read_one.ok().flatten().expect("the reviewer is read");
        assert_eq!(named.profile.model.id, "example-reviewer-1");
        assert_eq!(named.profile_path, path.display().to_string());
        assert_eq!(named.fallback, Fallback::Wait);
        assert!(matches!(none, Ok(None)));
    }

    #[test]
    fn a_person_at_the_terminal_gets_a_reviewer_to_switch_to_or_the_reason_for_none() {
        let path = profile_file("to-switch-to", "example-reviewer-1");
        let named = policy_naming(Some(path.clone()));
        let session = || ForSession {
            id: "made-up-session",
            setting: SandboxSetting::Os,
            stored: None,
        };
        let settings = crate::model_choices::new_profile().model;
        let model = Adapter::Missing(crate::held_prompts::HeldPrompts::DoesNotRun {
            model: settings.id,
            why: "it has no key".to_owned(),
        });
        let now: Timestamp = "2026-12-17T09:00:00Z".parse().unwrap();
        let ready = |policy: &Policy, person: &PersonAt| {
            or_one_to_switch_to(None, policy, &model, &session(), person, now)
        };
        let at_the_terminal = ready(&named, &PersonAt::Terminal);
        let elsewhere = ready(&named, &PersonAt::Nowhere);
        std::fs::remove_file(&path).unwrap();
        let gone = ready(&named, &PersonAt::Terminal);
        let unnamed = ready(&policy_naming(None), &PersonAt::Terminal);

        let reviewer = at_the_terminal.unwrap();
        assert_eq!(reviewer.profile.model.id, "example-reviewer-1");
        assert_eq!(reviewer.fallback, Fallback::Person);
        assert!(elsewhere.is_err(), "nobody can switch there");
        let why = gone.unwrap_err();
        assert!(why.starts_with("the reviewer: cannot read"), "{why}");
        let why = unnamed.unwrap_err();
        assert!(why.contains("[review]"), "{why}");
    }

    #[test]
    fn the_flag_review_refuse_refuses_what_the_reviewer_does_not_answer() {
        for person in [PersonAt::Terminal, PersonAt::Nowhere] {
            assert_eq!(
                fallback(
                    Some(WhoAnswers::WhenAsked(WhenAskedChoice::ReviewRefuse)),
                    &person
                ),
                Fallback::Refuse
            );
        }
        assert_eq!(
            fallback(
                Some(WhoAnswers::WhenAsked(WhenAskedChoice::Review)),
                &PersonAt::Terminal
            ),
            Fallback::Person
        );
        assert_eq!(fallback(None, &PersonAt::Nowhere), Fallback::Wait);
        let editor = PersonAt::Editor("Zed".to_owned());
        assert_eq!(fallback(None, &editor), Fallback::Refuse);
    }

    #[test]
    fn a_reviewer_on_the_sessions_model_or_sent_files_is_warned_of() {
        let path = profile_file("same", "example-model-1");
        let named = read(WhenAsked::Review, &policy_naming(Some(path.clone())));
        std::fs::remove_file(&path).unwrap();
        let mut named = named.ok().flatten();
        assert_eq!(
            reviewer_warnings(named.as_ref(), "example-model-1"),
            [SAME_MODEL_WARNING, FILES_SENT_WARNING]
        );
        assert_eq!(
            reviewer_warnings(named.as_ref(), "example-model-2"),
            [FILES_SENT_WARNING]
        );
        named.as_mut().unwrap().send_files = false;
        assert_eq!(
            reviewer_warnings(named.as_ref(), "example-model-2"),
            Vec::<&str>::new()
        );
        assert_eq!(
            reviewer_warnings::<Adapter>(None, "example-model-1"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn words_count_once_only_in_the_mode_allow() {
        let mode = WhoAnswers::Mode(Mode::Allow, NobodyThere::Wait);
        let old = WhoAnswers::WhenAsked(WhenAskedChoice::Review);
        assert_eq!(words_count(Some(mode)), WordsCount::Once);
        assert_eq!(words_count(Some(old)), WordsCount::Always);
        assert_eq!(words_count(None), WordsCount::Always);
    }

    #[test]
    fn the_policys_send_files_setting_reaches_the_reviewer() {
        let path = profile_file("kept", "example-model-1");
        let mut policy = policy_naming(Some(path.clone()));
        policy.review.as_mut().unwrap().send_files = false;
        let named = read(WhenAsked::Review, &policy);
        std::fs::remove_file(&path).unwrap();
        assert!(!named.ok().flatten().unwrap().send_files);
    }

    #[test]
    fn the_key_of_each_model_the_policy_names_is_hidden_from_commands_whatever_the_setting() {
        let path =
            std::env::temp_dir().join(format!("halter-reviewer-{}-keyed.toml", std::process::id()));
        std::fs::write(
            &path,
            "schema_version = 1\n[model]\nprovider = \"anthropic\"\nid = \"example-reviewer-1\"\n\
             api_key_env = \"EXAMPLE_REVIEWER_KEY\"\neffort = \"low\"\n",
        )
        .unwrap();
        let hidden = hidden_keys(
            vec!["EXAMPLE_SESSION_KEY".to_owned()],
            &policy_naming(Some(path.clone())),
        );
        let advisor = Policy {
            advisor: Some(AdvisorSettings {
                profile: path.clone(),
                enabled: false,
            }),
            ..Policy::default()
        };
        let hidden_of_the_advisor = hidden_keys(Vec::new(), &advisor);
        let inspector = Policy {
            inspector: Some(path.clone()),
            ..Policy::default()
        };
        let hidden_of_the_inspector = hidden_keys(Vec::new(), &inspector);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(hidden_of_the_inspector, ["EXAMPLE_REVIEWER_KEY"]);
        assert_eq!(hidden, ["EXAMPLE_SESSION_KEY", "EXAMPLE_REVIEWER_KEY"]);
        assert_eq!(hidden_of_the_advisor, ["EXAMPLE_REVIEWER_KEY"]);
        assert_eq!(
            hidden_keys(vec!["EXAMPLE_SESSION_KEY".to_owned()], &policy_naming(None)),
            ["EXAMPLE_SESSION_KEY"]
        );
    }
}
