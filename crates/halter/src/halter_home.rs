//! Halter's home folder, `$HALTER_HOME` or else `~/.halter`, and the files Halter keeps there.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use halter_core::policy::USER_POLICY_FILE;

use crate::NewSessionArgs;

/// The sessions folder for this command: the flag, else `sessions` in Halter's home folder.
pub(crate) fn sessions_dir(flag: Option<PathBuf>) -> Result<PathBuf, String> {
    match flag {
        Some(folder) => Ok(folder),
        None => Ok(halter_home()
            .map_err(|unset| format!("{unset}, so give --session-dir"))?
            .join("sessions")),
    }
}

/// The profile file that this command goes by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProfilePlace {
    path: PathBuf,
    /// The flag that names the model of new sessions, or the file it stands in, when one does.
    flag: Option<&'static str>,
}

impl ProfilePlace {
    /// The place for a command with the flags `args`.
    pub(crate) fn of(args: &NewSessionArgs) -> Result<ProfilePlace, String> {
        let flags = [
            ("--profile", args.profile.is_some()),
            ("--model", args.model.is_some()),
            ("--base-url", args.base_url.is_some()),
        ];
        Ok(ProfilePlace {
            path: profile_path(args.profile.clone())?,
            flag: flags
                .into_iter()
                .find_map(|(flag, is_given)| is_given.then_some(flag)),
        })
    }

    /// The place for a command that takes none of those flags.
    pub(crate) fn without_flags() -> Result<ProfilePlace, String> {
        Ok(ProfilePlace {
            path: profile_path(None)?,
            flag: None,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The flag that decides the model of new sessions, whatever the file says.
    pub(crate) fn flag(&self) -> Option<&'static str> {
        self.flag
    }

    /// The file that a change of the model is saved to, or none where a flag decides it.
    pub(crate) fn saves_to(&self) -> Option<&Path> {
        self.flag.is_none().then_some(self.path.as_path())
    }
}

/// The profile for this command: the flag, else `profile.toml` in Halter's home folder.
pub(crate) fn profile_path(flag: Option<PathBuf>) -> Result<PathBuf, String> {
    match flag {
        Some(file) => Ok(file),
        None => Ok(halter_home()
            .map_err(|unset| format!("{unset}, so give --profile"))?
            .join("profile.toml")),
    }
}

/// The profile of the advisor that the user picks in the terminal UI: `advisor.toml` in Halter's home
/// folder. The path is absolute, since the policy file names it.
pub(crate) fn advisor_path() -> Result<PathBuf, String> {
    std::path::absolute(halter_home()?.join("advisor.toml")).map_err(|why| why.to_string())
}

/// Where the terminal UI keeps the look the user chose: `ui.toml` in Halter's home folder.
pub(crate) fn ui_settings_path() -> Result<PathBuf, String> {
    Ok(halter_home()?.join("ui.toml"))
}

/// Where Halter keeps the newest price lists it downloaded: `prices` in Halter's home folder.
pub(crate) fn prices_dir() -> Result<PathBuf, String> {
    Ok(halter_home()?.join("prices"))
}

/// What the user approved of servers, hooks and skills: `pins.json` in Halter's home folder.
pub(crate) fn pins_path() -> Result<PathBuf, String> {
    Ok(halter_home()?.join("pins.json"))
}

/// The user's policy file: `policy.toml` in Halter's home folder, or none when Halter has no
/// home folder, which leaves no place for one.
pub(crate) fn policy_path() -> Option<PathBuf> {
    halter_home().ok().map(|home| home.join(USER_POLICY_FILE))
}

/// The user's home folder, from `HOME`, or none when it is unset or empty.
pub(crate) fn home_folder() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// Halter's home folder, from the environment.
pub(crate) fn halter_home() -> Result<PathBuf, String> {
    choose(std::env::var_os("HALTER_HOME"), std::env::var_os("HOME"))
}

fn choose(halter_home: Option<OsString>, home: Option<OsString>) -> Result<PathBuf, String> {
    // An empty variable counts as unset, as a shell's `HALTER_HOME= halter run` means.
    let set = |value: Option<OsString>| value.filter(|value| !value.is_empty());
    if let Some(halter_home) = set(halter_home) {
        return Ok(PathBuf::from(halter_home));
    }
    match set(home) {
        Some(home) => Ok(PathBuf::from(home).join(".halter")),
        None => Err("neither HALTER_HOME nor HOME is set".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(
        clippy::unnecessary_wraps,
        reason = "the chooser takes each variable as an Option"
    )]
    fn some(text: &str) -> Option<OsString> {
        Some(text.into())
    }

    #[test]
    fn a_flag_wins_over_the_home_folder() {
        assert_eq!(
            sessions_dir(Some("/flag".into())),
            Ok(PathBuf::from("/flag"))
        );
        assert_eq!(
            profile_path(Some("/flag.toml".into())),
            Ok(PathBuf::from("/flag.toml"))
        );
    }

    #[test]
    fn halter_home_wins_over_home() {
        let chosen = choose(some("/halter"), some("/home/a"));
        assert_eq!(chosen, Ok(PathBuf::from("/halter")));
    }

    #[test]
    fn home_gives_the_dot_folder_and_an_empty_halter_home_is_unset() {
        let chosen = choose(some(""), some("/home/a"));
        assert_eq!(chosen, Ok(PathBuf::from("/home/a/.halter")));
    }

    #[test]
    fn no_home_at_all_is_refused() {
        assert!(choose(None, some("")).is_err());
    }
}
