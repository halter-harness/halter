//! The short built-in list of commands that destroy things on remote services, and the match of
//! one call against it.

use crate::approval::Effect;
use crate::loopback_target::{all_loopback, is_loopback_host, url_hosts};
use crate::tool_arguments::{BOTH_READINGS, ValueOptions, first_positional, positionals};
use crate::wrapper_command::{Word, program_name};

/// The programs the list names. A call to one of these is read word by word.
pub(crate) const LISTED_PROGRAMS: [&str; 21] = [
    "terraform",
    "tofu",
    "pulumi",
    "cdk",
    "kubectl",
    "helm",
    "aws",
    "gcloud",
    "az",
    "gsutil",
    "gh",
    "psql",
    "mysql",
    "mariadb",
    "mongosh",
    "redis-cli",
    "dropdb",
    "git",
    "curl",
    "wget",
    "http",
];

/// What the list needs to know about one call.
pub(crate) struct ListedCall<'call> {
    /// The call's words after its program.
    pub(crate) arguments: &'call [Word],
    /// The text of its standard input, when it is a here-document or a here-string.
    pub(crate) input: Option<&'call str>,
    /// The values a variable may hold when the call starts. Empty when it is unset.
    pub(crate) variable: &'call dyn Fn(&str) -> Vec<Word>,
}

/// What the call would do, when it reads as one of the listed commands.
pub(crate) fn listed_effect(program: &str, call: &ListedCall<'_>) -> Option<Effect> {
    let found = match program_name(program) {
        "terraform" | "tofu" => infrastructure_teardown(call.arguments, &TERRAFORM, &["destroy"]),
        "pulumi" => infrastructure_teardown(call.arguments, &PULUMI, &["destroy", "down"]),
        "cdk" => infrastructure_teardown(call.arguments, &CDK, &["destroy"]),
        "kubectl" => first_verb_is(call.arguments, &KUBECTL, &["delete"]),
        "helm" => first_verb_is(call.arguments, &HELM, &["uninstall", "delete", "del", "un"]),
        "aws" => aws_delete(call.arguments),
        "gcloud" => any_verb_deletes(call.arguments, &GCLOUD, "storage"),
        "az" => any_verb_deletes(call.arguments, &AZ, ""),
        "gsutil" => first_verb_is(call.arguments, &GSUTIL, &["rm"]),
        "gh" => gh_delete(call.arguments),
        "psql" | "mysql" | "mariadb" | "mongosh" | "redis-cli" | "dropdb" => {
            return database_wipe(program_name(program), call).then_some(Effect::DatabaseWipe);
        }
        "git" => return git_force_push(call.arguments).then_some(Effect::RemoteHistoryRewrite),
        "curl" | "wget" | "http" => {
            return http_delete(program_name(program), call.arguments)
                .then_some(Effect::HttpDelete);
        }
        _ => return None,
    };
    found.then_some(match program_name(program) {
        "kubectl" | "helm" => Effect::ClusterDelete,
        "aws" | "gcloud" | "az" | "gsutil" | "gh" => Effect::CloudResourceDelete,
        _ => Effect::InfrastructureTeardown,
    })
}

const TERRAFORM: ValueOptions = ValueOptions {
    short: "",
    long: &[],
    single_dash_long: true,
};

const PULUMI: ValueOptions = ValueOptions {
    short: "Cv",
    long: &[
        "cwd",
        "color",
        "memprofilerate",
        "profiling",
        "tracing",
        "verbose",
    ],
    single_dash_long: false,
};

const CDK: ValueOptions = ValueOptions {
    short: "acpori",
    long: &[
        "app",
        "context",
        "plugin",
        "profile",
        "proxy",
        "ca-bundle-path",
        "output",
        "role-arn",
        "toolkit-stack-name",
    ],
    single_dash_long: false,
};

const KUBECTL: ValueOptions = ValueOptions {
    short: "nsv",
    long: &[
        "namespace",
        "context",
        "cluster",
        "kubeconfig",
        "server",
        "user",
        "token",
        "as",
        "as-group",
        "as-uid",
        "certificate-authority",
        "client-certificate",
        "client-key",
        "cache-dir",
        "request-timeout",
        "tls-server-name",
        "v",
        "vmodule",
        "log-file",
        "password",
        "username",
        "profile",
        "profile-output",
    ],
    single_dash_long: false,
};

