//! Reads what a user gives to set up an MCP server: the JSON config of its README, its command or
//! its address.

use std::collections::BTreeMap;
use std::fmt;

use halter_core::policy::server_name_for;
use serde_json::{Map, Value};

use crate::key_in_word::before_a_key;
use crate::page_lines::{listed, safe};

/// The keys that hold the servers in the configs of other programs.
const LISTS_OF_SERVERS: [&str; 3] = ["mcpServers", "servers", "mcp"];

/// The names for a place that say nothing of whose it is.
const COMMON_HOST_PARTS: [&str; 4] = ["mcp", "www", "api", "app"];

/// The text of a key. No `Debug` output shows it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Hidden(pub(crate) String);

impl fmt::Debug for Hidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Hidden")
    }
}

/// An MCP server as its config describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerConfig {
    /// The name it gets in the policy file.
    pub(crate) name: String,
    pub(crate) runs: Runs,
    /// The variables that it gets, each with the value in the config. One without a value there
    /// has none.
    pub(crate) keys: BTreeMap<String, Option<Hidden>>,
    /// What the config also says and Halter has no use for, by name.
    pub(crate) left_out: Vec<String>,
}

/// What runs a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Runs {
    /// A program, with its arguments.
    Program(Vec<String>),
    /// A program of a package, which the config would have downloaded at each start.
    Package(PackageProgram),
    /// Someone else, at this address.
    Hosted(String),
}

/// A program of a published package, with its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackageProgram {
    pub(crate) from: PackageSource,
    pub(crate) package: String,
    /// The version that the config names, if it names one.
    pub(crate) version: Option<String>,
    /// The program, where the config names one that may be called otherwise than the package.
    pub(crate) program: Option<String>,
    pub(crate) arguments: Vec<String>,
}

/// Where a package is published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PackageSource {
    /// The npm registry, which `npx` runs packages from.
    Npm,
    /// The Python package index, which `uvx` runs packages from.
    Python,
}

/// Why a text is no server's config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoConfig {
    /// It is JSON that goes on, as while its lines still arrive.
    Unfinished,
    /// The reason, in a sentence that quotes no value.
    Because(String),
}

fn because<T>(why: impl AsRef<str>) -> Result<T, NoConfig> {
    // It may quote a name from the config.
    Err(NoConfig::Because(safe(why.as_ref())))
}

/// Reads the config of one server.
pub(crate) fn read_config(text: &str) -> Result<ServerConfig, NoConfig> {
    let text = text.trim();
    if text.starts_with('{') {
        return from_json(object(text)?);
    }
    if is_an_entry(text) {
        return from_json(object_around(text)?);
    }
    if text.contains("://") && !text.contains(char::is_whitespace) {
        return Ok(ServerConfig {
            name: name_of_address(text),
            runs: Runs::Hosted(text.to_owned()),
            keys: BTreeMap::new(),
            left_out: Vec::new(),
        });
    }
    let mut words = words(text)?;
    let assigned = words.iter().take_while(|word| assignment(word).is_some());
    let count = assigned.count();
    let keys = words
        .drain(..count)
        .filter_map(|word| assignment(&word).map(|(name, value)| (name.to_owned(), given(value))))
        .collect();
    let runs = runs(words)?;
    Ok(ServerConfig {
        name: name_of_program(&runs),
        runs,
        keys,
        left_out: Vec::new(),
    })
}

/// The variable and the value of a word such as `KEY=value`.
pub(crate) fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    let is_name = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    (!name.is_empty() && name.chars().all(is_name)).then_some((name, value))
}

/// Whether `text` is an entry of a JSON object without the braces around it, as many a README shows
/// a server: a name in quotes and a colon.
pub(crate) fn is_an_entry(text: &str) -> bool {
    let name = text.trim_start().strip_prefix('"');
    let after = name.and_then(|name| name.split_once('"'));
    after.is_some_and(|(_, after)| after.trim_start().starts_with(':'))
}

fn object(text: &str) -> Result<Map<String, Value>, NoConfig> {
    match serde_json::from_str(text) {
        Ok(object) => Ok(object),
        Err(error) if error.is_eof() => Err(NoConfig::Unfinished),
        Err(error) => because(format!(
            "That is not valid JSON: something is wrong at line {}, column {}.",
            error.line(),
            error.column()
        )),
    }
}

