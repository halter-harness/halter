//! The list's database row: a client that drops, truncates, flushes or deletes every row on a
//! server that is not this machine.

use crate::loopback_target::{all_loopback, is_loopback_host, url_hosts};
use crate::tool_arguments::{ValueOptions, option_indexes, option_values, readings};
use crate::wrapper_command::Word;

/// Where a call's statement text comes from besides its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallText<'call> {
    /// Nothing beyond its words: the input the whole command was given.
    None,
    /// A here-document or here-string written into the command.
    Written(&'call str),
    /// A pipe, a file or text bash builds, which the gate can't see.
    Unseen,
}

/// What the gate makes of a database client's call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatabaseCall {
    /// It talks to this machine, or sends nothing that wipes data.
    Clear,
    /// It wipes data on a server that is not this machine.
    Wipe,
    /// It sends a server that is not this machine statements the gate can't see.
    StatementUnseen,
}

/// Reads one call of a database client. `variable` gives the values a variable may hold when
/// the call starts, empty when it is unset.
pub(crate) fn database_call(
    program: &str,
    arguments: &[Word],
    text: CallText<'_>,
    variable: &dyn Fn(&str) -> Vec<Word>,
) -> DatabaseCall {
    let client = database_client(program);
    let arguments = &without_passwords(program, arguments, &client.options)[..];
    let statements = statements(&client, arguments, text);
    let from_file = !option_values(arguments, &client.options, client.file_options).is_empty();
    // Statements the gate cannot see, or a client command that may run more of them or
    // reconnect, may move a local session to another server.
    let mut pasted: Vec<String> =
        option_values(arguments, &client.options, client.variable_options)
            .into_iter()
            .flatten()
            .collect();
    pasted.extend(statements.iter().cloned());
    let all_seen = !from_file && text != CallText::Unseen && !reconnects(&client, &pasted);
    if all_seen && is_local(&client, arguments, variable) {
        return DatabaseCall::Clear;
    }
    if program == "dropdb" || wipes_data(&statements) {
        return DatabaseCall::Wipe;
    }
    if !all_seen {
        return DatabaseCall::StatementUnseen;
    }
    DatabaseCall::Clear
}

/// Every variable a client below reads to find its server.
pub(crate) const SERVER_VARIABLES: &[&str] = &[
    "PGHOST",
    "PGHOSTADDR",
    "PGSERVICE",
    "PGSERVICEFILE",
    "DATABASE_URL",
    "MYSQL_HOST",
];

/// `arguments` of the client `program` with each password left out. One is no address, whatever it looks
/// like.
fn without_passwords(program: &str, arguments: &[Word], options: &ValueOptions) -> Vec<Word> {
    // The options whose next word is a password, and the ones it is joined to.
    let (before_it, joined_to_it): (&[&str], &[&str]) = match program {
        "psql" | "dropdb" => (&[], &[]),
        "mysql" | "mariadb" => (&[], &["-p", "--password="]),
        "mongosh" => (&["-p", "--password"], &["--password="]),
        _ => (&["-a", "--pass"], &[]),
    };
    let mut without = arguments.to_vec();
    for index in option_indexes(arguments, options) {
        let Some(option) = arguments[index].as_deref() else {
            continue;
        };
        if before_it.contains(&option) {
            if let Some(value) = without.get_mut(index + 1) {
                *value = Some(String::new());
            }
        } else if let Some(joined) = joined_to_it
            .iter()
            .find(|joined| option.starts_with(**joined))
        {
            without[index] = Some((*joined).to_owned());
        }
    }
    without
}

