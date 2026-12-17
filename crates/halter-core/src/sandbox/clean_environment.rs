//! The environment a sandboxed command starts with: a short list of variables that carry no
//! secret, and nothing else of Halter's own.

use std::ffi::{OsStr, OsString};
use std::path::Path;

/// Variables passed on as they are. None of them carries a secret.
const PASSED: [&str; 21] = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LANGUAGE",
    "TERM",
    "TZ",
    "GOPATH",
    "GOROOT",
    "JAVA_HOME",
    "NVM_DIR",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "PYENV_ROOT",
    "RUSTUP_HOME",
    "DOTNET_ROOT",
    "ANDROID_HOME",
    "COLORTERM",
    "NO_COLOR",
];

/// The start shared by the locale variables, such as `LC_ALL`, which are passed on too.
const LOCALE_START: &str = "LC_";

/// The variables that point package managers at the project's cache folder, each with the
/// folder inside it. The home folder is read-only in the sandbox, so their usual caches there
/// cannot be written, and the user's own caches must not be: a command could plant a package
/// in one that runs outside the sandbox later.
const CACHES: [(&str, &str); 8] = [
    ("XDG_CACHE_HOME", "xdg"),
    ("npm_config_cache", "npm"),
    ("YARN_CACHE_FOLDER", "yarn"),
    ("PIP_CACHE_DIR", "pip"),
    ("UV_CACHE_DIR", "uv"),
    ("GOCACHE", "go-build"),
    ("GOMODCACHE", "go-mod"),
    ("CARGO_HOME", "cargo"),
];

/// A command's environment, and the names Halter held back from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanEnvironment {
    /// The variables a command gets.
    pub passed: Vec<(OsString, OsString)>,
    /// The names of Halter's variables a command does not get, sorted, without their values,
    /// so a missing one is easy to find in the record.
    pub held_back: Vec<String>,
}

/// Builds the environment for commands from Halter's own `current` one.
///
/// A variable passes when it is on the built-in list, is a locale variable or is named in
/// `also_pass`, which holds the user's extra names and the granted credentials. The cache
/// variables point into `cache`, and `TMPDIR` is `temp`. A variable whose name is not text is
/// held back, with its name shown as near as text allows.
pub fn clean_environment(
    current: impl IntoIterator<Item = (OsString, OsString)>,
    also_pass: &[String],
    cache: &Path,
    temp: &Path,
) -> CleanEnvironment {
    let mut passed = Vec::new();
    let mut held_back = Vec::new();
    for (name, value) in current {
        if is_set_by_halter(&name) {
            continue;
        }
        if passes(&name, also_pass) {
            passed.push((name, value));
        } else {
            held_back.push(name.to_string_lossy().into_owned());
        }
    }
    for (name, folder) in CACHES {
        passed.push((name.into(), cache.join(folder).into_os_string()));
    }
    passed.push(("TMPDIR".into(), temp.as_os_str().to_owned()));
    passed.sort();
    held_back.sort();
    CleanEnvironment { passed, held_back }
}

fn passes(name: &OsStr, also_pass: &[String]) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    PASSED.contains(&name)
        || name.starts_with(LOCALE_START)
        || also_pass.iter().any(|extra| extra == name)
}

/// Whether Halter sets this variable itself, so the value Halter has is neither passed nor
/// held back.
fn is_set_by_halter(name: &OsStr) -> bool {
    name == "TMPDIR" || CACHES.iter().any(|(cache, _)| name == *cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    fn names(environment: &CleanEnvironment) -> Vec<String> {
        environment
            .passed
            .iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect()
    }

    fn build(pairs: &[(&str, &str)], also_pass: &[String]) -> CleanEnvironment {
        clean_environment(
            current(pairs),
            also_pass,
            Path::new("/cache"),
            Path::new("/tmp"),
        )
    }

    #[test]
    fn only_listed_names_pass() {
        let environment = build(
            &[
                ("PATH", "/bin"),
                ("LC_ALL", "C"),
                ("EXAMPLE_TOKEN", "made-up"),
                ("EDITOR", "vi"),
            ],
            &[],
        );
        let passed = names(&environment);
        assert!(passed.contains(&"PATH".to_owned()));
        assert!(passed.contains(&"LC_ALL".to_owned()));
        assert!(!passed.contains(&"EXAMPLE_TOKEN".to_owned()));
        assert_eq!(environment.held_back, ["EDITOR", "EXAMPLE_TOKEN"]);
    }

    #[test]
    fn a_name_the_caller_adds_passes() {
        let environment = build(
            &[("EXAMPLE_TOKEN", "made-up")],
            &["EXAMPLE_TOKEN".to_owned()],
        );
        assert!(names(&environment).contains(&"EXAMPLE_TOKEN".to_owned()));
        assert_eq!(environment.held_back, Vec::<String>::new());
    }

    #[test]
    fn package_caches_and_the_temporary_folder_point_where_halter_says() {
        let environment = build(
            &[("PIP_CACHE_DIR", "/home/user/.cache/pip"), ("TMPDIR", "/x")],
            &[],
        );
        let value = |wanted: &str| {
            environment
                .passed
                .iter()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(value("PIP_CACHE_DIR"), Some("/cache/pip".into()));
        assert_eq!(value("TMPDIR"), Some("/tmp".into()));
        assert_eq!(environment.held_back, Vec::<String>::new());
    }
}