/// The object that `entry` belongs to.
fn object_around(entry: &str) -> Result<Map<String, Value>, NoConfig> {
    let open = format!("{{{}", entry.trim_end_matches(','));
    match object(&open) {
        // Only the last brace may be missing.
        Err(NoConfig::Unfinished) => object(&(open + "}")).map_err(|_| NoConfig::Unfinished),
        read => read,
    }
}

fn from_json(config: Map<String, Value>) -> Result<ServerConfig, NoConfig> {
    let (name, mut server) = only_server(config)?;
    let url = text_of(&mut server, "url")?;
    let command = text_of(&mut server, "command")?;
    let mut keys = values(&mut server, "env")?;
    let (runs, given_name) = match (command, url) {
        (Some(command), None) => {
            let mut words = vec![command];
            words.extend(arguments(&mut server)?);
            let runs = runs(words)?;
            let name = name_of_program(&runs);
            (runs, name)
        }
        (None, Some(url)) => {
            // Nothing is started that could get them.
            if !std::mem::take(&mut keys).is_empty() {
                server.insert("env".to_owned(), Value::Null);
            }
            let name = name_of_address(&url);
            (Runs::Hosted(url), name)
        }
        (Some(_), Some(_)) | (None, None) => {
            return because(
                "That config needs either a command, for a program, or a url, for a server at an \
                 address.",
            );
        }
    };
    let name = name.map_or(given_name, |name| server_name_for(&name));
    for (header, value) in values(&mut server, "headers")? {
        keys.insert(key_name(&name), bearer_key(&header, value)?);
    }
    if text_of(&mut server, "type")?.as_deref() == Some("sse") {
        return because(
            "Halter can't use that server: it speaks SSE, an older form of MCP. Look for its \
             address for Streamable HTTP, which often ends in /mcp.",
        );
    }
    if server.contains_key("cwd") {
        return because(
            "That config starts the server in a folder of its own (cwd), which Halter can't do. \
             Take cwd out if the server works without it.",
        );
    }
    Ok(ServerConfig {
        name,
        runs,
        keys,
        left_out: server.into_iter().map(|(name, _)| name).collect(),
    })
}

/// The settings of the only server in `config`, with its name where the config gives it one.
fn only_server(
    mut config: Map<String, Value>,
) -> Result<(Option<String>, Map<String, Value>), NoConfig> {
    if config.contains_key("command") || config.contains_key("url") {
        return Ok((None, config));
    }
    // Some programs keep `servers` under `mcp`.
    while let Some(list) = LISTS_OF_SERVERS
        .iter()
        .find(|list| config.get(**list).is_some_and(is_a_list_of_servers))
        && let Some(Value::Object(inner)) = config.remove(*list)
    {
        config = inner;
    }
    let names: Vec<String> = config.keys().cloned().collect();
    if names.len() > 1 {
        return because(format!(
            "That config has {} servers: {}. Add one at a time.",
            names.len(),
            listed(&names)
        ));
    }
    match config.into_iter().next() {
        Some((name, Value::Object(server))) => Ok((Some(name), server)),
        _ => because("There is no MCP server in that config."),
    }
}

/// Whether `value` holds servers, and is not itself the server that has this name.
fn is_a_list_of_servers(value: &Value) -> bool {
    let inner = value.as_object();
    inner.is_some_and(|inner| !(inner.contains_key("command") || inner.contains_key("url")))
}

fn text_of(server: &mut Map<String, Value>, key: &str) -> Result<Option<String>, NoConfig> {
    match server.remove(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => because(format!(
            "The value of {key} in that config has to be a text."
        )),
    }
}

fn arguments(server: &mut Map<String, Value>) -> Result<Vec<String>, NoConfig> {
    let words = match server.remove("args") {
        None => Some(Vec::new()),
        Some(Value::Array(words)) => words
            .into_iter()
            .map(|word| word.as_str().map(str::to_owned))
            .collect(),
        Some(_) => None,
    };
    match words {
        Some(words) => Ok(words),
        None => because("The value of args in that config has to be a list of texts."),
    }
}

