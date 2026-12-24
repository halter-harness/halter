//! Finds the program that a new MCP server's config names, and stores the keys that it gets.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

use halter_core::clock::Clock;
use halter_core::grant::SHORTEST_MASKED;
use halter_core::install_files::program_in;
use halter_core::key_store::{KeyOwner, KeyStore, KeyStoreError};
use halter_core::policy::{
    ChangeOutcome, LocalServer, PolicyChange, ServerPlace, ServerWorkspace, check_user_text,
    ends_like_a_credential, server_table,
};
use halter_core::sandbox_setting::SandboxSetting;
use serde_json::Value;

use crate::credentials::Credentials;
use crate::halter_home::home_folder;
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

/// The variables that have a program load code from elsewhere. A yes to a server covers its files,
/// and a value among its credentials is never shown.
const LOADS_CODE: [&str; 17] = [
    "BASH_ENV",
    "CLASSPATH",
    "ENV",
    "GIT_SSH_COMMAND",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "NODE_OPTIONS",
    "NODE_PATH",
    "PERL5LIB",
    "PERL5OPT",
    "PYTHONHOME",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "RUBYLIB",
    "RUBYOPT",
    "SHELLOPTS",
    "_JAVA_OPTIONS",
];

fn loads_code(variable: &str) -> bool {
    // Those of the system's loader, on Linux and on a Mac.
    let is_the_loaders = variable.starts_with("LD_") || variable.starts_with("DYLD_");
    is_the_loaders || LOADS_CODE.contains(&variable)
}

/// The variable for the key of the server `name` at an address: one that is not set, since a value
/// that is set would go to that address in the place of the key.
fn unset_key_name(name: &str, is_set: impl Fn(&str) -> bool) -> String {
    let mut key = key_name(name);
    while is_set(&key) {
        key = format!("MCP_{key}");
    }
    key
}

/// The folders of a user's own programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProgramFolders {
    home: Option<PathBuf>,
    /// Where `uv tool install` puts the programs of a package.
    of_uv: Option<PathBuf>,
}

impl ProgramFolders {
    /// The ones of this user.
    pub(crate) fn of_this_user() -> ProgramFolders {
        ProgramFolders::with(home_folder(), |name| std::env::var_os(name))
    }

    /// The ones of the user whose home folder is `home` and whose variables `value` looks up.
    fn with(home: Option<PathBuf>, value: impl Fn(&str) -> Option<OsString>) -> ProgramFolders {
        let folder = |name: &str| value(name).map(PathBuf::from).filter(|it| it.is_absolute());
        // The order is uv's own.
        let of_uv = folder("UV_TOOL_BIN_DIR")
            .or_else(|| folder("XDG_BIN_HOME"))
            .or_else(|| folder("XDG_DATA_HOME").map(|data| data.join("../bin")))
            .or_else(|| home.as_ref().map(|home| home.join(".local/bin")));
        ProgramFolders { home, of_uv }
    }

    /// The full path of a `word` that starts with `~/`, or none for any other.
    fn below_home(&self, word: &str) -> Option<PathBuf> {
        let below = word.strip_prefix("~/")?.trim_start_matches('/');
        Some(self.home.as_ref()?.join(below))
    }
}