/// How a database client is pointed at its server and given its statements.
struct DatabaseClient {
    options: ValueOptions,
    host_options: &'static [&'static str],
    statement_options: &'static [&'static str],
    file_options: &'static [&'static str],
    /// Whether its other words are a statement, as `redis-cli FLUSHALL` takes it.
    statement_in_words: bool,
    /// Whether its first other word may name a server, as in `mongosh db.example/app`.
    address_in_words: bool,
    /// Variables that name the server when the call names none.
    host_variables: &'static [&'static str],
    /// Variables that name the server whatever the call names, as libpq's `PGHOSTADDR`.
    address_variables: &'static [&'static str],
    /// Variables that pick the server from a file the gate does not read.
    service_variables: &'static [&'static str],
    /// Options whose value may be a whole connection string, as psql's `--dbname`.
    connection_options: &'static [&'static str],
    /// Text that, in lower case, marks a statement that may move the client to another server
    /// or run text the gate does not see: any psql or mysql backslash command, such as
    /// `\c app me db.example` or `\i more.sql`, and any way a mongosh script can reach a new
    /// connection or build code. Reading these more finely is not worth the risk of a miss.
    reconnect_marks: &'static [&'static str],
    /// Options that set a variable a statement can paste in as text, as psql's `-v x=...`.
    variable_options: &'static [&'static str],
}

/// What in a mongosh script may reach a new connection, start a program or build code the gate
/// cannot read. JavaScript has more ways than any list holds, so this is a backstop.
const MONGOSH_RECONNECT_MARKS: &[&str] = &[
    "mongo",
    "connect",
    "load",
    "\\",
    "[",
    "reflect",
    "eval",
    "function",
    "require",
    "import",
    "globalthis",
    "this",
    "constructor",
    "process",
];

/// The options of the database client `program` that take a value.
pub(crate) fn client_options(program: &str) -> ValueOptions {
    database_client(program).options
}

fn database_client(program: &str) -> DatabaseClient {
    match program {
        "psql" | "dropdb" => DatabaseClient {
            options: ValueOptions {
                short: "hpUdfovPTFRLc",
                long: &[
                    "host",
                    "port",
                    "username",
                    "dbname",
                    "file",
                    "output",
                    "set",
                    "variable",
                    "pset",
                    "log-file",
                    "field-separator",
                    "record-separator",
                    "table-attr",
                    "command",
                    "maintenance-db",
                ],
                single_dash_long: false,
            },
            host_options: &["h", "host"],
            statement_options: &["c", "command"],
            file_options: &["f", "file"],
            statement_in_words: false,
            address_in_words: false,
            host_variables: &["PGHOST", "DATABASE_URL"],
            address_variables: &["PGHOSTADDR"],
            service_variables: &["PGSERVICE", "PGSERVICEFILE"],
            connection_options: &["d", "dbname", "maintenance-db"],
            reconnect_marks: &["\\"],
            variable_options: &["v", "set", "variable"],
        },
        "mysql" | "mariadb" => DatabaseClient {
            options: ValueOptions {
                short: "hPuDSe",
                long: &["host", "port", "user", "database", "socket", "execute"],
                single_dash_long: false,
            },
            host_options: &["h", "host"],
            statement_options: &["e", "execute"],
            file_options: &[],
            statement_in_words: false,
            address_in_words: false,
            host_variables: &["MYSQL_HOST", "DATABASE_URL"],
            address_variables: &[],
            service_variables: &[],
            connection_options: &[],
            reconnect_marks: &["\\", "connect", "source", "system"],
            variable_options: &[],
        },
        "mongosh" => DatabaseClient {
            options: ValueOptions {
                short: "upf",
                long: &[
                    "host",
                    "port",
                    "username",
                    "password",
                    "authenticationDatabase",
                    "file",
                    "eval",
                ],
                single_dash_long: false,
            },
            host_options: &["host"],
            statement_options: &["eval"],
            file_options: &["f", "file"],
            statement_in_words: false,
            address_in_words: true,
            host_variables: &["DATABASE_URL"],
            address_variables: &[],
            service_variables: &[],
            connection_options: &[],
            reconnect_marks: MONGOSH_RECONNECT_MARKS,
            variable_options: &[],
        },
        _ => DatabaseClient {
            options: ValueOptions {
                short: "hpsaunri",
                long: &["user", "pass", "uri"],
                single_dash_long: false,
            },
            host_options: &["h", "u", "uri"],
            statement_options: &[],
            file_options: &[],
            statement_in_words: true,
            address_in_words: false,
            host_variables: &["DATABASE_URL"],
            address_variables: &[],
            service_variables: &[],
            connection_options: &[],
            reconnect_marks: &["connect"],
            variable_options: &[],
        },
    }
}

