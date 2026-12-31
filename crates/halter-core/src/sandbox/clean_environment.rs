//! The environment a sandboxed command starts with: a short list of variables that carry no
//! secret, and nothing else of Halter's own.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use crate::proxy::password::ProxyPassword;
use crate::request_target::{read_host, split_port};
use crate::sandbox::apple_folders::FOLDER_NAME_VARIABLE;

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

/// The variables that send a command's requests to the proxy. Both cases are set, since curl
/// reads only the lower-case `http_proxy`.
const PROXY_NAMES: [&str; 6] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
];

/// The variables that name the hosts reached without the proxy: the loopback addresses, so a
/// test still reaches a server the same command started.
const NO_PROXY_NAMES: [&str; 2] = ["NO_PROXY", "no_proxy"];

/// The hosts reached without the proxy.
const NO_PROXY: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

/// Tells Node to use the proxy variables, which it ignores otherwise.
const NODE_PROXY: &str = "NODE_USE_ENV_PROXY";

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

impl CleanEnvironment {
    /// This environment without the paths that `is_fit` refuses, for every variable but those in
    /// `kept`. A list of paths keeps the others, and a variable left with none goes.
    #[must_use]
    pub(crate) fn with_paths_that(
        mut self,
        is_fit: impl Fn(&Path) -> bool,
        kept: &[String],
    ) -> CleanEnvironment {
        self.passed.retain_mut(|(name, value)| {
            if kept.iter().any(|kept| name == kept.as_str()) {
                return true;
            }
            // Most hold no path at all, such as the language.
            if !std::env::split_paths(value).any(|path| path.is_absolute()) {
                return true;
            }
            *value = paths_that(value, &is_fit);
            !value.is_empty()
        });
        self
    }

    /// This environment for commands whose folders for Apple's programs have the name `name`. A
    /// value that Halter has itself is replaced, so it is neither passed nor held back.
    #[must_use]
    pub(crate) fn with_apple_folders(mut self, name: &str) -> CleanEnvironment {
        self.passed.retain(|(set, _)| set != FOLDER_NAME_VARIABLE);
        self.held_back.retain(|set| set != FOLDER_NAME_VARIABLE);
        self.passed.push((FOLDER_NAME_VARIABLE.into(), name.into()));
        self.passed.sort();
        self
    }

    /// This environment with commands sent to the proxy at `port` on the loopback address.
    /// Halter's own proxy variables are replaced, so they are neither passed nor held back.
    #[must_use]
    pub fn through_proxy(self, port: u16) -> CleanEnvironment {
        self.sending_requests_to(&format!("http://127.0.0.1:{port}"), &NO_PROXY)
    }

    /// As `through_proxy`, for a proxy that asks for `password` and lets requests through to
    /// `hosts`. A request to a loopback address that is one of them is sent to the proxy too,
    /// since that service runs outside the sandbox.
    #[must_use]
    pub(crate) fn through_own_proxy(
        self,
        port: u16,
        password: &ProxyPassword,
        hosts: &[String],
    ) -> CleanEnvironment {
        let mut direct = NO_PROXY.to_vec();
        direct.retain(|host| !hosts.iter().any(|listed| names_host(listed, host)));
        self.sending_requests_to(&password.proxy_url(port), &direct)
    }

    /// This environment with every request sent to `proxy`, but for those to the `direct` hosts.
    fn sending_requests_to(mut self, proxy: &str, direct: &[&str]) -> CleanEnvironment {
        let is_proxy_name = |name: &str| {
            PROXY_NAMES.contains(&name) || NO_PROXY_NAMES.contains(&name) || name == NODE_PROXY
        };
        self.passed
            .retain(|(name, _)| !name.to_str().is_some_and(is_proxy_name));
        self.held_back.retain(|name| !is_proxy_name(name));
        for name in PROXY_NAMES {
            self.passed.push((name.into(), proxy.into()));
        }
        for name in NO_PROXY_NAMES {
            // Programs read an IPv6 address here only without its brackets.
            let direct = direct.join(",").replace(['[', ']'], "");
            self.passed.push((name.into(), direct.into()));
        }
        self.passed.push((NODE_PROXY.into(), "1".into()));
        self.passed.sort();
        self
    }
}

/// The list of paths `value`, such as a `PATH`, with only those that `is_fit` accepts.
pub(crate) fn paths_that(value: &OsStr, is_fit: impl Fn(&Path) -> bool) -> OsString {
    let fit = std::env::split_paths(value).filter(|path| is_fit(path));
    // A path that was split from a list holds nothing that would keep it from being joined.
    std::env::join_paths(fit).unwrap_or_default()
}

