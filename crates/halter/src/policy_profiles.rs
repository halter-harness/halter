//! The profiles that the policy file names for the models that help a session.

use std::io::ErrorKind;
use std::path::Path;

use halter_core::policy::Policy;
use halter_core::profile::{ModelSettings, Profile};

/// The model of a profile that the policy file names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PolicyProfile<'a> {
    /// What the model does, as in "reviewer".
    pub(crate) role: &'static str,
    /// The profile file.
    pub(crate) path: &'a Path,
    /// The model it names, or why that can't be read. No reason quotes a value from the file.
    pub(crate) model: Result<ModelSettings, String>,
}

/// The reviewer, the advisor and the inspector that `policy` names, whether or not the open session
/// uses them. A profile file that isn't there is left out, since it names no model.
pub(crate) fn policy_profiles(policy: &Policy) -> Vec<PolicyProfile<'_>> {
    let reviewer = policy.review.as_ref().map(|it| it.profile.as_path());
    let advisor = policy.advisor.as_ref().map(|it| it.profile.as_path());
    [
        ("reviewer", reviewer),
        ("advisor", advisor),
        ("inspector", policy.inspector.as_deref()),
    ]
    .into_iter()
    .filter_map(|(role, path)| {
        let path = path?;
        let model = profile_at(path).transpose()?.map(|profile| profile.model);
        Some(PolicyProfile { role, path, model })
    })
    .collect()
}

/// The model of the advisor that `policy` names, or why its profile can't be read. None where it names
/// no advisor, or a profile file that isn't there.
pub(crate) fn advisor_model(policy: &Policy) -> Option<Result<ModelSettings, String>> {
    let advisor = policy.advisor.as_ref()?;
    let profile = profile_at(&advisor.profile).transpose()?;
    Some(profile.map(|profile| profile.model))
}

/// The profile in the file at `path`, or none where there is no such file. Fails with the reason when
/// it can't be read, which quotes no value from it.
pub(crate) fn profile_at(path: &Path) -> Result<Option<Profile>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Profile::from_toml(&text)
            .map(Some)
            .map_err(|why| why.to_string()),
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
        Err(why) => Err(why.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use halter_core::policy::{AdvisorSettings, ReviewSettings};

    use super::*;

    #[test]
    fn a_profile_that_is_not_there_is_left_out_and_one_that_cannot_be_read_says_why() {
        let folder =
            std::env::temp_dir().join(format!("halter-policy-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let good = folder.join("good.toml");
        let text = "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\n\
                    id = \"example\"\nbase_url = \"https://models.example/v1\"\nkey = \"work\"\n";
        std::fs::write(&good, text).unwrap();
        let broken = folder.join("broken.toml");
        std::fs::write(&broken, "[model]\nkey = made-up-secret-value\n").unwrap();
        let policy = |review: &Path, advisor: &Path, inspector: &Path| Policy {
            review: Some(ReviewSettings {
                profile: review.to_owned(),
                send_files: true,
            }),
            advisor: Some(AdvisorSettings {
                profile: advisor.to_owned(),
                enabled: false,
            }),
            inspector: Some(inspector.to_owned()),
            ..Policy::default()
        };

        let named = policy(&good, &broken, &folder);
        let found = policy_profiles(&named);
        let roles: Vec<_> = found.iter().map(|it| it.role).collect();
        let gone = folder.join("gone.toml");
        let without = policy(&gone, &good, &gone);
        let left: Vec<_> = policy_profiles(&without).iter().map(|it| it.role).collect();
        let advisors = [&without, &named, &policy(&good, &gone, &good)].map(advisor_model);
        std::fs::remove_dir_all(&folder).unwrap();

        let [good, broken, gone] = advisors;
        assert_eq!(good.unwrap().unwrap().id, "example");
        assert!(broken.unwrap().is_err());
        assert_eq!(gone, None);
        assert_eq!(roles, ["reviewer", "advisor", "inspector"]);
        let model = found[0].model.as_ref().unwrap();
        assert_eq!(model.key.as_deref(), Some("work"));
        let why = found[1].model.as_ref().unwrap_err();
        assert!(!why.contains("made-up-secret-value"), "{why}");
        assert!(found[2].model.is_err(), "a folder is no profile");
        assert_eq!(left, ["advisor"]);
    }
}