/// The values under `key`, such as `env`, each by its name.
fn values(
    server: &mut Map<String, Value>,
    key: &str,
) -> Result<BTreeMap<String, Option<Hidden>>, NoConfig> {
    let Some(value) = server.remove(key) else {
        return Ok(BTreeMap::new());
    };
    let Value::Object(values) = value else {
        return because(format!(
            "The value of {key} in that config has to be a list of names, each with a value."
        ));
    };
    let mut read = BTreeMap::new();
    for (name, value) in values {
        let value = match value {
            Value::String(text) => text,
            Value::Bool(_) | Value::Number(_) => value.to_string(),
            Value::Null => String::new(),
            Value::Array(_) | Value::Object(_) => {
                return because(format!(
                    "The value of {name} under {key} in that config has to be a text."
                ));
            }
        };
        read.insert(name, given(&value));
    }
    Ok(read)
}

/// The key that the header `name` sends, or none where its `value` in the config only stands in for
/// one. Fails for every header but the one that sends a server its key.
fn bearer_key(name: &str, value: Option<Hidden>) -> Result<Option<Hidden>, NoConfig> {
    let is_the_one = name.eq_ignore_ascii_case("authorization");
    match value {
        None if is_the_one => return Ok(None),
        Some(Hidden(value)) if is_the_one => {
            let start = value.get(..BEARER.len());
            if start.is_some_and(|start| start.eq_ignore_ascii_case(BEARER)) {
                return Ok(given(&value[BEARER.len()..]));
            }
        }
        _ => {}
    }
    because(format!(
        "Halter sends a server its key only as \"Authorization: Bearer …\", so it can't send the \
         header {name} of that config."
    ))
}

const BEARER: &str = "Bearer ";

/// The variable that holds the key for the server `name` at an address.
pub(crate) fn key_name(name: &str) -> String {
    let name = name.to_ascii_uppercase().replace('-', "_");
    // No variable starts with a digit.
    let start = if name.starts_with(|c: char| c.is_ascii_digit()) {
        "MCP_"
    } else {
        ""
    };
    format!("{start}{name}_TOKEN")
}

/// `value` as a config gives it, or none where it only stands in for one.
fn given(value: &str) -> Option<Hidden> {
    let value = value.trim();
    let small = value.to_ascii_lowercase();
    let is_filler = |c: char| matches!(c, 'x' | '*' | '.' | '…');
    let stands_in = small.chars().all(is_filler)
        || small.starts_with('$')
        || (small.starts_with('<') && small.ends_with('>'))
        || (small.starts_with('[') && small.ends_with(']'))
        || small.contains("{{")
        || ["your", "my", "insert", "enter", "paste", "replace"]
            .iter()
            .any(|word| {
                let rest = small.strip_prefix(word);
                rest.is_some_and(|rest| rest.starts_with(['-', '_', ' ']))
            });
    (!stands_in).then(|| Hidden(value.to_owned()))
}

/// What the command `words` runs. `npx` and `uvx` are read for the package they would download.
fn runs(words: Vec<String>) -> Result<Runs, NoConfig> {
    // A whole command can stand where only its program belongs.
    let program = words.first().map(|program| program.split_whitespace());
    let arguments = words.iter().skip(1).map(String::as_str);
    if let Some(before) = before_a_key(program.into_iter().flatten().chain(arguments)) {
        return because(format!(
            "That command has a key in it, after {before}. policy.toml would hold it, and every \
             program on this machine could read it while the server runs. Most servers take the \
             key as a variable too: give it under env in a JSON config."
        ));
    }
    let mut rest = words.iter().map(String::as_str);
    let Some(program) = rest.next().filter(|program| !program.is_empty()) else {
        return because("That names no program.");
    };
    let package = match program.rsplit('/').next() {
        Some("npx") => npm_package(rest),
        Some("uvx") => python_package(rest),
        _ => return Ok(Runs::Program(words)),
    };
    match package {
        Some(package) => Ok(Runs::Package(package)),
        None => because(format!(
            "Halter can't tell which package that {program} command runs. Install the server \
             yourself at a fixed version, then enter the path of its program."
        )),
    }
}

fn npm_package<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<PackageProgram> {
    let mut named = None;
    let first = loop {
        match words.next()? {
            "-y" | "--yes" | "-q" | "--quiet" | "--" => {}
            "-p" | "--package" if named.is_none() => named = Some(words.next()?),
            word => match word.strip_prefix("--package=") {
                Some(package) if named.is_none() => named = Some(package),
                Some(_) => return None,
                None => break word,
            },
        }
    };
    let (package, version) = split_version(named.unwrap_or(first), "@")?;
    let scoped = package
        .strip_prefix('@')
        .map_or(Some(("scope", package)), |rest| rest.split_once('/'));
    let (scope, name) = scoped?;
    let is_plain = is_plain_word(scope) && is_plain_word(name);
    (is_plain && (named.is_none() || is_plain_word(first))).then(|| PackageProgram {
        from: PackageSource::Npm,
        package: package.to_owned(),
        version,
        program: named.map(|_| first.to_owned()),
        arguments: words.map(str::to_owned).collect(),
    })
}

