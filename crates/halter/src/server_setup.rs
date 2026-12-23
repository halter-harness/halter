//! Finds the program that a new MCP server's config names, and stores the keys that it gets.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use halter_core::clock::Clock;
use halter_core::install_files::program_in;
use halter_core::key_store::{KeyOwner, KeyStore, KeyStoreError};
use halter_core::policy::{
    ChangeOutcome, LocalServer, PolicyChange, ServerPlace, ServerWorkspace, check_user_text,
    server_table,
};
use serde_json::Value;

use crate::credentials::Credentials;
use crate::mcp_servers::usable_credential;
use crate::page_lines::{listed, safe};
use crate::policy_settings::PolicySettings;
use crate::server_config::{Hidden, PackageProgram, PackageSource, Runs, ServerConfig, key_name};

/// The largest `package.json` that is read. A real one is a few kilobytes.
const LARGEST_PACKAGE_FILE: u64 = 1024 * 1024;

/// Where the packages that hold servers are installed, each in a folder with the server's name.
const PACKAGES: &str = "mcp";

/// A server that is not in the policy file yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewServer {
    /// Its name in the policy file.
    pub(crate) name: String,
    pub(crate) place: ServerPlace,
    /// The keys to store for it, by the variables that it gets them in.
    pub(crate) keys: BTreeMap<String, Hidden>,
    /// The variables that it gets and that have no value yet.
    pub(crate) wanted: Vec<WantedKey>,
    /// What else there is to know of its config, in sentences.
    pub(crate) notes: Vec<String>,
}

/// A variable that has no value yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WantedKey {
    pub(crate) name: String,
    /// Whether the server may do without it, since its config says nothing of a key.
    pub(crate) is_optional: bool,
}

/// What a look for a server's program found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    /// The server, which the policy file can take.
    Server(NewServer),
    /// Its package is not installed. This command, for the user's shell, does that.
    NotInstalled(String),
}

/// What came of adding a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Added {
    /// It is in the policy file.
    Yes,
    /// It is not, since another value is stored for the key of this name.
    OtherKeyStored(String),
}

/// Finds what runs the server of `config`, for the project in `workspace` and the user whose home
/// folder is `home`, and starts nothing. Fails with a sentence on why the server can't be set up.
pub(crate) fn find(
    config: &ServerConfig,
    workspace: &Path,
    home: Option<&Path>,
    credentials: &Credentials,
) -> Result<Found, String> {
    let ServerConfig {
        name,
        runs,
        keys,
        left_out,
    } = config.clone();
    let mut notes = Vec::new();
    if !left_out.is_empty() {
        let names: Vec<String> = left_out.iter().map(|name| safe(name)).collect();
        notes.push(format!(
            "Halter has no use for what the config says of {}.",
            listed(&names)
        ));
    }
    let mut wanted: Vec<WantedKey> = Vec::new();
    let mut given = BTreeMap::new();
    for (variable, value) in &keys {
        match value {
            Some(Hidden(value)) if value.contains(['\n', '\r']) => {
                return Err(format!(
                    "The value of {} holds a line break, which no key of a server may have.",
                    safe(variable)
                ));
            }
            Some(value) => {
                if usable_credential(variable, &Credentials::default())
                    .is_ok_and(|set| set != *value.0)
                {
                    notes.push(format!(
                        "{variable} is also set where Halter runs, and that value comes first."
                    ));
                }
                given.insert(variable.clone(), value.clone());
            }
            None if usable_credential(variable, credentials).is_ok() => {}
            None => wanted.push(WantedKey {
                name: variable.clone(),
                is_optional: false,
            }),
        }
    }
    let place = match runs {
        Runs::Program(mut command) => {
            let program = found_program(&command[0], home)?;
            command[0] = text_of(&program)?;
            local(command, &keys)
        }
        Runs::Package(package) => match installed(&package, &name, home)? {
            Ok(program) => {
                let command = [text_of(&program)?].into_iter().chain(package.arguments);
                local(command.collect(), &keys)
            }
            Err(command) => return Ok(Found::NotInstalled(command)),
        },
        Runs::Hosted(url) => {
            // A key goes only to an address where nobody on the way can read it.
            if keys.is_empty() && url.to_ascii_lowercase().starts_with("https:") {
                wanted.push(WantedKey {
                    name: key_name(&name),
                    is_optional: true,
                });
            }
            ServerPlace::Hosted {
                url: url.parse().map_err(|_| "That is not an address.")?,
                token: keys.into_keys().next(),
            }
        }
    };
    let server = NewServer {
        name,
        place,
        keys: given,
        wanted,
        notes,
    };
    server.check(workspace)?;
    Ok(Found::Server(server))
}