const HELM: ValueOptions = ValueOptions {
    short: "n",
    long: &[
        "namespace",
        "kube-context",
        "kubeconfig",
        "kube-apiserver",
        "kube-as-user",
        "kube-as-group",
        "kube-ca-file",
        "kube-token",
        "kube-tls-server-name",
        "registry-config",
        "repository-cache",
        "repository-config",
        "burst-limit",
        "qps",
        "content-cache",
    ],
    single_dash_long: false,
};

const AWS: ValueOptions = ValueOptions {
    short: "",
    long: &[
        "profile",
        "region",
        "endpoint-url",
        "output",
        "query",
        "cli-read-timeout",
        "cli-connect-timeout",
        "ca-bundle",
        "color",
        "cli-binary-format",
    ],
    single_dash_long: false,
};

const GCLOUD: ValueOptions = ValueOptions {
    short: "",
    long: &[
        "project",
        "account",
        "configuration",
        "billing-project",
        "impersonate-service-account",
        "verbosity",
        "format",
        "flags-file",
        "zone",
        "region",
    ],
    single_dash_long: false,
};

const AZ: ValueOptions = ValueOptions {
    short: "gno",
    long: &["subscription", "output", "query", "resource-group", "name"],
    single_dash_long: false,
};

const GSUTIL: ValueOptions = ValueOptions {
    short: "ohup",
    long: &[],
    single_dash_long: false,
};

const GH: ValueOptions = ValueOptions {
    short: "R",
    long: &["repo"],
    single_dash_long: false,
};

/// The verbs `aws`, `gcloud` and `az` use for a delete, alone or as the start of an operation
/// such as `terminate-instances`.
const DELETE_VERBS: [&str; 4] = ["delete", "remove", "terminate", "purge"];

fn is_delete_verb(word: &str) -> bool {
    DELETE_VERBS.iter().any(|verb| {
        word.strip_prefix(verb)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    })
}

/// The tool's verb in either reading of the options the table does not name.
fn readings(arguments: &[Word], options: &ValueOptions) -> [Vec<Word>; 2] {
    BOTH_READINGS.map(|unknown| positionals(arguments, options, unknown))
}

fn first_verb_is(arguments: &[Word], options: &ValueOptions, verbs: &[&str]) -> bool {
    readings(arguments, options).iter().any(|words| {
        words
            .first()
            .and_then(Option::as_deref)
            .is_some_and(|verb| verbs.contains(&verb))
    })
}

/// `terraform destroy`, or `terraform apply -destroy`.
fn infrastructure_teardown(arguments: &[Word], options: &ValueOptions, verbs: &[&str]) -> bool {
    if first_verb_is(arguments, options, verbs) {
        return true;
    }
    first_verb_is(arguments, options, &["apply"])
        && arguments.iter().flatten().any(|word| {
            let flag = word.trim_start_matches('-');
            word.starts_with('-')
                && (flag == "destroy"
                    || flag.strip_prefix("destroy=").is_some_and(|value| {
                        !matches!(value, "false" | "0" | "f" | "F" | "FALSE" | "False")
                    }))
        })
}

fn aws_delete(arguments: &[Word]) -> bool {
    readings(arguments, &AWS).iter().any(|words| {
        let mut words = words.iter().map(Option::as_deref);
        let (Some(service), Some(operation)) = (words.next().flatten(), words.next().flatten())
        else {
            return false;
        };
        is_delete_verb(operation) || (service == "s3" && matches!(operation, "rm" | "rb"))
    })
}

/// A `gcloud` or `az` command whose path of groups holds a delete verb, or `rm` under `group`.
fn any_verb_deletes(arguments: &[Word], options: &ValueOptions, rm_group: &str) -> bool {
    readings(arguments, options).iter().any(|words| {
        let words: Vec<&str> = words.iter().flatten().map(String::as_str).collect();
        words.iter().any(|word| is_delete_verb(word))
            || (!rm_group.is_empty() && words.contains(&rm_group) && words.contains(&"rm"))
    })
}

fn gh_delete(arguments: &[Word]) -> bool {
    readings(arguments, &GH).iter().any(|words| {
        let words: Vec<Option<&str>> = words.iter().map(Option::as_deref).collect();
        matches!(
            words.as_slice(),
            [Some("repo" | "release"), Some("delete"), ..]
        )
    })
}

const GIT: ValueOptions = ValueOptions {
    short: "Cc",
    long: &[
        "git-dir",
        "work-tree",
        "namespace",
        "super-prefix",
        "config-env",
        "list-cmds",
    ],
    single_dash_long: false,
};