fn python_package<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<PackageProgram> {
    let mut named = None;
    let first = loop {
        match words.next()? {
            "-q" | "--quiet" | "--" => {}
            "--from" if named.is_none() => named = Some(words.next()?),
            word => match word.strip_prefix("--from=") {
                Some(package) if named.is_none() => named = Some(package),
                Some(_) => return None,
                None => break word,
            },
        }
    };
    let package = named.unwrap_or(first);
    let between = if package.contains("==") { "==" } else { "@" };
    let (package, version) = split_version(package, between)?;
    (is_plain_word(package) && (named.is_none() || is_plain_word(first))).then(|| PackageProgram {
        from: PackageSource::Python,
        package: package.to_owned(),
        version,
        program: named.map(|_| first.to_owned()),
        arguments: words.map(str::to_owned).collect(),
    })
}

/// A package's name and its version, which stand on the two sides of `between`. The newest version
/// counts as none. None when the version is no plain word, such as a range or an address.
fn split_version<'a>(package: &'a str, between: &str) -> Option<(&'a str, Option<String>)> {
    // The name of a scope starts with the sign that comes before a version.
    let Some(at) = package.rfind(between).filter(|&at| at > 0) else {
        return Some((package, None));
    };
    let version = &package[at + between.len()..];
    let is_newest = version == "latest";
    is_plain_word(version).then(|| {
        let version = (!is_newest).then(|| version.to_owned());
        (&package[..at], version)
    })
}

/// Whether `word` can stand in a command that the user copies into a shell, and in a path, as it
/// is: it holds letters, digits and `.`, `_`, `+` and `-`, and starts with a letter or a digit.
fn is_plain_word(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_alphanumeric())
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

fn name_of_program(runs: &Runs) -> String {
    let program = match runs {
        Runs::Program(words) => words.first().map(String::as_str),
        Runs::Package(package) => Some(package.package.as_str()),
        Runs::Hosted(url) => return name_of_address(url),
    };
    let last = program.unwrap_or_default().rsplit('/').next();
    server_name_for(last.unwrap_or_default())
}

/// What a server at `url` is called: the part of its host that says whose it is, such as `linear`
/// for `https://mcp.linear.app/mcp`.
fn name_of_address(url: &str) -> String {
    let after = url.split_once("://").map_or(url, |(_, after)| after);
    let host = after.split(['/', ':', '?', '#']).next().unwrap_or_default();
    // A part of an address in numbers says nothing.
    if host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return "server".to_owned();
    }
    let parts: Vec<&str> = host.split('.').collect();
    let own = &parts[..parts.len().saturating_sub(1).max(1)];
    let mut telling = own.iter().rev();
    let name = telling.find(|part| !COMMON_HOST_PARTS.contains(part));
    server_name_for(name.unwrap_or(&own[0]))
}