fn local(command: Vec<String>, keys: &BTreeMap<String, Option<Hidden>>) -> ServerPlace {
    ServerPlace::Local(LocalServer {
        command,
        credentials: keys.keys().cloned().collect(),
        hosts: Vec::new(),
        workspace: ServerWorkspace::None,
        read: Vec::new(),
    })
}

fn text_of(program: &Path) -> Result<String, String> {
    let text = program.to_str().map(str::to_owned);
    text.ok_or_else(|| "The path of that program is no UTF-8 text.".to_owned())
}

/// The file of a program that the user names as they would in a shell.
fn found_program(program: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    if let (Some(below), Some(home)) = (program.strip_prefix("~/"), home) {
        return Ok(home.join(below));
    }
    if program.contains('/') {
        // The policy file takes a full path only, and says so.
        return Ok(program.into());
    }
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    program_in(&search_path, Path::new(program)).ok_or_else(|| {
        format!(
            "There is no program {} on your PATH. Install it first, or enter its full path.",
            safe(program)
        )
    })
}

/// The installed program of `package` for the server `name`, or else the command that installs it.
/// Fails with a sentence when the package is there and doesn't say which program it is.
fn installed(
    package: &PackageProgram,
    name: &str,
    home: Option<&Path>,
) -> Result<Result<PathBuf, String>, String> {
    let home = home.ok_or("HOME is not set, so Halter can't tell where the server would be.")?;
    let PackageProgram {
        package: called,
        version,
        ..
    } = package;
    let with_version = |between: &str| {
        let version = version
            .as_ref()
            .map(|version| format!("{between}{version}"));
        format!("{called}{}", version.unwrap_or_default())
    };
    match package.from {
        PackageSource::Npm => {
            let folder = Path::new(PACKAGES).join(name);
            let command = format!(
                "npm install --prefix ~/{} {}",
                folder.display(),
                with_version("@")
            );
            let folder = home.join(folder).join("node_modules").join(called);
            Ok(npm_program(package, &folder)?.ok_or(command))
        }
        PackageSource::Python => {
            let command = format!("uv tool install {}", with_version("=="));
            Ok(python_program(package, home).ok_or(command))
        }
    }
}

/// The program of the npm package in `folder`, or none when it is not there in the wanted version.
fn npm_program(package: &PackageProgram, folder: &Path) -> Result<Option<PathBuf>, String> {
    let file = folder.join("package.json");
    let is_readable =
        fs::metadata(&file).is_ok_and(|file| file.is_file() && file.len() <= LARGEST_PACKAGE_FILE);
    let text = is_readable.then(|| fs::read(&file).ok()).flatten();
    let Some(about) = text.and_then(|text| serde_json::from_slice::<Value>(&text).ok()) else {
        return Ok(None);
    };
    let is_wanted = |version: &String| about["version"].as_str() == Some(version);
    if !package.version.iter().all(is_wanted) {
        return Ok(None);
    }
    let own_name = package.package.rsplit('/').next().unwrap_or_default();
    let programs: BTreeMap<&str, &str> = match &about["bin"] {
        Value::String(program) => [(own_name, program.as_str())].into(),
        Value::Object(programs) => programs
            .iter()
            .filter_map(|(name, program)| Some((name.as_str(), program.as_str()?)))
            .collect(),
        _ => BTreeMap::new(),
    };
    let wanted = package.program.as_deref().unwrap_or(own_name);
    let only = (programs.len() == 1 && package.program.is_none())
        .then(|| programs.values().next())
        .flatten();
    let Some(program) = programs.get(wanted).or(only) else {
        let names: Vec<String> = programs.keys().map(|name| safe(name)).collect();
        return Err(if names.is_empty() {
            format!("The package {} has no program to start.", package.package)
        } else {
            format!(
                "The package {} has the programs {}, and the config doesn't say which one. Enter \
                 the path of the one you want, under {}.",
                package.package,
                listed(&names),
                folder.display()
            )
        });
    };
    let program = Path::new(program);
    let stays_inside = |part| matches!(part, Component::Normal(_) | Component::CurDir);
    let is_inside = program.components().all(stays_inside);
    // Without the `./` that many packages put first.
    let program: PathBuf = folder.join(program).components().collect();
    Ok((is_inside && program.is_file()).then_some(program))
}

