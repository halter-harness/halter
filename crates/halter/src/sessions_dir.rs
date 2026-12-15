//! Where session folders go: the flag, else `$HALTER_HOME/sessions`, else `~/.halter/sessions`.

use std::ffi::OsString;
use std::path::PathBuf;

/// The sessions folder for this command, from the flag or the environment.
pub(crate) fn sessions_dir(flag: Option<PathBuf>) -> Result<PathBuf, String> {
    choose(
        flag,
        std::env::var_os("HALTER_HOME"),
        std::env::var_os("HOME"),
    )
}

fn choose(
    flag: Option<PathBuf>,
    halter_home: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, String> {
    // An empty variable counts as unset, as a shell's `HALTER_HOME= halter run` means.
    let set = |value: Option<OsString>| value.filter(|value| !value.is_empty());
    if let Some(folder) = flag {
        return Ok(folder);
    }
    if let Some(halter_home) = set(halter_home) {
        return Ok(PathBuf::from(halter_home).join("sessions"));
    }
    match set(home) {
        Some(home) => Ok(PathBuf::from(home).join(".halter").join("sessions")),
        None => Err("HOME is not set, so give --session-dir or HALTER_HOME".to_owned()),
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
    fn the_flag_wins_over_both_variables() {
        let chosen = choose(Some("/flag".into()), some("/halter"), some("/home/a"));
        assert_eq!(chosen, Ok(PathBuf::from("/flag")));
    }

    #[test]
    fn halter_home_wins_over_home() {
        let chosen = choose(None, some("/halter"), some("/home/a"));
        assert_eq!(chosen, Ok(PathBuf::from("/halter/sessions")));
    }

    #[test]
    fn home_gives_the_dot_folder_and_an_empty_halter_home_is_unset() {
        let chosen = choose(None, some(""), some("/home/a"));
        assert_eq!(chosen, Ok(PathBuf::from("/home/a/.halter/sessions")));
    }

    #[test]
    fn no_home_at_all_is_refused() {
        assert!(choose(None, None, some("")).is_err());
    }
}