/// The words of a command, split as a shell splits them. A quote or a `\` keeps a space in a word.
fn words(text: &str) -> Result<Vec<String>, NoConfig> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match (quote, letter) {
            (Some(open), letter) if letter == open => quote = None,
            (None, '\'' | '"') => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            (Some('"'), '\\') => match letters.next() {
                Some('\n') => {}
                Some(next) => {
                    let word = word.get_or_insert_default();
                    // It stays before a letter that means nothing else there.
                    if !matches!(next, '"' | '\\' | '$' | '`') {
                        word.push('\\');
                    }
                    word.push(next);
                }
                None => return because("A quote in that command is never closed."),
            },
            (Some('"'), '$' | '`') => {
                return because(format!(
                    "Halter starts a server without a shell, so its command can't hold {letter} in \
                     double quotes. Put the value itself there, or use single quotes if the \
                     server is to get {letter}."
                ));
            }
            (None, '\\') => match letters.next() {
                // A long command goes on in the next line after a `\`.
                Some('\n') => {}
                Some(next) => word.get_or_insert_default().push(next),
                None => return because("That command ends in the middle of a word."),
            },
            (None, letter) if letter.is_whitespace() => words.extend(word.take()),
            (None, '|' | '&' | ';' | '<' | '>' | '`' | '$' | '(' | ')') => {
                return because(format!(
                    "Halter starts a server without a shell, so its command can't hold {letter}. \
                     Put it in single quotes if it is part of a word."
                ));
            }
            (_, letter) => word.get_or_insert_default().push(letter),
        }
    }
    if quote.is_some() {
        return because("A quote in that command is never closed.");
    }
    words.extend(word);
    Ok(words)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn hidden(value: &str) -> Hidden {
        Hidden(value.to_owned())
    }

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|&word| word.to_owned()).collect()
    }

    fn keys(keys: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<Hidden>> {
        let owned = |(name, value): &(&str, Option<&str>)| ((*name).to_owned(), value.map(hidden));
        keys.iter().map(owned).collect()
    }

    fn package(from: PackageSource, package: &str, version: Option<&str>) -> PackageProgram {
        PackageProgram {
            from,
            package: package.to_owned(),
            version: version.map(str::to_owned),
            program: None,
            arguments: Vec::new(),
        }
    }

    fn why_not(text: &str) -> String {
        match read_config(text) {
            Err(NoConfig::Because(why)) => why,
            other => panic!("{text} is read as {other:?}"),
        }
    }

    #[test]
    fn the_config_of_a_readme_is_read_in_each_of_its_shapes() {
        let server = r#"{"command": "npx", "args": ["-y", "linear-mcp@2.3.1", "--all"],
            "env": {"LINEAR_API_KEY": "made-up", "PORT": 80, "B": ""}, "timeout": 5}"#;
        let named = format!(r#"{{"Linear App": {server}}}"#);
        let expected = ServerConfig {
            name: "linear-app".to_owned(),
            runs: Runs::Package(PackageProgram {
                arguments: owned(&["--all"]),
                ..package(PackageSource::Npm, "linear-mcp", Some("2.3.1"))
            }),
            keys: keys(&[
                ("B", None),
                ("LINEAR_API_KEY", Some("made-up")),
                ("PORT", Some("80")),
            ]),
            left_out: vec!["timeout".to_owned()],
        };
        for config in [
            named.clone(),
            format!(r#"{{"mcpServers": {named}}}"#),
            format!(r#"  {{"servers": {named}, "inputs": []}}"#),
            format!(r#"{{"mcp": {{"servers": {named}}}}}"#),
            format!(r#""Linear App": {server}"#),
            format!(r#""Linear App" : {server},"#),
            format!(r#""mcpServers": {named}}}"#).replacen('"', r#"{""#, 1),
        ] {
            assert_eq!(read_config(&config), Ok(expected.clone()), "{config}");
        }
        let nameless = ServerConfig {
            name: "linear-mcp".to_owned(),
            ..expected
        };
        assert_eq!(read_config(server), Ok(nameless));
        let called_mcp = r#"{"mcpServers": {"mcp": {"command": "/opt/serve"}}}"#;
        assert_eq!(read_config(called_mcp).unwrap().name, "mcp");
    }

    #[test]
    fn a_server_at_an_address_gets_the_key_of_its_header() {
        for (headers, expected) in [
            (r#"{"Authorization": "Bearer made-up"}"#, Some("made-up")),
            (r#"{"authorization": "bearer ${TOKEN}"}"#, None),
            (r#"{"Authorization": "${TOKEN}"}"#, None),
        ] {
            let config = format!(
                r#"{{"mcpServers": {{"9-lives": {{"type": "http", "url": "https://a.example/mcp",
                    "env": {{"A": "b"}}, "headers": {headers}}}}}}}"#
            );
            assert_eq!(
                read_config(&config),
                Ok(ServerConfig {
                    name: "9-lives".to_owned(),
                    runs: Runs::Hosted("https://a.example/mcp".to_owned()),
                    keys: keys(&[("MCP_9_LIVES_TOKEN", expected)]),
                    left_out: vec!["env".to_owned()],
                })
            );
        }
        for headers in [
            r#"{"X-Api-Key": "made-up"}"#,
            r#"{"X-Api-Key": ""}"#,
            r#"{"X-Api-Key": "Bearer made-up"}"#,
            r#"{"Authorization": "Basic made-up"}"#,
            r#"{"Authorization": "made"}"#,
        ] {
            let config = format!(r#"{{"url": "https://a.example/mcp", "headers": {headers}}}"#);
            let why = why_not(&config);
            assert!(why.contains("only as"), "{why}");
            assert!(!why.contains("made"), "{why}");
        }
    }

    #[test]
    fn a_server_at_an_address_is_called_what_its_host_says() {
        for (url, name) in [
            ("https://mcp.linear.app/mcp", "linear"),
            ("https://docs.mcp.example.com:8443?x=y", "example"),
            ("https://mcp.dev", "mcp"),
            ("https://linear", "linear"),
            ("http://127.0.0.1:8080/mcp", "server"),
        ] {
            let config = read_config(url).unwrap();
            assert_eq!(config.name, name, "{url}");
            assert_eq!(config.runs, Runs::Hosted(url.to_owned()));
        }
    }

    #[test]
    fn a_command_is_split_as_a_shell_splits_it() {
        let command =
            "A_KEY='made up' B=  \"/opt/my server/Serve_1\" --say 'a \"b\"' c\\ d \\\n '' \"\\\"\"";
        assert_eq!(
            read_config(command),
            Ok(ServerConfig {
                name: "serve-1".to_owned(),
                runs: Runs::Program(owned(&[
                    "/opt/my server/Serve_1",
                    "--say",
                    "a \"b\"",
                    "c d",
                    "",
                    "\"",
                ])),
                keys: keys(&[("A_KEY", Some("made up")), ("B", None)]),
                left_out: Vec::new(),
            })
        );
        let quoted = read_config(r#"serve "\d+\$\`\"\\" '$A\d'"#).unwrap();
        let expected = owned(&["serve", r#"\d+$`"\"#, r"$A\d"]);
        assert_eq!(quoted.runs, Runs::Program(expected));
        let in_two_lines = read_config("serve \"a\\\nb\"").unwrap();
        assert_eq!(in_two_lines.runs, Runs::Program(owned(&["serve", "ab"])));
        for (command, part) in [
            ("serve 'a", "never closed"),
            ("serve \\", "in the middle"),
            ("serve | tee log", "can't hold |"),
            ("serve $HOME", "can't hold $"),
            ("serve \"$HOME/notes\"", "can't hold $ in double quotes"),
            ("serve \"`id`\"", "can't hold ` in double quotes"),
            ("serve \"a\\", "never closed"),
            ("A=b", "no program"),
            ("''", "no program"),
        ] {
            let why = why_not(command);
            assert!(why.contains(part), "{command}: {why}");
        }
    }

    #[test]
    fn a_package_is_read_from_the_command_that_would_download_it() {
        use PackageSource::{Npm, Python};
        let with = |program: &str, package: PackageProgram| PackageProgram {
            program: Some(program.to_owned()),
            ..package
        };
        for (command, expected) in [
            (
                "npx --yes @acme/tracker@1.0.0-rc.1",
                package(Npm, "@acme/tracker", Some("1.0.0-rc.1")),
            ),
            (
                "/usr/bin/npx -y -q -- @acme/tracker",
                package(Npm, "@acme/tracker", None),
            ),
            ("npx tracker@latest", package(Npm, "tracker", None)),
            (
                "npx -p tracker@2 serve",
                with("serve", package(Npm, "tracker", Some("2"))),
            ),
            (
                "npx --package=tracker serve",
                with("serve", package(Npm, "tracker", None)),
            ),
            (
                "uvx mcp-server-git@1.2",
                package(Python, "mcp-server-git", Some("1.2")),
            ),
            (
                "uvx -q tracker==1.2",
                package(Python, "tracker", Some("1.2")),
            ),
            (
                "uvx --from tracker==1.2 serve",
                with("serve", package(Python, "tracker", Some("1.2"))),
            ),
            (
                "uvx --from=tracker serve",
                with("serve", package(Python, "tracker", None)),
            ),
        ] {
            let config = read_config(command).unwrap();
            assert_eq!(config.runs, Runs::Package(expected), "{command}");
        }
        assert_eq!(read_config("npx @acme/tracker").unwrap().name, "tracker");
        for command in [
            "npx",
            "npx -y",
            "npx -c serve",
            "npx tracker@^1.0.0",
            "npx https:tracker",
            "npx @acme",
            "npx @acme/../tracker",
            "npx .hidden",
            "npx -p a -p b serve",
            "npx --package=a --package=b serve",
            "npx -p a --serve",
            "uvx --python 3.12 tracker",
            "uvx --from git+https://a.example tracker",
            "uvx --from a --from b c",
            "uvx --from=a --from=b c",
            "uvx --from a --serve",
            "uvx --from a ../serve",
            "npx -p a /bin/serve",
            "uvx tracker@a/b",
            "uvx 'tracker;b'",
        ] {
            let why = why_not(command);
            assert!(why.contains("can't tell which package"), "{command}: {why}");
        }
    }

    #[test]
    fn what_only_stands_in_for_a_key_counts_as_none() {
        for value in [
            "",
            " ",
            "xxxx",
            "***",
            "...",
            "$TOKEN",
            "${input:token}",
            "<your key>",
            "[token]",
            "{{ token }}",
            "YOUR_API_KEY",
            "your-key-here",
            "my-secret",
            "Insert key",
            "enter_key",
            "paste your key",
            "replace-me",
        ] {
            assert_eq!(given(value), None, "{value}");
        }
        for value in [
            "made-up",
            "x1",
            "yours",
            "mystery",
            " made up ",
            "<made",
            "up>",
            "[made",
            "up]",
        ] {
            assert_eq!(given(value), Some(hidden(value.trim())));
        }
    }

    #[test]
    fn a_config_that_no_server_can_be_made_of_is_refused_with_the_reason() {
        for (config, part) in [
            (r#"{"a": 1,}"#, "line 1, column 9"),
            ("{}", "no MCP server"),
            (r#"{"mcpServers": {}}"#, "no MCP server"),
            (r#"{"a": 1}"#, "no MCP server"),
            (r#"{"a": {}, "b\u0007": {}}"#, "2 servers: a, b"),
            (r#"{"a": {}}"#, "either a command"),
            (r#"{"command": "a", "url": "b"}"#, "either a command"),
            (r#"{"command": ["a"]}"#, "command"),
            (r#"{"command": "a", "args": "b"}"#, "args"),
            (r#"{"command": "a", "args": [1]}"#, "args"),
            (r#"{"command": "a", "env": ["secret"]}"#, "env"),
            (
                r#"{"command": "a", "env": {"B": ["secret"]}}"#,
                "B under env",
            ),
            (r#"{"command": "a", "cwd": "/b"}"#, "cwd"),
            (r#"{"url": "https://a.example", "type": "sse"}"#, "SSE"),
            (
                r#"{"command": "a", "args": ["--api-key", "secret"]}"#,
                "--api-key",
            ),
            ("serve --token=secret", "--token"),
            ("serve -v --token secret", "--token"),
            (
                r#"{"command": "npx", "args": ["a", "--header", "Authorization: Bearer secret"]}"#,
                "after Authorization.",
            ),
            ("npx a -e A_TOKEN=secret", "after A_TOKEN."),
            (
                "serve postgresql://dev:secret@a.example",
                "postgresql://dev.",
            ),
            (
                r#"{"command": "/opt/serve --token secret"}"#,
                "after --token.",
            ),
            (r#""a": {"command": "b",}"#, "not valid JSON"),
        ] {
            let why = why_not(config);
            assert!(why.contains(part), "{config}: {why}");
            assert!(!why.contains("secret"), "{why}");
            assert!(!why.contains(char::is_control), "{why:?}");
        }
        for fine in [
            "serve --token",
            "serve --token --all",
            "serve --tokens-file a",
            "serve token b",
        ] {
            assert!(read_config(fine).is_ok(), "{fine}");
        }
    }

    #[test]
    fn a_config_that_breaks_off_is_not_finished() {
        let config = r#"{ "a": { "command": "serve" } }"#;
        for (end, _) in config.char_indices().skip(1) {
            let cut = read_config(&config[..end]);
            assert_eq!(cut, Err(NoConfig::Unfinished), "{}", &config[..end]);
        }
        let entry = r#""a": { "command": "serve" }"#;
        for (end, _) in entry.char_indices().skip(4) {
            let cut = read_config(&entry[..end]);
            assert_eq!(cut, Err(NoConfig::Unfinished), "{}", &entry[..end]);
        }
    }

    #[test]
    fn no_debug_output_shows_a_key() {
        let config = read_config(r#"{"command": "a", "env": {"B": "made-up"}}"#);
        let shown = format!("{config:?}");
        assert!(shown.contains(r#"{"B": Some(Hidden)}"#), "{shown}");
        assert!(!shown.contains("made-up"), "{shown}");
    }
}