/// The program that `uv tool install` puts in its place for the package, or none when it is not
/// there in the wanted version.
fn python_program(package: &PackageProgram, home: &Path) -> Option<PathBuf> {
    let name = package.program.as_ref().unwrap_or(&package.package);
    let link = home.join(".local/bin").join(name);
    let program = fs::canonicalize(link).ok()?;
    let Some(version) = &package.version else {
        return Some(program);
    };
    // As in `tools/NAME/bin/PROGRAM`, beside `tools/NAME/lib/python3.13/site-packages`.
    let libraries = fs::read_dir(program.parent()?.parent()?.join("lib")).ok()?;
    let normal = package
        .package
        .to_ascii_lowercase()
        .replace(['-', '.'], "_");
    let about = format!("site-packages/{normal}-{version}.dist-info");
    let mut libraries = libraries.filter_map(Result::ok);
    libraries
        .any(|library| library.path().join(&about).is_dir())
        .then_some(program)
}

impl NewServer {
    /// Whether the policy file can take the server for the project in `workspace`, and else why
    /// not, in a sentence.
    pub(crate) fn check(&self, workspace: &Path) -> Result<(), String> {
        let table = server_table(&self.name, &self.place);
        check_user_text(&table, workspace)
            .map_err(|problem| format!("policy.toml can't take this server. {problem}."))
    }

    /// Whether there is more to ask the user before it can be added.
    pub(crate) fn lacks_something(&self) -> bool {
        !self.wanted.is_empty() || matches!(self.place, ServerPlace::Local(_))
    }

    /// Lets it reach `hosts`, when it is a program.
    pub(crate) fn reach(&mut self, hosts: Vec<String>) {
        if let ServerPlace::Local(local) = &mut self.place {
            local.hosts = hosts;
        }
    }

    /// Gives it `key` in the variable `name`, which it wanted.
    pub(crate) fn give(&mut self, name: &str, key: Hidden) {
        self.wanted.retain(|wanted| wanted.name != name);
        if let ServerPlace::Hosted { token, .. } = &mut self.place {
            *token = Some(name.to_owned());
        }
        self.keys.insert(name.to_owned(), key);
    }

    /// Adds it to the policy file of `settings`, on in no project, once its keys are in `store`,
    /// those named in `replace` also in the place of other ones. Fails with a sentence on why it is
    /// not in the file. Its keys can be stored by then, and trying again is fine.
    pub(crate) fn add(
        &self,
        settings: &PolicySettings,
        store: Option<&KeyStore>,
        replace: &BTreeSet<String>,
        clock: &impl Clock,
    ) -> Result<Added, String> {
        self.check(&settings.workspace)?;
        let not_added = |why: String| format!("{} was not added: {why}.", self.name);
        let shown = settings
            .read()
            .map_err(|error| not_added(error.to_string()))?;
        if shown.extensions.servers.contains_key(&self.name) {
            return Err(not_added(
                "policy.toml has a server of that name".to_owned(),
            ));
        }
        if let Some(name) = self.store_keys(store, replace).map_err(not_added)? {
            return Ok(Added::OtherKeyStored(name));
        }
        let change = PolicyChange::NewServer {
            name: self.name.clone(),
            place: self.place.clone(),
        };
        match settings.change(&shown, &change, clock).map_err(not_added)? {
            ChangeOutcome::Written(_) => Ok(Added::Yes),
            ChangeOutcome::NotWritten(_) => {
                Err(not_added("policy.toml was changed just now".to_owned()))
            }
        }
    }