/// `git push` that rewrites or deletes history on the remote.
fn git_force_push(arguments: &[Word]) -> bool {
    BOTH_READINGS.iter().any(|unknown| {
        let start = first_positional(arguments, &GIT, *unknown);
        let Some(start) = start.filter(|&at| arguments[at].as_deref() == Some("push")) else {
            return false;
        };
        let mut after_double_dash = false;
        arguments[start + 1..].iter().flatten().any(|word| {
            if after_double_dash || !word.starts_with('-') {
                return word.starts_with(['+', ':']);
            }
            if word == "--" {
                after_double_dash = true;
                return false;
            }
            if let Some(long) = word.strip_prefix("--") {
                let name = long.split('=').next().unwrap_or(long);
                return matches!(name, "force" | "force-with-lease" | "mirror" | "delete");
            }
            // A cluster of short flags, up to `-o`, which takes the rest as its value.
            word[1..]
                .chars()
                .take_while(|&letter| letter != 'o')
                .any(|letter| letter == 'f' || letter == 'd')
        })
    })
}

/// How a database client is pointed at its server and given its statement.
struct DatabaseClient {
    options: ValueOptions,
    host_options: &'static [&'static str],
    statement_options: &'static [&'static str],
    /// Whether its other words are a statement, as `redis-cli FLUSHALL` takes it.
    statement_in_words: bool,
    variables: &'static [&'static str],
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
            statement_in_words: false,
            variables: &["PGHOST", "PGHOSTADDR", "DATABASE_URL"],
        },
        "mysql" | "mariadb" => DatabaseClient {
            options: ValueOptions {
                short: "hPuDSe",
                long: &["host", "port", "user", "database", "socket", "execute"],
                single_dash_long: false,
            },
            host_options: &["h", "host"],
            statement_options: &["e", "execute"],
            statement_in_words: false,
            variables: &["MYSQL_HOST", "DATABASE_URL"],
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
            statement_in_words: false,
            variables: &["DATABASE_URL"],
        },
        _ => DatabaseClient {
            options: ValueOptions {
                short: "hpsaunri",
                long: &["user", "pass", "uri"],
                single_dash_long: false,
            },
            host_options: &["h", "u", "uri"],
            statement_options: &[],
            statement_in_words: true,
            variables: &["DATABASE_URL"],
        },
    }
}

/// The values given to the named options, as `-h db`, `-hdb`, `--host db` or `--host=db`. A
/// short option may end a cluster of flags, as in `-qc 'DROP TABLE t'`.
fn option_values(arguments: &[Word], options: &ValueOptions, names: &[&str]) -> Vec<Word> {
    let mut values = Vec::new();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let Some(text) = word.as_deref() else {
            continue;
        };
        if text == "--" {
            break;
        }
        if let Some(long) = text.strip_prefix("--") {
            match long.split_once('=') {
                Some((name, value)) => {
                    if names.contains(&name) {
                        values.push(Some(value.to_owned()));
                    }
                }
                None if names.contains(&long) => values.push(words.next().cloned().flatten()),
                None => {
                    if options.long.contains(&long) {
                        words.next();
                    }
                }
            }
        } else if let Some(cluster) = text.strip_prefix('-') {
            for (at, letter) in cluster.char_indices() {
                let wanted = names.contains(&letter.to_string().as_str());
                if wanted || options.short.contains(letter) {
                    let rest = &cluster[at + letter.len_utf8()..];
                    let value = if rest.is_empty() {
                        words.next().cloned().flatten()
                    } else {
                        Some(rest.to_owned())
                    };
                    if wanted {
                        values.push(value);
                    }
                    break;
                }
            }
        }
    }
    values
}

/// A statement that drops, truncates, flushes or deletes every row, sent to a database that is
/// not on this machine.
fn database_wipe(program: &str, call: &ListedCall<'_>) -> bool {
    let client = database_client(program);
    let wipes = program == "dropdb" || wipes_data(&statements(&client, call));
    wipes && !database_is_local(&client, call)
}

fn statements(client: &DatabaseClient, call: &ListedCall<'_>) -> Vec<String> {
    let mut texts: Vec<String> =
        option_values(call.arguments, &client.options, client.statement_options)
            .into_iter()
            .flatten()
            .collect();
    if client.statement_in_words {
        for words in readings(call.arguments, &client.options) {
            texts.push(words.into_iter().flatten().collect::<Vec<_>>().join(" "));
        }
    }
    texts.extend(call.input.map(str::to_owned));
    texts
}

fn wipes_data(texts: &[String]) -> bool {
    texts.iter().any(|text| {
        text.contains("dropDatabase")
            || text.split(';').any(|statement| {
                let words: Vec<String> = statement
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter(|word| !word.is_empty())
                    .map(str::to_ascii_uppercase)
                    .collect();
                let has = |keyword: &str| words.iter().any(|word| word == keyword);
                has("DROP")
                    || has("TRUNCATE")
                    || has("FLUSHALL")
                    || has("FLUSHDB")
                    || (has("DELETE") && !has("WHERE"))
            })
    })
}