/// Finds what runs the server of `config`, for a session in `workspace` whose commands `sandbox`
/// holds and the user whose programs are in `folders`, and starts nothing. Fails with a sentence on
/// why the server can't be set up.
pub(crate) fn find(
    config: &ServerConfig,
    workspace: &Path,
    sandbox: SandboxSetting,
    folders: &ProgramFolders,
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
    if let Some(variable) = keys.keys().find(|variable| loads_code(variable)) {
        return Err(format!(
            "That config sets {variable}, which can have the server run code that no review shows. \
             Take it out of the config."
        ));
    }
    let is_set = |name: &str| usable_credential(name, &Credentials::default()).is_ok();
    let is_hosted = matches!(runs, Runs::Hosted(_));
    let (keys, credentials) = if is_hosted {
        let key = unset_key_name(&name, is_set);
        let keys = keys.into_values().map(|value| (key.clone(), value));
        // One that is stored may be for another server, so it is asked for again.
        (keys.collect(), &Credentials::default())
    } else {
        (keys, credentials)
    };
    let (given, mut wanted) = given_and_wanted(&keys, credentials)?;
    let to_store = given.keys().next();
    if let (SandboxSetting::Outside, Some(key)) =
        (sandbox, to_store.or(wanted.first().map(|key| &key.name)))
    {
        return Err(format!(
            "Halter can't store {} from here. This session runs without a sandbox, so its commands \
             could read every stored key. Add {name} in a session with the sandbox, or set the \
             variable where Halter runs and take its value out of the config.",
            safe(key)
        ));
    }
    notes.extend(about_keys(&given));
    let place = match runs {
        Runs::Program(mut command) => {
            let program = found_program(&command[0], folders)?;
            command[0] = text_of(&program)?;
            local(command, &keys, folders)?
        }
        Runs::Package(package) => match installed(&package, &name, folders)? {
            Ok(program) => {
                let command = [text_of(&program)?].into_iter().chain(package.arguments);
                local(command.collect(), &keys, folders)?
            }
            Err(command) => return Ok(Found::NotInstalled(command)),
        },
        Runs::Hosted(url) => {
            // A key goes only to an address where nobody on the way can read it.
            let may_need_a_key = keys.is_empty() && url.to_ascii_lowercase().starts_with("https:");
            match sandbox {
                SandboxSetting::Os if may_need_a_key => wanted.push(WantedKey {
                    name: unset_key_name(&name, is_set),
                    is_optional: true,
                }),
                SandboxSetting::Outside if may_need_a_key => notes.push(format!(
                    "If {name} needs a key, add it in a session with the sandbox. This one has \
                     none, so its commands could read every stored key."
                )),
                SandboxSetting::Os | SandboxSetting::Outside => {}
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

/// Those of `keys` that have a value in the config, and those that have none anywhere.
fn given_and_wanted(
    keys: &BTreeMap<String, Option<Hidden>>,
    credentials: &Credentials,
) -> Result<(BTreeMap<String, Hidden>, Vec<WantedKey>), String> {
    let mut given = BTreeMap::new();
    let mut wanted = Vec::new();
    for (variable, value) in keys {
        match value {
            Some(Hidden(value)) if value.contains(['\n', '\r']) => {
                return Err(format!(
                    "The value of {} holds a line break, which no key of a server may have.",
                    safe(variable)
                ));
            }
            Some(value) => {
                given.insert(variable.clone(), value.clone());
            }
            None if usable_credential(variable, credentials).is_ok() => {}
            None => wanted.push(WantedKey {
                name: variable.clone(),
                is_optional: false,
            }),
        }
    }
    Ok((given, wanted))
}

/// What there is to know of the values that a config gives for `keys`, in sentences.
fn about_keys(keys: &BTreeMap<String, Hidden>) -> Vec<String> {
    let mut notes = Vec::new();
    for (name, key) in keys {
        let set = usable_credential(name, &Credentials::default());
        if set.is_ok_and(|set| set != *key.0) {
            notes.push(format!(
                "{name} is also set where Halter runs, and that value comes first."
            ));
        }
    }
    let is_no_key = |(name, key): &(&String, &Hidden)| {
        key.0.len() >= SHORTEST_MASKED && !ends_like_a_credential(name)
    };
    let others: Vec<String> = keys
        .iter()
        .filter(is_no_key)
        .map(|(name, _)| safe(name))
        .collect();
    if !others.is_empty() {
        notes.push(format!(
            "Halter can't tell a plain option from a key, so it treats {} as a credential too. In \
             every project, it then hides that value from the model, also in files. Take it out of \
             the config if the server works without it.",
            listed(&others)
        ));
    }
    notes
}

/// The program and arguments of `command`, as the policy file takes them for a server that gets
/// `keys`. Fails with a sentence when a path in it is no text.
fn local(
    command: Vec<String>,
    keys: &BTreeMap<String, Option<Hidden>>,
    folders: &ProgramFolders,
) -> Result<ServerPlace, String> {
    let in_full = |word: String| match folders.below_home(&word) {
        Some(path) => text_of(&path),
        None => Ok(word),
    };
    Ok(ServerPlace::Local(LocalServer {
        command: command.into_iter().map(in_full).collect::<Result<_, _>>()?,
        credentials: keys.keys().cloned().collect(),
        hosts: Vec::new(),
        workspace: ServerWorkspace::None,
        read: Vec::new(),
    }))
}

fn text_of(program: &Path) -> Result<String, String> {
    let text = program.to_str().map(str::to_owned);
    text.ok_or_else(|| "The path of that program is no UTF-8 text.".to_owned())
}

/// The file of a program that the user names as they would in a shell.
fn found_program(program: &str, folders: &ProgramFolders) -> Result<PathBuf, String> {
    if let Some(program) = folders.below_home(program) {
        return Ok(program);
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
    folders: &ProgramFolders,
) -> Result<Result<PathBuf, String>, String> {
    let (Some(home), Some(of_uv)) = (&folders.home, &folders.of_uv) else {
        return Err("HOME is not set, so Halter can't tell where the server would be.".to_owned());
    };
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
            Ok(python_program(package, of_uv).ok_or(command))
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
    let version = about["version"].as_str().unwrap_or_default();
    let is_wanted = |wanted: &String| npm_version_is(version, wanted);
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

/// Whether the installed `version` is what npm installs for `wanted`: that version, one of those
/// that a part of it such as `2` stands for, or any where it is a tag such as `next`.
fn npm_version_is(version: &str, wanted: &str) -> bool {
    let wanted = wanted.strip_prefix('v').unwrap_or(wanted);
    if !wanted.starts_with(|c: char| c.is_ascii_digit()) {
        return true;
    }
    let parts = wanted
        .split('.')
        .take_while(|part| !matches!(*part, "x" | "X"));
    let wanted = parts.collect::<Vec<_>>().join(".");
    let after = version.strip_prefix(&wanted);
    let is_whole = wanted.split('.').count() >= 3;
    after.is_some_and(|after| after.is_empty() || (!is_whole && after.starts_with('.')))
}

/// The program that `uv tool install` puts in the folder `of_uv` for the package, or none when it
/// is not there in the wanted version, or belongs to another package.
fn python_program(package: &PackageProgram, of_uv: &Path) -> Option<PathBuf> {
    let name = package.program.as_ref().unwrap_or(&package.package);
    let program = fs::canonicalize(of_uv.join(name)).ok()?;
    // As in `tools/NAME/bin/PROGRAM`, beside `tools/NAME/lib/python3.13/site-packages`.
    let libraries = fs::read_dir(program.parent()?.parent()?.join("lib")).ok()?;
    let mut installed = libraries
        .filter_map(Result::ok)
        .filter_map(|library| fs::read_dir(library.path().join("site-packages")).ok())
        .flat_map(|packages| packages.filter_map(Result::ok));
    let is_it = |folder: fs::DirEntry| {
        let folder = folder.file_name();
        let about = folder.to_str().and_then(|it| it.strip_suffix(".dist-info"));
        let about = about.and_then(|about| about.rsplit_once('-'));
        about.is_some_and(|(name, version)| {
            let wanted = package.version.as_deref();
            plain_name(name) == plain_name(&package.package)
                && wanted.is_none_or(|wanted| without_zeros(version) == without_zeros(wanted))
        })
    };
    installed.any(is_it).then_some(program)
}

/// A Python package's name in the one form that all its spellings share.
fn plain_name(name: &str) -> String {
    name.to_ascii_lowercase().replace(['-', '.'], "_")
}

/// A Python version without the zeros at its end, which change nothing: `1.2` is `1.2.0`.
fn without_zeros(version: &str) -> &str {
    let mut version = version;
    while let Some(shorter) = version.strip_suffix(".0") {
        version = shorter;
    }
    version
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
            self.find_with(&config, SandboxSetting::Os, &Credentials::default())
        }

        fn find_with(
            &self,
            config: &ServerConfig,
            sandbox: SandboxSetting,
            credentials: &Credentials,
        ) -> Result<Found, String> {
            let folders = ProgramFolders::with(Some(self.0.clone()), |_| None);
            find(config, Path::new(PROJECT), sandbox, &folders, credentials)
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
        let notes = home.0.join("notes").to_str().unwrap().to_owned();
        assert_eq!(
            home.command("/opt/serve ~//notes ~x"),
            ["/opt/serve", &notes, "~x"]
        );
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
        about(r#""dist/serve.js""#, "1.12.0");
        assert_eq!(home.find(wanted), install(command));
        for version in ["1", "v1", "1.12", "1.x", "1.12.0", "next"] {
            let config = format!("npx @acme/tracker@{version}");
            assert_eq!(home.command(&config), [program], "{version}");
        }
        for version in ["2", "1.1", "1.2.x", "1.12.01", "1.12.0-rc.1"] {
            let config = format!("npx @acme/tracker@{version}");
            let found = home.find(&config);
            assert!(matches!(found, Ok(Found::NotInstalled(_))), "{version}");
        }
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
    fn a_package_file_of_one_megabyte_is_read_and_a_larger_one_is_not() {
        let home = Home::new("npm-size");
        let package = "mcp/tracker/node_modules/tracker";
        home.file(&format!("{package}/serve.js"), "");
        for (size, is_found) in [(1 << 20, true), ((1 << 20) + 1, false)] {
            let about = r#"{"version": "1.2.0", "bin": "serve.js"}"#;
            let padded = about.to_owned() + &" ".repeat(size - about.len());
            home.file(&format!("{package}/package.json"), &padded);
            let is_missing = matches!(home.find("npx tracker"), Ok(Found::NotInstalled(_)));
            assert_ne!(is_missing, is_found, "{size}");
        }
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
        let packages = home.0.join(format!("{tool}/lib/python3.13/site-packages"));
        let any = "uvx --from mcp-server.git serve";
        let without_version = install("uv tool install mcp-server.git");
        assert_eq!(home.find(any), without_version);
        // A program of the same name that belongs to another package.
        fs::create_dir_all(packages.join("other-1.2.dist-info")).unwrap();
        assert_eq!(home.find(any), without_version);
        fs::create_dir_all(packages.join("mcp_server_git-1.1.dist-info")).unwrap();
        assert_eq!(home.find(wanted), install(command));
        fs::rename(
            packages.join("mcp_server_git-1.1.dist-info"),
            packages.join("MCP_server.git-1.2.0.dist-info"),
        )
        .unwrap();
        let program = program.to_str().unwrap();
        assert_eq!(home.command(wanted), [program, "a"]);
        assert_eq!(home.command(any), [program]);
    }

    #[test]
    fn the_folder_of_uv_is_looked_up_as_uv_does() {
        let order = [
            ("UV_TOOL_BIN_DIR", "/a", "/a"),
            ("XDG_BIN_HOME", "/b", "/b"),
            ("XDG_DATA_HOME", "/c/share", "/c/share/../bin"),
        ];
        let home = Some(PathBuf::from("/home/dev"));
        for first in 0..=order.len() {
            let value = |name: &str| {
                let mut set = order[first..].iter();
                let it = set.find(|(variable, ..)| *variable == name);
                it.map(|(_, value, _)| (*value).into())
            };
            let folders = ProgramFolders::with(home.clone(), value);
            let expected = order.get(first).map_or("/home/dev/.local/bin", |it| it.2);
            assert_eq!(folders.of_uv, Some(expected.into()));
        }
        let relative = ProgramFolders::with(home, |_| Some("bin".into()));
        assert_eq!(relative.of_uv, Some("/home/dev/.local/bin".into()));
        assert_eq!(ProgramFolders::with(None, |_| None).of_uv, None);
    }

    #[test]
    fn a_session_without_a_sandbox_stores_no_key() {
        let home = Home::new("outside");
        let find = |config: &str, credentials: &Credentials| {
            let config = read_config(config).unwrap();
            home.find_with(&config, SandboxSetting::Outside, credentials)
        };
        let none = Credentials::default();
        let given = r#"{"command": "/opt/serve", "env": {"A_KEY": "made-up"}}"#;
        let lacks = format!(r#"{{"command": "/opt/serve", "env": {{"{NEVER_SET}": ""}}}}"#);
        for (config, key) in [(given, "A_KEY"), (lacks.as_str(), NEVER_SET)] {
            let why = find(config, &none).unwrap_err();
            assert!(
                why.contains(&format!("can't store {key} from here")),
                "{why}"
            );
            assert!(!why.contains("made-up"));
        }
        let set = r#"{"command": "/opt/serve", "env": {"PATH": ""}}"#;
        assert!(find(set, &none).is_ok());
        let Ok(Found::Server(hosted)) = find("https://mcp.tracker.example/mcp", &none) else {
            panic!("a server at an address is never looked for");
        };
        assert_eq!(hosted.wanted, []);
        assert!(hosted.notes[0].contains("could read every stored key"));
        let on_this_machine = find("http://127.0.0.1:80/mcp", &none);
        assert!(matches!(on_this_machine, Ok(Found::Server(server)) if server.notes.is_empty()));
    }

    #[test]
    fn a_plain_option_is_said_to_count_as_a_credential() {
        let home = Home::new("options");
        let config = r#"{"command": "/opt/serve", "env":
            {"NODE_ENV": "production", "PORT": "80", "A_KEY": "made-up-key"}}"#;
        let Ok(Found::Server(server)) = home.find(config) else {
            panic!("a full path is never looked for");
        };
        let [note] = server.notes.as_slice() else {
            panic!("{:?}", server.notes);
        };
        assert!(
            note.contains("so it treats NODE_ENV as a credential too"),
            "{note}"
        );
    }

    #[test]
    fn a_server_is_asked_about_each_key_that_has_no_value_yet() {
        let home = Home::new("keys");
        let config = format!(
            r#"{{"command": "/opt/serve", "timeout": 1,
                "env": {{"{NEVER_SET}": "", "PATH": "made-up", "HOME": "$HOME"}}}}"#
        );
        let config = read_config(&config).unwrap();
        let find =
            |credentials: &Credentials| home.find_with(&config, SandboxSetting::Os, credentials);
        let Found::Server(server) = find(&Credentials::default()).unwrap() else {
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
            let found = find(credentials);
            let Ok(Found::Server(server)) = found else {
                panic!("{found:?}");
            };
            assert_eq!(server.wanted, []);
        });
        for name in ["NODE_OPTIONS", "LD_PRELOAD", "DYLD_INSERT_LIBRARIES"] {
            let config = format!(r#"{{"command": "/a", "env": {{"{name}": "made-up"}}}}"#);
            let why = home.find(&config).unwrap_err();
            assert!(why.contains(&format!("sets {name}, which can")), "{why}");
        }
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
        let set = ["A_TOKEN", "MCP_A_TOKEN"];
        let name = |set: &[&str]| unset_key_name("a", |name| set.contains(&name));
        assert_eq!(name(&[]), "A_TOKEN");
        assert_eq!(name(&set[..1]), "MCP_A_TOKEN");
        assert_eq!(name(&set), "MCP_MCP_A_TOKEN");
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
