//! The short built-in list of commands that destroy things on remote services, and the match of
//! one call against it.

use crate::approval::Effect;
use crate::database_wipe::{CallText, DatabaseCall, client_options, database_call};
use crate::http_delete::{CURL, HTTPIE, WGET, http_delete};
use crate::tool_arguments::{BOTH_READINGS, ValueOptions, first_positional, long_name, readings};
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
    /// Where its statement text comes from besides its words.
    pub(crate) text: CallText<'call>,
    /// The values a variable may hold when the call starts. Empty when it is unset.
    pub(crate) variable: &'call dyn Fn(&str) -> Vec<Word>,
}

/// What the list makes of one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListMatch {
    /// It reads as a listed command, which would do this.
    Listed(Effect),
    /// A database client sends a remote server statements from a pipe or a file.
    StatementUnseen,
    /// It is not on the list.
    NotListed,
}

/// Matches one call against the list.
pub(crate) fn match_list(program: &str, call: &ListedCall<'_>) -> ListMatch {
    let program = program_name(program);
    let arguments = call.arguments;
    let found = match program {
        "terraform" | "tofu" => infrastructure_teardown(arguments, &TERRAFORM, &["destroy"]),
        "pulumi" => infrastructure_teardown(arguments, &PULUMI, &PULUMI_VERBS),
        "cdk" => infrastructure_teardown(arguments, &CDK, &["destroy"]),
        "kubectl" => first_verb_is(arguments, &KUBECTL, &["delete"]),
        "helm" => first_verb_is(arguments, &HELM, &HELM_VERBS),
        "aws" => aws_delete(arguments),
        "gcloud" => any_verb_deletes(arguments, &GCLOUD, "storage"),
        "az" => any_verb_deletes(arguments, &AZ, ""),
        "gsutil" => first_verb_is(arguments, &GSUTIL, &GSUTIL_RM),
        "gh" => gh_delete(arguments),
        "git" => git_force_push(arguments),
        "curl" | "wget" | "http" => http_delete(program, arguments),
        "psql" | "mysql" | "mariadb" | "mongosh" | "redis-cli" | "dropdb" => {
            return match database_call(program, arguments, call.text, call.variable) {
                DatabaseCall::Wipe => ListMatch::Listed(Effect::DatabaseWipe),
                DatabaseCall::StatementUnseen => ListMatch::StatementUnseen,
                DatabaseCall::Clear => ListMatch::NotListed,
            };
        }
        _ => false,
    };
    let effect = match program {
        "kubectl" | "helm" => Effect::ClusterDelete,
        "aws" | "gcloud" | "az" | "gsutil" | "gh" => Effect::CloudResourceDelete,
        "git" => Effect::RemoteHistoryRewrite,
        "curl" | "wget" | "http" => Effect::HttpDelete,
        _ => Effect::InfrastructureTeardown,
    };
    if found {
        ListMatch::Listed(effect)
    } else {
        ListMatch::NotListed
    }
}

/// The options of `program` that take a value, as far as the list knows them.
pub(crate) fn options_of(program: &str) -> ValueOptions {
    match program {
        "pulumi" => PULUMI,
        "cdk" => CDK,
        "kubectl" => KUBECTL,
        "helm" => HELM,
        "aws" => AWS,
        "gcloud" => GCLOUD,
        "az" => AZ,
        "gsutil" => GSUTIL,
        "gh" => GH,
        "git" => GIT,
        "curl" => CURL,
        "wget" => WGET,
        "http" => HTTPIE,
        "dropdb" | "mariadb" | "mongosh" | "mysql" | "psql" | "redis-cli" => {
            client_options(program)
        }
        _ => ValueOptions {
            short: "",
            long: &[],
            single_dash_long: false,
        },
    }
}

/// Whether the call's literal words already keep every row of the list for `program` from
/// matching, whatever the words the gate can't read turn out to be. That holds when every word
/// up to the program's first verb is literal, no option before the verb sets configuration,
/// and the verb is one that only reads: `git show $commit` can never become a push. Many other
/// verbs take an option that runs a command it is handed, such as `git grep -O "$cmd"`, so any
/// verb not named here leaves a word the gate can't read unreadable, and so does any program
/// not named here.
pub(crate) fn verb_rules_out(program: &str, arguments: &[Word]) -> bool {
    let (options, reading_verbs): (&ValueOptions, &[&str]) = match program_name(program) {
        "git" => (&GIT, &GIT_READING_VERBS),
        "kubectl" => (
            &KUBECTL,
            &[
                "get",
                "describe",
                "logs",
                "explain",
                "api-resources",
                "api-versions",
                "version",
            ],
        ),
        "helm" => (
            &HELM,
            &["list", "ls", "status", "history", "version", "search"],
        ),
        "terraform" | "tofu" => (
            &TERRAFORM,
            &[
                "plan",
                "show",
                "output",
                "validate",
                "fmt",
                "version",
                "providers",
                "graph",
            ],
        ),
        "pulumi" => (&PULUMI, &["preview", "version", "whoami"]),
        "gsutil" => (&GSUTIL, &["ls", "cat", "stat", "du", "hash", "version"]),
        _ => return false,
    };
    BOTH_READINGS.iter().all(|unknown| {
        first_positional(arguments, options, *unknown).is_some_and(|at| {
            arguments[..at].iter().all(|word| {
                word.as_deref()
                    .is_some_and(|word| !sets_configuration(word))
            }) && arguments[at]
                .as_deref()
                .is_some_and(|verb| reading_verbs.contains(&verb))
        })
    })
}

/// The git verbs that only read the repository and take no option that runs a command.
pub(crate) const GIT_READING_VERBS: [&str; 17] = [
    "show",
    "log",
    "diff",
    "status",
    "ls-tree",
    "ls-files",
    "cat-file",
    "rev-parse",
    "rev-list",
    "blame",
    "describe",
    "shortlog",
    "merge-base",
    "show-ref",
    "for-each-ref",
    "name-rev",
    "count-objects",
];

/// Whether an option before the verb sets configuration, which can name a command to run,
/// as in `git -c 'alias.x=!sh -c' x`.
fn sets_configuration(word: &str) -> bool {
    word.starts_with("-c") || word.starts_with("--config")
}

const PULUMI_VERBS: [&str; 2] = ["destroy", "down"];

const HELM_VERBS: [&str; 4] = ["uninstall", "delete", "del", "un"];

/// `gsutil rm` and the names gsutil also takes for it.
const GSUTIL_RM: [&str; 4] = ["rm", "del", "delete", "remove"];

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

/// The options of `git` itself, before its verb.
pub(crate) const GIT: ValueOptions = ValueOptions {
    short: "Cc",
    long: &[
        "git-dir",
        "work-tree",
        "namespace",
        "super-prefix",
        "config-env",
        "list-cmds",
        "attr-source",
        "shallow-file",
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
                return long_name(name, &["force", "force-with-lease", "mirror", "delete"])
                    .is_some();
            }
            // A cluster of short flags, up to `-o`, which takes the rest as its value.
            word[1..]
                .chars()
                .take_while(|&letter| letter != 'o')
                .any(|letter| letter == 'f' || letter == 'd')
        })
    })
}