/// Whether `listed`, a host with or without a port, is `host`.
fn names_host(listed: &str, host: &str) -> bool {
    split_port(listed).is_some_and(|(listed, _)| read_host(listed) == read_host(host))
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

    #[test]
    fn a_path_that_is_not_fit_is_left_out_of_every_variable_but_the_kept_ones() {
        let environment = build(
            &[
                ("PATH", "/work/bin:relative:/bin::/usr/bin"),
                ("GOPATH", "/work/go"),
                ("LANG", "C"),
                ("NO_COLOR", ""),
                ("EXAMPLE_KEY_FILE", "/work/key"),
            ],
            &["EXAMPLE_KEY_FILE".to_owned()],
        );
        let is_fit = |path: &Path| path.is_absolute() && !path.starts_with("/work");
        let environment = environment.with_paths_that(is_fit, &["EXAMPLE_KEY_FILE".to_owned()]);
        let value = |name: &str| {
            let passed = environment.passed.iter().find(|(passed, _)| passed == name);
            passed.map(|(_, value)| value.to_str().unwrap())
        };
        assert_eq!(value("PATH"), Some("/bin:/usr/bin"));
        assert_eq!(value("GOPATH"), None);
        assert_eq!(value("LANG"), Some("C"));
        assert_eq!(value("NO_COLOR"), Some(""));
        assert_eq!(value("EXAMPLE_KEY_FILE"), Some("/work/key"));
    }

    #[test]
    fn a_loopback_host_a_server_lists_is_reached_through_its_proxy() {
        let password = ProxyPassword::new([7; 16]);
        for (hosts, direct) in [
            (vec!["api.example.com"], "localhost,127.0.0.1,::1"),
            (vec!["127.0.0.1:8080"], "localhost,::1"),
            (vec!["LOCALHOST", "[::1]:3000"], "127.0.0.1"),
        ] {
            let hosts: Vec<String> = hosts.into_iter().map(str::to_owned).collect();
            let environment = build(&[], &[]).through_own_proxy(3128, &password, &hosts);
            for name in NO_PROXY_NAMES {
                let set = (OsString::from(name), OsString::from(direct));
                assert!(environment.passed.contains(&set), "{hosts:?}");
            }
        }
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
    fn the_name_of_the_folders_for_apples_programs_is_halters_and_not_the_users() {
        let users = [(FOLDER_NAME_VARIABLE, "of-the-user")];
        for also_pass in [vec![], vec![FOLDER_NAME_VARIABLE.to_owned()]] {
            let environment = build(&users, &also_pass).with_apple_folders("halter-s1");
            let set = environment.passed.iter();
            let set: Vec<_> = set
                .filter(|(name, _)| name == FOLDER_NAME_VARIABLE)
                .collect();
            assert_eq!(set, [&(FOLDER_NAME_VARIABLE.into(), "halter-s1".into())]);
            assert_eq!(environment.held_back, Vec::<String>::new());
            assert!(environment.passed.is_sorted());
        }
    }

    #[test]
    fn the_proxy_variables_point_at_the_proxy_in_place_of_halter_s_own() {
        let environment = build(
            &[
                ("HTTPS_PROXY", "http://user:made-up@corporate.example:3128"),
                ("no_proxy", "internal.example"),
                ("NODE_USE_ENV_PROXY", "0"),
            ],
            &["HTTPS_PROXY".to_owned(), "NODE_USE_ENV_PROXY".to_owned()],
        )
        .through_proxy(4321);
        let values: Vec<(String, String)> = environment
            .passed
            .iter()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.to_string_lossy().into_owned(),
                )
            })
            .filter(|(name, _)| name.to_ascii_lowercase().contains("proxy"))
            .collect();
        let proxy = "http://127.0.0.1:4321";
        let no_proxy = "localhost,127.0.0.1,::1";
        let expected: Vec<(String, String)> = [
            ("ALL_PROXY", proxy),
            ("HTTPS_PROXY", proxy),
            ("HTTP_PROXY", proxy),
            ("NODE_USE_ENV_PROXY", "1"),
            ("NO_PROXY", no_proxy),
            ("all_proxy", proxy),
            ("http_proxy", proxy),
            ("https_proxy", proxy),
            ("no_proxy", no_proxy),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        assert_eq!(values, expected);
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
