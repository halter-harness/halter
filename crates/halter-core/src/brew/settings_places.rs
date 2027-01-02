//! Finds the files and folders that settings of the user have Homebrew go by, so that Halter can tell
//! whether commands could change one of them.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::nested_git::whole_settings::named_by_settings;
use crate::sandbox::file_rules::resolved;

/// The most files with settings of Homebrew that are read, since one can name the next.
const MOST_SETTINGS_FILES: usize = 10;

/// Where Homebrew reads settings that go before the variables it is started with: one file for the whole
/// machine, and the same name in its folder and in the one for the user's settings.
pub(super) const MACHINE_SETTINGS: &str = "/etc/homebrew/brew.env";

/// The setting that names another folder than `~/.homebrew` for the user's settings, with `homebrew` in it.
const USER_SETTINGS: &str = "HOMEBREW_XDG_CONFIG_HOME";

/// The files in the user's home folder that Git reads settings from. Homebrew asks Git about its own code
/// before it does anything else, and a setting can have Git start a program for that.
const GIT_SETTINGS: [&str; 2] = [".gitconfig", ".config/git/config"];

/// The files and folders that the settings of the Homebrew in `prefix` name for the user whose home is
/// `home`, such as another place for its cache, which holds code. Those for the whole `machine` come first.
pub(super) fn places_in_settings(machine: &Path, prefix: &Path, home: &Path) -> Vec<PathBuf> {
    let mut files = vec![
        machine.to_owned(),
        prefix.join("etc/homebrew/brew.env"),
        home.join(".homebrew/brew.env"),
    ];
    let mut places = Vec::new();
    let mut read = 0;
    while let Some(file) = files.get(read).cloned() {
        read += 1;
        // One that can't be read has no say in what Homebrew does either.
        let settings = std::fs::read(file).unwrap_or_default();
        for line in String::from_utf8_lossy(&settings).lines() {
            let Some((name, value)) = line.trim().split_once('=') else {
                continue;
            };
            let value = Path::new(value);
            if name == USER_SETTINGS && files.len() < MOST_SETTINGS_FILES {
                files.push(value.join("homebrew/brew.env"));
            }
            // Homebrew takes the value as it stands, with no `~` or variable filled in.
            if name.starts_with("HOMEBREW_") && value.is_absolute() {
                places.push(resolved(value));
            }
        }
    }
    places
}

/// The files with settings for Git of the user whose home is `home`, and what those settings name that
/// can change what Git runs.
pub(super) fn places_in_git_settings(home: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = GIT_SETTINGS.iter().map(|name| home.join(name)).collect();
    let in_home = |value: &str| value.strip_prefix("~/").map(|rest| home.join(rest));
    let mut programs = Vec::new();
    // One can name itself, also in a roundabout way.
    let mut seen = BTreeSet::new();
    let mut at = 0;
    while let Some(file) = files.get(at).cloned() {
        at += 1;
        if !seen.insert(resolved(&file)) {
            continue;
        }
        // Git reads nothing from one that can't be read either.
        let settings = std::fs::read(&file).unwrap_or_default();
        let named = named_by_settings(&settings);
        let beside = |value: &String| file.with_file_name(value);
        let more = named.files.iter();
        files.extend(more.map(|value| in_home(value).unwrap_or_else(|| beside(value))));
        let paths = named.programs.iter();
        programs.extend(paths.map(|value| in_home(value).unwrap_or_else(|| value.into())));
    }
    let mut places: Vec<PathBuf> = files
        .iter()
        .chain(&programs)
        .map(|path| resolved(path))
        .collect();
    let mut told = BTreeSet::new();
    places.retain(|place| told.insert(place.clone()));
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_homebrews_settings_name_can_change_what_it_does() {
        let folder = std::env::temp_dir().join(format!("halter-brew-env-{}", std::process::id()));
        for name in ["prefix/etc/homebrew", "home/.homebrew", "other/homebrew"] {
            std::fs::create_dir_all(folder.join(name)).unwrap();
        }
        let other = folder.join("other");
        let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
        write(
            "machine",
            "# HOMEBREW_LOGS=/no-such/logs\nEDITOR=/no-such/edit\n",
        );
        write(
            "prefix/etc/homebrew/brew.env",
            "HOMEBREW_TEMP=/no-such/temp\n",
        );
        let moved = format!("HOMEBREW_XDG_CONFIG_HOME={}\n", other.display());
        write("home/.homebrew/brew.env", &moved);
        write(
            "other/homebrew/brew.env",
            "HOMEBREW_CACHE=/no-such/cache\nHOMEBREW_NO_ASK=1",
        );
        let at = |name: &str| folder.join(name);
        let places = places_in_settings(&at("machine"), &at("prefix"), &at("home"));
        let expected = [
            "/no-such/temp".into(),
            resolved(&other),
            "/no-such/cache".into(),
        ];
        assert_eq!(places, expected);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_gits_settings_name_can_change_what_homebrew_does() {
        let home = std::env::temp_dir().join(format!("halter-brew-git-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".config/git")).unwrap();
        let write = |name: &str, text: &str| std::fs::write(home.join(name), text).unwrap();
        write(
            ".gitconfig",
            "[user]\n\tname = Sam\n[include]\n\tpath = \"~/dotfiles/git\"\n[safe]\n\tdirectory = /no-such/work\n",
        );
        write(
            ".config/git/config",
            "[include] # mine\n\tpath = more\n[pull]\n\trebase = true\n",
        );
        write(
            ".config/git/more",
            "[core]\n\tfsmonitor = /no-such/hook\n\thooksPath = ~/hooks\n",
        );
        let expected = [
            ".gitconfig",
            ".config/git/config",
            "dotfiles/git",
            ".config/git/more",
            "/no-such/hook",
            "hooks",
        ];
        let expected = expected.map(|name| resolved(&home.join(name)));
        assert_eq!(places_in_git_settings(&home), expected);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn each_of_many_files_with_settings_of_git_counts_and_one_that_names_itself_does_once() {
        let home = std::env::temp_dir().join(format!("halter-brew-many-{}", std::process::id()));
        std::fs::create_dir_all(home.join("sub")).unwrap();
        let lines = (0..20).map(|number| format!("[include] path = ~/more{number}\n"));
        let all: Vec<String> = lines.collect();
        std::fs::write(home.join(".gitconfig"), all.concat()).unwrap();
        let last = "[include]\n\tpath = sub/../more19\n[core]\n\tpager = !/no-such/last\n";
        std::fs::write(home.join("more19"), last).unwrap();
        let places = places_in_git_settings(&home);
        // The two of the home folder, the twenty and the program.
        assert_eq!(places.len(), 23, "{places:?}");
        assert!(places.contains(&"/no-such/last".into()), "{places:?}");
        std::fs::remove_dir_all(home).unwrap();
    }
}