fn statements(client: &DatabaseClient, arguments: &[Word], text: CallText<'_>) -> Vec<String> {
    let mut texts: Vec<String> =
        option_values(arguments, &client.options, client.statement_options)
            .into_iter()
            .flatten()
            .collect();
    if client.statement_in_words {
        for words in readings(arguments, &client.options) {
            texts.push(words.into_iter().flatten().collect::<Vec<_>>().join(" "));
        }
    }
    if let CallText::Written(text) = text {
        texts.push(text.to_owned());
    }
    texts
}

/// Whether a statement may move the client to a server its words do not name.
fn reconnects(client: &DatabaseClient, texts: &[String]) -> bool {
    texts.iter().any(|text| {
        let text = text.to_ascii_lowercase();
        client
            .reconnect_marks
            .iter()
            .any(|mark| text.contains(mark))
    })
}

fn wipes_data(texts: &[String]) -> bool {
    texts.iter().any(|text| {
        wipes_documents(text)
            || text.split(';').any(|statement| {
                let words: Vec<String> = statement
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter(|word| !word.is_empty())
                    .map(str::to_ascii_uppercase)
                    .collect();
                let has = |keyword: &str| words.iter().any(|word| word == keyword);
                has("DROP")
                    || has("DROPDATABASE")
                    || has("TRUNCATE")
                    || has("FLUSHALL")
                    || has("FLUSHDB")
                    || (has("DELETE") && !has("WHERE"))
            })
    })
}

/// MongoDB's `deleteMany({})` and `remove({})`, which empty a collection.
fn wipes_documents(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    ["deleteMany(", "remove("].iter().any(|call| {
        compact.match_indices(call).any(|(at, _)| {
            let rest = &compact[at + call.len()..];
            rest.starts_with(')') || rest.starts_with("{})") || rest.starts_with("{},")
        })
    })
}

/// Whether the client talks to this machine: the hosts it names, and, when it names none, the
/// variables that point it somewhere. A server picked from a service file is not this machine.
fn is_local(
    client: &DatabaseClient,
    arguments: &[Word],
    variable: &dyn Fn(&str) -> Vec<Word>,
) -> bool {
    let names_service = connection_words(client, arguments)
        .iter()
        .flatten()
        .any(|word| {
            connection_pairs(word)
                .iter()
                .any(|(key, _)| key == "service")
        });
    let service_set = client
        .service_variables
        .iter()
        .any(|name| !variable(name).is_empty());
    if names_service || service_set {
        return false;
    }
    let mut hosts = named_hosts(client, arguments);
    for name in client.address_variables {
        hosts.extend(variable(name));
    }
    if !hosts.is_empty() {
        return all_loopback(&hosts);
    }
    client.host_variables.iter().all(|name| {
        variable(name).iter().all(|value| match value.as_deref() {
            None => false,
            Some("") => true,
            Some(value) => url_hosts(value).map_or_else(
                || is_loopback_host(value),
                |hosts| hosts.iter().all(|host| is_loopback_host(host)),
            ),
        })
    })
}

/// The hosts the call's words name: host options, URLs, connection strings, and for MongoDB an
/// address such as `db.example/app`.
fn named_hosts(client: &DatabaseClient, arguments: &[Word]) -> Vec<Word> {
    let mut hosts = Vec::new();
    for value in option_values(arguments, &client.options, client.host_options) {
        match value.as_deref() {
            None => hosts.push(None),
            Some(value) => hosts.extend(hosts_in_value(value)),
        }
    }
    for word in connection_words(client, arguments) {
        match word {
            None => hosts.push(None),
            Some(word) => {
                hosts.extend(database_url_hosts(&word).into_iter().flatten());
                hosts.extend(conninfo_hosts(&word));
            }
        }
    }
    if client.address_in_words {
        for words in readings(arguments, &client.options) {
            match words.first() {
                Some(Some(first)) if url_hosts(first).is_none() => {
                    // A bare name is a database on this machine; a `/` or `:` makes it an address.
                    if let Some((host, _)) = first.split_once('/') {
                        hosts.push(Some(host.to_owned()));
                    } else if first.contains(':') {
                        hosts.push(Some(first.clone()));
                    }
                }
                Some(None) => hosts.push(None),
                Some(Some(_)) | None => {}
            }
        }
    }
    hosts
}

