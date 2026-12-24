//! The settings page's side of the user's policy file: reading it, and changing one setting in it.

use crate::adapter::{Adapter, ForSession};
use halter_core::profile::Profile;
use std::path::{Path, PathBuf};

use halter_core::clock::Clock;
use halter_core::policy::{
    ChangeOutcome, Policy, PolicyChange, PolicyError, change_policy, read_policy,
};
use halter_core::profile::ModelSettings;
use halter_core::reviewer::Fallback;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::when_asked::WhenAsked;

use crate::halter_home::{home_folder, policy_path};
use crate::model_catalog::built_in;
use crate::only_local::why_prompts_wait;
use crate::own_runtime::wait_here;
use crate::reviewer_choice::reviewer;
use crate::run::utc_day;
use crate::ui::with_home_as_tilde;

/// The user's policy file, as a session in one workspace reads it.
#[derive(Debug, Clone)]
pub(crate) struct PolicySettings {
    /// The file.
    pub(crate) file: PathBuf,
    /// The workspace, whose links are followed.
    pub(crate) workspace: PathBuf,
    home: Option<PathBuf>,
    /// What holds the commands of the open session, and so of the ones after it.
    pub(crate) sandbox: SandboxSetting,
}

impl PolicySettings {
    /// The policy file for sessions in `workspace`, whose links are followed already and whose
    /// commands `sandbox` holds, or none when Halter has no home folder.
    pub(crate) fn new(workspace: &Path, sandbox: SandboxSetting) -> Option<PolicySettings> {
        Some(PolicySettings {
            // The user's editor starts in another folder.
            file: std::path::absolute(policy_path()?).ok()?,
            workspace: workspace.to_owned(),
            home: home_folder(),
            sandbox,
        })
    }

    /// The policy file `file` for sessions in `workspace` with the user's home folder `home`.
    #[cfg(test)]
    pub(crate) fn at(file: &Path, workspace: &Path, home: &Path) -> PolicySettings {
        PolicySettings {
            file: file.to_owned(),
            workspace: workspace.to_owned(),
            home: Some(home.to_owned()),
            sandbox: SandboxSetting::Os,
        }
    }

    /// The user's home folder, or none when Halter knows of none.
    pub(crate) fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// The policy as a new session would read it now.
    pub(crate) fn read(&self) -> Result<Policy, PolicyError> {
        read_policy(Some(&self.file), &self.workspace, self.home.as_deref())
    }

    /// Makes `change`, which the user chose while the page showed the policy `shown`, and waits
    /// until the disk has it. When it can't, nothing is written, and the error says why. A
    /// reviewer is not put in charge when its profile or key would stop new sessions.
    pub(crate) fn change(
        &self,
        shown: &Policy,
        change: &PolicyChange,
        clock: &impl Clock,
    ) -> Result<ChangeOutcome, String> {
        if let PolicyChange::WhenAsked(who) = change {
            self.check_reviewer(*who, shown, clock)?;
        }
        let home = self.home.as_deref();
        let changing = change_policy(&self.file, &self.workspace, home, shown, change, clock);
        wait_here(changing)?.map_err(|error| error.to_string())
    }

    /// Does as [`PolicySettings::change`], but doesn't allow only local models while a hosted reviewer
    /// answers in the open session, which has `reviewer`, or in new ones.
    pub(crate) fn change_here(
        &self,
        shown: &Policy,
        change: &PolicyChange,
        reviewer: Option<&ModelSettings>,
        clock: &impl Clock,
    ) -> Result<ChangeOutcome, String> {
        if *change == PolicyChange::OnlyLocal(true) {
            self.check_reviewer_is_local(shown, reviewer, clock)?;
        }
        self.change(shown, change, clock)
    }