    /// Stores its keys. One that has another value in the store stays as it is, unless it is among
    /// those to `replace`, and is returned. The keys before it are stored then. Fails with the
    /// reason when the store can't be changed.
    fn store_keys(
        &self,
        store: Option<&KeyStore>,
        replace: &BTreeSet<String>,
    ) -> Result<Option<String>, String> {
        for (name, Hidden(key)) in &self.keys {
            let store = store.ok_or("neither HALTER_HOME nor HOME is set")?;
            let owner = KeyOwner::Name(name.clone());
            let stored = if replace.contains(name) {
                store.replace(&owner, key)
            } else {
                store.add(&owner, key)
            };
            match stored {
                Ok(()) => {}
                Err(KeyStoreError::OtherKeyStored(_)) => return Ok(Some(name.clone())),
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use halter_core::clock::SystemClock;

    use super::*;
    use crate::credentials::tests::{NEVER_SET, with_stored};
    use crate::server_config::read_config;
    use crate::server_config::tests::hidden;

    const PROJECT: &str = "/home/dev/code/dates";

    /// A home folder of its own for one test, removed when dropped.
    struct Home(PathBuf);

    impl Home {
        fn new(test: &str) -> Home {
            let folder = format!("halter-server-setup-{test}-{}", std::process::id());
            let home = std::env::temp_dir().join(folder);
            fs::create_dir_all(&home).unwrap();
            Home(home.canonicalize().unwrap())
        }

        fn file(&self, path: &str, text: &str) -> PathBuf {
            let file = self.0.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            file
        }

        fn find(&self, config: &str) -> Result<Found, String> {
            let config = read_config(config).unwrap();
            find(
                &config,
                Path::new(PROJECT),
                Some(&self.0),
                &Credentials::default(),
            )
        }

        /// The command of the server that `config` leads to.
        fn command(&self, config: &str) -> Vec<String> {
            match self.find(config) {
                Ok(Found::Server(NewServer {
                    place: ServerPlace::Local(local),
                    ..
                })) => local.command,
                other => panic!("{config} leads to {other:?}"),
            }
        }

        fn settings(&self) -> PolicySettings {
            PolicySettings::at(&self.0.join("policy.toml"), Path::new(PROJECT), &self.0)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            // A folder left in the temporary folder is harmless.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A made-up server that is a program and gets these keys.
    pub(crate) fn new_server(keys: &[(&str, &str)]) -> NewServer {
        NewServer {
            name: "tracker".to_owned(),
            place: ServerPlace::Local(LocalServer {
                command: vec!["/opt/tracker/serve".to_owned()],
                credentials: keys.iter().map(|(name, _)| (*name).to_owned()).collect(),
                hosts: Vec::new(),
                workspace: ServerWorkspace::None,
                read: Vec::new(),
            }),
            keys: keys
                .iter()
                .map(|(name, value)| ((*name).to_owned(), hidden(value)))
                .collect(),
            wanted: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn wanted(name: &str, is_optional: bool) -> WantedKey {
        WantedKey {
            name: name.to_owned(),
            is_optional,
        }
    }

    #[test]
    fn a_program_is_found_as_a_shell_finds_it() {
        let home = Home::new("programs");
        let sh = home.command("sh -c 1");
        assert!(sh[0].starts_with('/') && sh[0].ends_with("/sh"), "{sh:?}");
        assert_eq!(sh[1..], ["-c", "1"]);
        let below = home.0.join("bin/serve").to_str().unwrap().to_owned();
        assert_eq!(home.command("~/bin/serve"), [below]);
        assert_eq!(home.command("/opt/serve a"), ["/opt/serve", "a"]);
        let missing = home.find("halter-no-such-program").unwrap_err();
        assert!(missing.contains("no program halter-no-such-program on your PATH"));
        for (refused, part) in [
            ("bin/serve", "absolute"),
            ("/usr/bin/docker run tracker", "container"),
            (
                r#"{"command": "/opt/serve", "env": {"apiKey": "made-up"}}"#,
                "capital letters",
            ),
        ] {
            let why = home.find(refused).unwrap_err();
            assert!(why.starts_with("policy.toml can't take"), "{why}");
            assert!(why.contains(part), "{refused}: {why}");
        }
    }

    #[test]
    fn an_npm_package_is_found_in_the_folder_of_its_server() {
        let home = Home::new("npm");
        let install = |command: &str| Ok(Found::NotInstalled(command.to_owned()));
        let wanted = "npx -y @acme/tracker@1.2.0 --all";
        let command = "npm install --prefix ~/mcp/tracker @acme/tracker@1.2.0";
        assert_eq!(home.find(wanted), install(command));
        assert_eq!(
            home.find("npx tracker"),
            install("npm install --prefix ~/mcp/tracker tracker")
        );

        let package = "mcp/tracker/node_modules/@acme/tracker";
        let program = home.file(&format!("{package}/dist/serve.js"), "");
        let about = |bin: &str, version: &str| {
            let text = format!(r#"{{"version": "{version}", "bin": {bin}}}"#);
            home.file(&format!("{package}/package.json"), &text);
        };
        let program = program.to_str().unwrap();
        for (bin, config) in [
            (r#""./dist/serve.js""#, wanted),
            (r#"{"tracker": "dist/serve.js", "other": "x"}"#, wanted),
            (r#"{"serve": "dist/serve.js"}"#, wanted),
            (
                r#"{"tracker": "x", "serve": "dist/serve.js"}"#,
                "npx -p @acme/tracker serve --all",
            ),
        ] {
            about(bin, "1.2.0");
            assert_eq!(home.command(config), [program, "--all"], "{bin}");
        }
        about(r#""dist/serve.js""#, "1.1.0");
        assert_eq!(home.find(wanted), install(command));
        for (bin, part) in [
            (r#"{"a": "x", "b": "y"}"#, "the programs a, b"),
            ("null", "no program to start"),
            ("{}", "no program to start"),
        ] {
            about(bin, "1.2.0");
            let why = home.find(wanted).unwrap_err();
            assert!(why.contains(part), "{why}");
        }
        home.file("mcp/tracker/node_modules/outside.js", "");
        for bin in [r#""../../outside.js""#, r#""missing.js""#, r#""/bin/sh""#] {
            about(bin, "1.2.0");
            assert_eq!(home.find(wanted), install(command), "{bin}");
        }
        about(r#"{"other": "dist/serve.js"}"#, "1.2.0");
        let other = home.find("npx -p @acme/tracker serve").unwrap_err();
        assert!(other.contains("the programs other"), "{other}");
    }

    #[test]
    fn a_python_package_is_found_where_uv_puts_it() {
        let home = Home::new("uv");
        let install = |command: &str| Ok(Found::NotInstalled(command.to_owned()));
        let wanted = "uvx --from mcp-server.git==1.2 serve a";
        let command = "uv tool install mcp-server.git==1.2";
        assert_eq!(home.find(wanted), install(command));
        assert_eq!(home.find("uvx tracker"), install("uv tool install tracker"));

        let tool = ".local/share/uv/tools/mcp-server-git";
        let program = home.file(&format!("{tool}/bin/serve"), "");
        fs::create_dir_all(home.0.join(".local/bin")).unwrap();
        symlink(&program, home.0.join(".local/bin/serve")).unwrap();
        let about = format!("{tool}/lib/python3.13/site-packages/mcp_server_git-1.1.dist-info");
        fs::create_dir_all(home.0.join(&about)).unwrap();
        assert_eq!(home.find(wanted), install(command));
        fs::create_dir_all(home.0.join(about.replace("1.1", "1.2"))).unwrap();
        let program = program.to_str().unwrap();
        assert_eq!(home.command(wanted), [program, "a"]);
        assert_eq!(home.command("uvx --from mcp-server.git serve"), [program]);
    }

    #[test]
    fn a_server_is_asked_about_each_key_that_has_no_value_yet() {
        let home = Home::new("keys");
        let config = format!(
            r#"{{"command": "/opt/serve", "timeout": 1,
                "env": {{"{NEVER_SET}": "", "PATH": "made-up", "HOME": "$HOME"}}}}"#
        );
        let config = read_config(&config).unwrap();
        let project = Path::new(PROJECT);
        let Found::Server(server) =
            find(&config, project, Some(&home.0), &Credentials::default()).unwrap()
        else {
            panic!("a full path is never looked for");
        };
        assert_eq!(server.wanted, [wanted(NEVER_SET, false)]);
        let given = [("PATH".to_owned(), hidden("made-up"))];
        assert_eq!(server.keys, BTreeMap::from(given));
        assert_eq!(server.place.credentials(), [NEVER_SET, "HOME", "PATH"]);
        let [left_out, set_here] = server.notes.as_slice() else {
            panic!("{:?}", server.notes);
        };
        assert!(left_out.contains("says of timeout"), "{left_out}");
        assert!(set_here.starts_with("PATH is also set"), "{set_here}");

        with_stored("server-setup", "made-up", |credentials, _| {
            let found = find(&config, project, Some(&home.0), credentials);
            let Ok(Found::Server(server)) = found else {
                panic!("{found:?}");
            };
            assert_eq!(server.wanted, []);
        });
        let why = home.find(r#"{"command": "/a", "env": {"B": "c\nd"}}"#);
        assert!(why.unwrap_err().contains("line break"));
    }

    #[test]
    fn a_server_at_an_address_may_need_a_key_only_where_nobody_can_read_it_on_the_way() {
        let home = Home::new("address");
        let find = |config: &str| match home.find(config) {
            Ok(Found::Server(server)) => server,
            other => panic!("{config} leads to {other:?}"),
        };
        let mut open = find("https://mcp.tracker.example/mcp");
        assert_eq!(open.wanted, [wanted("TRACKER_TOKEN", true)]);
        assert!(open.lacks_something());
        assert_eq!(open.place.credentials(), [""; 0]);
        open.give("TRACKER_TOKEN", hidden("made-up"));
        assert!(!open.lacks_something());
        assert_eq!(open.place.credentials(), ["TRACKER_TOKEN"]);
        assert_eq!(open.keys["TRACKER_TOKEN"], hidden("made-up"));

        assert!(!find("http://127.0.0.1:8080/mcp").lacks_something());
        let with_key =
            r#"{"url": "https://mcp.tracker.example", "headers": {"Authorization": "Bearer a"}}"#;
        assert_eq!(find(with_key).place.credentials(), ["TRACKER_TOKEN"]);
        for refused in [
            "http://tracker.example",
            "ftp://a",
            "https://[",
            "https://a?api_key=b",
        ] {
            assert!(home.find(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn a_server_is_added_with_its_keys_in_the_store_alone() {
        let home = Home::new("add");
        let store = KeyStore::in_a_file(&home.0.join("halter"));
        let settings = home.settings();
        let mut server = new_server(&[("A_KEY", "made-up-1"), ("B_KEY", "made-up-2")]);
        server.reach(vec!["api.example.com".to_owned()]);
        let add = |server: &NewServer, replace: &[&str]| {
            let replace = replace.iter().map(|&name| name.to_owned()).collect();
            server.add(&settings, Some(&store), &replace, &SystemClock)
        };
        let stored = |name: &str| {
            let key = store.key_of(&KeyOwner::Name(name.to_owned())).unwrap();
            key.map(|key| key.expose().to_owned())
        };
        let b = KeyOwner::Name("B_KEY".to_owned());
        store.add(&b, "made-up-before").unwrap();
        let other = Added::OtherKeyStored("B_KEY".to_owned());
        assert_eq!(add(&server, &[]), Ok(other));
        assert_eq!(stored("B_KEY").as_deref(), Some("made-up-before"));
        assert_eq!(settings.read().unwrap().extensions.servers.len(), 0);

        assert_eq!(add(&server, &["B_KEY"]), Ok(Added::Yes));
        assert_eq!(stored("A_KEY").as_deref(), Some("made-up-1"));
        assert_eq!(stored("B_KEY").as_deref(), Some("made-up-2"));
        assert_eq!(
            fs::read_to_string(&settings.file).unwrap(),
            "[mcp.tracker]\ncommand = [\"/opt/tracker/serve\"]\n\
             credentials = [\"A_KEY\", \"B_KEY\"]\nhosts = [\"api.example.com\"]\n"
        );

        // The name is taken now, so no key is stored for another one of that name.
        let again = add(&new_server(&[("C_KEY", "made-up-3")]), &[]);
        assert!(again.unwrap_err().contains("a server of that name"));
        assert_eq!(stored("C_KEY"), None);
        let mut bad_host = NewServer {
            name: "other".to_owned(),
            ..new_server(&[("C_KEY", "made-up-3")])
        };
        bad_host.reach(vec!["https://api.example.com".to_owned()]);
        let why = add(&bad_host, &[]).unwrap_err();
        assert!(why.contains("mcp.other.hosts[0]"), "{why}");
        assert_eq!(stored("C_KEY"), None);
        let no_store = NewServer {
            name: "other".to_owned(),
            ..new_server(&[("C_KEY", "made-up-3")])
        };
        let why = no_store.add(&settings, None, &BTreeSet::new(), &SystemClock);
        assert!(why.unwrap_err().contains("HALTER_HOME"));
    }
}