/// The words that may hold a URL or a connection string: each word as written, and the value
/// of each option that takes a whole connection string, which may be joined to its option as in
/// `--dbname=host=db` or `-dhost=db`. An option value bash builds at run time is unknown.
fn connection_words(client: &DatabaseClient, arguments: &[Word]) -> Vec<Word> {
    let mut words: Vec<Word> = arguments.iter().flatten().cloned().map(Some).collect();
    words.extend(option_values(
        arguments,
        &client.options,
        client.connection_options,
    ));
    words
}

/// The hosts a database URL names, or `None` when the text is not a URL. libpq reads a user
/// name up to an `@` that comes before any `/`, so a `?` or `#` before that `@` is part of the
/// user name to it and the end of the host to a plainer reader, and a second `@` starts another
/// host to it. Such a URL, and one with a `#` anywhere before its path, gives an unknown host
/// rather than a guess.
fn database_url_hosts(text: &str) -> Option<Vec<Word>> {
    let hosts = url_hosts(text)?;
    let (_, rest) = text.split_once("://")?;
    let authority = rest.split('/').next().unwrap_or_default();
    let before_user_end = authority.split_once('@').map_or("", |(user, _)| user);
    let more_than_one_user_end = authority.matches('@').count() > 1;
    if authority.contains('#') || before_user_end.contains('?') || more_than_one_user_end {
        return Some(vec![None]);
    }
    Some(hosts.into_iter().map(Some).collect())
}

/// The hosts in a host option's value: a URL, or a comma list where each part is a socket
/// folder, a host, or MongoDB's replica set form `set/host`.
fn hosts_in_value(value: &str) -> Vec<Word> {
    if let Some(hosts) = database_url_hosts(value) {
        return hosts;
    }
    value
        .split(',')
        .map(|host| {
            if host.starts_with('/') {
                Some(host.to_owned())
            } else {
                Some(host.rsplit('/').next().unwrap_or(host).to_owned())
            }
        })
        .collect()
}

/// The hosts in a PostgreSQL connection string, such as `host=db dbname=app` or
/// `host = 'db'`, and in the query of a PostgreSQL URL, such as `postgres:///app?host=db`.
/// A value libpq would refuse gives an unknown host.
fn conninfo_hosts(word: &str) -> Vec<Word> {
    let pairs = connection_pairs(word);
    let mut hosts = Vec::new();
    for (key, value) in pairs {
        if key != "host" && key != "hostaddr" {
            continue;
        }
        match value {
            Some(value) => hosts.extend(value.split(',').map(|host| Some(host.to_owned()))),
            None => hosts.push(None),
        }
    }
    hosts
}

/// The `key=value` pairs of a PostgreSQL connection string or of a PostgreSQL URL's query.
fn connection_pairs(word: &str) -> Vec<(String, Word)> {
    if word.starts_with("postgres://") || word.starts_with("postgresql://") {
        let rest = word.split_once("://").map_or("", |(_, rest)| rest);
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let after_user = rest[..authority_end]
            .find('@')
            .map_or(rest, |at| &rest[at + 1..]);
        uri_query_pairs(after_user.split_once('?').map_or("", |(_, query)| query))
    } else {
        conninfo_pairs(word)
    }
}

/// The pairs of a PostgreSQL URL's query, with each key and value percent-decoded as libpq
/// decodes them. A pair libpq cannot decode gives an unknown value under the key `host`.
fn uri_query_pairs(query: &str) -> Vec<(String, Word)> {
    let mut pairs = Vec::new();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        match (percent_decoded(key), percent_decoded(value)) {
            (Some(key), Some(value)) => pairs.push((key, Some(value))),
            _ => pairs.push(("host".to_owned(), None)),
        }
    }
    pairs
}

/// The text with each `%XX` turned into its byte, or `None` when a `%` is not followed by two
/// hex digits, the result is not UTF-8, or it holds a zero byte.
fn percent_decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        if first == b'%' {
            let digits = after.get(..2)?;
            let digits = std::str::from_utf8(digits).ok()?;
            bytes.push(u8::from_str_radix(digits, 16).ok()?);
            rest = &after[2..];
        } else {
            bytes.push(first);
            rest = after;
        }
    }
    if bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Whether libpq counts the character as a space: C's `isspace`, which knows only ASCII.