    /// Fails with the reason when a policy that allows only local models wouldn't let the reviewer
    /// answer that answers now: `of_the_session`, which the open session keeps to its end, or the one
    /// that the policy `shown` puts in charge of new ones.
    fn check_reviewer_is_local(
        &self,
        shown: &Policy,
        of_the_session: Option<&ModelSettings>,
        clock: &impl Clock,
    ) -> Result<(), String> {
        let mut only_local = shown.clone();
        only_local.only_local.by_user = true;
        if let Some(who) = shown.when_asked {
            self.check_reviewer(who, &only_local, clock)?;
        }
        let why = of_the_session.and_then(|model| why_prompts_wait(only_local.only_local, model));
        why.map_or(Ok(()), |why| {
            Err(format!(
                "this session's reviewer is no local model: {why}. Name another under [review] in \
                 the policy file, start a new session with /new and turn it on there"
            ))
        })
    }

    /// Fails with the reason when `who` can't answer in a session that goes by `policy`, or not
    /// beside the model that new sessions start with.
    fn check_reviewer(
        &self,
        who: WhenAsked,
        policy: &Policy,
        clock: &impl Clock,
    ) -> Result<(), String> {
        let today = utc_day(clock.now());
        let session = ForSession::of("of the settings page", self.sandbox);
        let beside_the_model = |mut reviewer| match self.model_of_new_sessions(&session) {
            Some(model) => model.share_with(&mut reviewer),
            None => Ok(()),
        };
        reviewer(who, policy, Fallback::Person, &today, &session, built_in)
            .and_then(beside_the_model)
            .map_err(|outcome| outcome.status_and_last_line().1)
    }

    /// The model that the user's profile gives new sessions, or none when it can't be set up. Those
    /// then say why themselves.
    fn model_of_new_sessions(&self, session: &ForSession<'_>) -> Option<Adapter> {
        let text = std::fs::read_to_string(self.file.with_file_name("profile.toml")).ok()?;
        let profile = Profile::from_toml(&text).ok()?;
        Adapter::new(&profile.model, session).ok()
    }

    /// The file that the policy file leads to, when it is a link, with the home folder written
    /// as `~`.
    pub(crate) fn leads_to(&self) -> Option<String> {
        let is_link = std::fs::symlink_metadata(&self.file).is_ok_and(|file| file.is_symlink());
        let target = is_link.then(|| std::fs::canonicalize(&self.file).ok())?;
        target.map(|path| with_home_as_tilde(&path, self.home.as_deref()))
    }
}