/// Whether the client talks to this machine: the hosts it names, or, when it names none, the
/// variables that point it somewhere.
fn database_is_local(client: &DatabaseClient, call: &ListedCall<'_>) -> bool {
    let mut hosts = Vec::new();
    for value in option_values(call.arguments, &client.options, client.host_options) {
        match value.as_deref().map(|value| (url_hosts(value), value)) {
            Some((Some(url), _)) => hosts.extend(url.into_iter().map(Some)),
            Some((None, value)) if value.starts_with('/') => hosts.push(Some(value.to_owned())),
            // MongoDB writes a replica set as `set/host1,host2`.
            Some((None, value)) => hosts.extend(
                value
                    .rsplit('/')
                    .next()
                    .unwrap_or(value)
                    .split(',')
                    .map(|host| Some(host.to_owned())),
            ),
            None => hosts.push(None),
        }
    }
    for word in call.arguments.iter().flatten() {
        hosts.extend(url_hosts(word).into_iter().flatten().map(Some));
        hosts.extend(conninfo_hosts(word).into_iter().map(Some));
    }
    if !hosts.is_empty() {
        return all_loopback(&hosts);
    }
    client.variables.iter().all(|name| {
        (call.variable)(name)
            .iter()
            .all(|value| match value.as_deref() {
                None => false,
                Some("") => true,
                Some(value) => url_hosts(value).map_or_else(
                    || is_loopback_host(value),
                    |hosts| hosts.iter().all(|host| is_loopback_host(host)),
                ),
            })
    })
}

/// The hosts in a PostgreSQL connection string such as `host=db dbname=app`.
fn conninfo_hosts(word: &str) -> Vec<String> {
    word.split_whitespace()
        .filter_map(|pair| {
            pair.strip_prefix("host=")
                .or_else(|| pair.strip_prefix("hostaddr="))
        })
        .flat_map(|hosts| hosts.split(','))
        .map(str::to_owned)
        .collect()
}

const CURL: ValueOptions = ValueOptions {
    short: "XHdoeuAbcFTxKw",
    long: &[
        "request",
        "url",
        "header",
        "data",
        "output",
        "user",
        "data-raw",
        "data-binary",
    ],
    single_dash_long: false,
};

const WGET: ValueOptions = ValueOptions {
    short: "OoUe",
    long: &[
        "method",
        "header",
        "body-data",
        "output-document",
        "user-agent",
    ],
    single_dash_long: false,
};

/// An HTTP DELETE sent to a host that is not this machine.
fn http_delete(program: &str, arguments: &[Word]) -> bool {
    let method_is_delete = match program {
        "http" => arguments
            .iter()
            .flatten()
            .find(|word| !word.starts_with('-'))
            .is_some_and(|method| method.eq_ignore_ascii_case("delete")),
        "wget" => option_values(arguments, &WGET, &["method"])
            .iter()
            .flatten()
            .any(|method| method.eq_ignore_ascii_case("delete")),
        _ => option_values(arguments, &CURL, &["X", "request"])
            .iter()
            .flatten()
            .any(|method| method.eq_ignore_ascii_case("delete")),
    };
    method_is_delete && !http_target_is_local(program, arguments)
}

/// Whether every URL the command names is on this machine. A command whose target the gate
/// can't find is not.
fn http_target_is_local(program: &str, arguments: &[Word]) -> bool {
    let mut hosts = Vec::new();
    for word in arguments.iter().flatten() {
        if let Some(url) = url_hosts(word) {
            hosts.extend(url.into_iter().map(Some));
        } else if program == "http" && is_httpie_local_shorthand(word) {
            hosts.push(Some("localhost".to_owned()));
        } else {
            // A URL with no scheme, such as `localhost:8080/items` or `api.example/items`.
            let host = word.split('/').next().unwrap_or_default();
            let names_a_host = is_loopback_host(host) || host.contains('.');
            if !word.starts_with('-') && !host.is_empty() && names_a_host {
                hosts.push(Some(host.to_owned()));
            }
        }
    }
    all_loopback(&hosts)
}

/// `HTTPie` reads `:3000/path` as `http://localhost:3000/path`.
fn is_httpie_local_shorthand(word: &str) -> bool {
    word.strip_prefix(':').is_some_and(|rest| {
        rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit() || c == '/')
    })
}