fn is_libpq_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

/// The `key=value` pairs of a connection string, read the way libpq reads them: spaces may
/// stand around `=`, a value may be single-quoted, and a backslash keeps the next character in
/// the value. A quoted value with no closing quote ends the string with an unknown value under
/// the key `host`, since libpq refuses the string and nothing it says can be trusted.
fn conninfo_pairs(text: &str) -> Vec<(String, Word)> {
    let mut pairs = Vec::new();
    let mut characters = text.chars().peekable();
    loop {
        while characters.next_if(|c| is_libpq_space(*c)).is_some() {}
        let mut key = String::new();
        while let Some(c) = characters.next_if(|c| !is_libpq_space(*c) && *c != '=') {
            key.push(c);
        }
        if characters.peek().is_none() {
            return pairs;
        }
        while characters.next_if(|c| is_libpq_space(*c)).is_some() {}
        if characters.next_if_eq(&'=').is_none() {
            continue;
        }
        while characters.next_if(|c| is_libpq_space(*c)).is_some() {}
        let mut value = String::new();
        if characters.next_if_eq(&'\'').is_some() {
            loop {
                match characters.next() {
                    None => {
                        pairs.push(("host".to_owned(), None));
                        return pairs;
                    }
                    Some('\'') => break,
                    Some('\\') => value.extend(characters.next()),
                    Some(c) => value.push(c),
                }
            }
        } else {
            while let Some(c) = characters.next_if(|c| !is_libpq_space(*c)) {
                if c == '\\' {
                    value.extend(characters.next());
                } else {
                    value.push(c);
                }
            }
        }
        pairs.push((key, Some(value)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variable_a_client_reads_is_listed() {
        for program in ["psql", "dropdb", "mysql", "mariadb", "mongosh", "redis-cli"] {
            let client = database_client(program);
            for name in client
                .host_variables
                .iter()
                .chain(client.address_variables)
                .chain(client.service_variables)
            {
                assert!(SERVER_VARIABLES.contains(name), "{program}: {name}");
            }
        }
    }

    #[test]
    fn only_the_word_that_is_a_password_is_left_out() {
        let reads = |program: &str, words: &[&str]| {
            let words: Vec<Word> = words
                .iter()
                .map(|word| (*word != "?").then(|| (*word).to_owned()))
                .collect();
            database_call(program, &words, CallText::None, &|_| Vec::new())
        };
        let url = "redis://db.example.com";
        for words in [
            &["-a", url, "FLUSHALL"][..],
            &["--pass", url, "FLUSHALL"],
            &["-h", "localhost", "-a", "?", "FLUSHALL"],
        ] {
            assert_eq!(reads("redis-cli", words), DatabaseCall::Clear, "{words:?}");
        }
        for words in [
            &["-a", "?", "-h", "db.example.com", "FLUSHALL"][..],
            &["-a", "-a", "-h", "db.example.com", "FLUSHALL"],
            &["-a", "x", "-u", url, "FLUSHALL"],
            &["-n", "-a", "-h", "db.example.com", "FLUSHALL"],
        ] {
            assert_eq!(reads("redis-cli", words), DatabaseCall::Wipe, "{words:?}");
        }
        let drop = "DROP TABLE t";
        let mysql = "mysql://db.example.com/x";
        let joined = ["-h", "localhost", &format!("-p{mysql}"), "-e", drop];
        assert_eq!(reads("mysql", &joined), DatabaseCall::Clear);
        let apart = ["-h", "db.example.com", "-p", "x", "-e", drop];
        assert_eq!(reads("mysql", &apart), DatabaseCall::Wipe);
        let statement = ["-h", "db.example.com", "-e", "-p; DROP TABLE t"];
        assert_eq!(reads("mysql", &statement), DatabaseCall::Wipe);
        let mongo = "mongodb://db.example.com/x";
        let wipe = "db.a.deleteMany({})";
        assert_eq!(
            reads("mongosh", &["-p", mongo, "--eval", wipe]),
            DatabaseCall::Clear
        );
        assert_eq!(
            reads("mongosh", &["-p", "x", mongo, "--eval", wipe]),
            DatabaseCall::Wipe
        );
    }
}