/// Writes `choice`, which the user made in answer to a question, into their policy file, and says
/// what came of it.
pub(crate) fn keep_answer(
    settings: Option<&PolicySettings>,
    choice: &PolicyChange,
    clock: &impl Clock,
) -> String {
    let written = match settings {
        None => Err("neither HALTER_HOME nor HOME is set".to_owned()),
        Some(settings) => settings
            .read()
            .map_err(|error| error.to_string())
            .and_then(|shown| settings.change(&shown, choice, clock)),
    };
    match written {
        // A file that has it already, such as from another Halter, is as good.
        Ok(ChangeOutcome::Written(_) | ChangeOutcome::NotWritten(_)) => {
            "Your answer is saved to policy.toml, so new sessions don't ask.".to_owned()
        }
        Err(why) => format!("Your answer holds in this session only. It was not saved: {why}."),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use halter_core::clock::SystemClock;

    use super::*;

    #[test]
    fn only_local_models_are_not_asked_for_while_a_hosted_reviewer_answers() {
        let folder =
            std::env::temp_dir().join(format!("halter-local-reviewer-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let settings = PolicySettings {
            file: folder.join("policy.toml"),
            workspace: folder.join("project"),
            home: Some(folder.clone()),
            sandbox: SandboxSetting::Os,
        };
        fs::write(&settings.file, "[review]\nprofile = \"~/reviewer.toml\"\n").unwrap();
        let mut hosted = crate::model_choices::new_profile();
        hosted.model.id = "example-hosted".to_owned();
        fs::write(
            folder.join("reviewer.toml"),
            toml::to_string(&hosted).unwrap(),
        )
        .unwrap();
        let shown = settings.read().unwrap();
        let mut by_file = shown.clone();
        by_file.when_asked = Some(WhenAsked::Review);

        let change = |shown, on, session| {
            let change = PolicyChange::OnlyLocal(on);
            settings.change_here(shown, &change, session, &SystemClock)
        };
        let answers = [
            change(&shown, true, Some(&hosted.model)),
            change(&by_file, true, None),
        ];
        let nobody = change(&shown, true, None);
        let shown = settings.read().unwrap();
        let off = change(&shown, false, Some(&hosted.model));

        fs::remove_dir_all(&folder).unwrap();
        for answer in answers {
            let why = answer.unwrap_err();
            assert!(why.contains("reviewer"), "{why}");
            assert!(why.contains("example-hosted runs elsewhere"), "{why}");
        }
        assert!(
            matches!(nobody, Ok(ChangeOutcome::Written(_))),
            "{nobody:?}"
        );
        assert!(matches!(off, Ok(ChangeOutcome::Written(_))), "{off:?}");
    }

    #[test]
    fn a_reviewer_that_would_stop_new_sessions_is_not_put_in_charge() {
        let folder =
            std::env::temp_dir().join(format!("halter-policy-settings-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let settings = PolicySettings {
            file: folder.join("policy.toml"),
            workspace: folder.join("project"),
            home: Some(folder.clone()),
            sandbox: SandboxSetting::Os,
        };
        let text = "[review]\nprofile = \"~/missing.toml\"\n";
        fs::write(&settings.file, text).unwrap();
        let shown = settings.read().unwrap();

        let review = PolicyChange::WhenAsked(WhenAsked::Review);
        let refused = settings.change(&shown, &review, &SystemClock);
        let kept = fs::read_to_string(&settings.file).unwrap();
        let refuse = PolicyChange::WhenAsked(WhenAsked::Refuse);
        let changed = settings.change(&shown, &refuse, &SystemClock);

        fs::remove_dir_all(&folder).unwrap();
        let why = refused.unwrap_err();
        assert!(why.contains("the reviewer: "), "{why}");
        assert!(why.contains("missing.toml"), "{why}");
        assert_eq!(kept, text);
        assert!(
            matches!(changed, Ok(ChangeOutcome::Written(_))),
            "{changed:?}"
        );
    }

    #[test]
    fn a_reviewer_whose_key_the_next_sessions_can_t_use_is_not_put_in_charge() {
        let folder =
            std::env::temp_dir().join(format!("halter-policy-reviewer-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let settings = PolicySettings {
            file: folder.join("policy.toml"),
            workspace: folder.join("project"),
            home: Some(folder.clone()),
            sandbox: SandboxSetting::Outside,
        };
        let profile = "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\n\
                       id = \"example-1\"\nbase_url = \"https://a.example/v1\"\n\
                       api_key_env = \"HALTER_TEST_KEY_NOBODY_SETS\"\n";
        fs::write(folder.join("reviewer.toml"), profile).unwrap();
        fs::write(&settings.file, "[review]\nprofile = \"~/reviewer.toml\"\n").unwrap();
        let shown = settings.read().unwrap();

        let review = PolicyChange::WhenAsked(WhenAsked::Review);
        let refused = settings.change(&shown, &review, &SystemClock);

        fs::remove_dir_all(&folder).unwrap();
        // With the sandbox outside no stored key is looked for, so none is spoken of.
        assert_eq!(
            refused.unwrap_err(),
            "the reviewer: the profile's key variable HALTER_TEST_KEY_NOBODY_SETS is not set"
        );
    }

    #[test]
    fn a_policy_file_that_is_a_link_names_the_file_it_leads_to() {
        let folder =
            std::env::temp_dir().join(format!("halter-policy-link-{}", std::process::id()));
        fs::create_dir_all(folder.join("dotfiles")).unwrap();
        // The temporary folder may itself be a link.
        let home = fs::canonicalize(&folder).unwrap();
        let settings = PolicySettings {
            file: home.join("policy.toml"),
            workspace: home.join("project"),
            home: Some(home.clone()),
            sandbox: SandboxSetting::Os,
        };
        fs::write(&settings.file, "").unwrap();
        let of_a_file = settings.leads_to();
        fs::rename(&settings.file, home.join("dotfiles/halter.toml")).unwrap();
        std::os::unix::fs::symlink("dotfiles/halter.toml", &settings.file).unwrap();
        let of_a_link = settings.leads_to();

        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(of_a_file, None);
        assert_eq!(of_a_link.as_deref(), Some("~/dotfiles/halter.toml"));
    }
}
