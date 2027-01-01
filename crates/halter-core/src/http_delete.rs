//! The list's HTTP row: `curl`, `wget` or `http` sending DELETE to a host that is not this
//! machine.

use crate::loopback_target::{all_loopback, url_hosts};
use crate::tool_arguments::{ValueOptions, option_values, readings};
use crate::wrapper_command::Word;

pub(crate) const CURL: ValueOptions = ValueOptions {
    short: "ACDEFHKPQTUXYbcdemortuwxyz",
    long: &[
        "request",
        "url",
        "header",
        "data",
        "data-raw",
        "data-binary",
        "data-urlencode",
        "json",
        "form",
        "output",
        "user",
        "user-agent",
        "referer",
        "cookie",
        "cookie-jar",
        "config",
        "upload-file",
        "proxy",
        "proxy-user",
        "preproxy",
        "connect-to",
        "resolve",
        "max-time",
        "connect-timeout",
        "retry",
        "cert",
        "key",
        "cacert",
        "write-out",
    ],
    single_dash_long: false,
};

/// Options that send a curl request somewhere other than its URL's host.
const CURL_ELSEWHERE: &[&str] = &[
    "x",
    "proxy",
    "preproxy",
    "connect-to",
    "resolve",
    "socks4",
    "socks4a",
    "socks5",
    "socks5-hostname",
];

pub(crate) const WGET: ValueOptions = ValueOptions {
    short: "ABDIOPQRTUXaeiltow",
    long: &[
        "method",
        "header",
        "body-data",
        "body-file",
        "output-document",
        "user-agent",
        "output-file",
        "append-output",
        "directory-prefix",
        "input-file",
        "tries",
        "timeout",
        "user",
        "password",
    ],
    single_dash_long: false,
};

pub(crate) const HTTPIE: ValueOptions = ValueOptions {
    short: "aAops",
    long: &[
        "auth",
        "auth-type",
        "output",
        "print",
        "style",
        "session",
        "session-read-only",
        "proxy",
        "timeout",
        "max-redirects",
        "cert",
        "cert-key",
        "verify",
        "ssl",
        "ciphers",
        "pretty",
        "format-options",
        "boundary",
        "response-charset",
        "response-mime",
    ],
    single_dash_long: false,
};

/// Whether the call sends an HTTP DELETE to a host that is not this machine. A call whose
/// target the gate can't find is not on this machine.
pub(crate) fn http_delete(program: &str, arguments: &[Word]) -> bool {
    match program {
        "http" => httpie_delete(arguments),
        "wget" => {
            method_is_delete(&option_values(arguments, &WGET, &["method"]))
                && !targets_are_local(&targets(arguments, &WGET, &[]))
        }
        _ => {
            let elsewhere = !option_values(arguments, &CURL, CURL_ELSEWHERE).is_empty();
            method_is_delete(&option_values(arguments, &CURL, &["X", "request"]))
                && (elsewhere || !targets_are_local(&targets(arguments, &CURL, &["url"])))
        }
    }
}

fn method_is_delete(methods: &[Word]) -> bool {
    methods
        .iter()
        .flatten()
        .any(|method| method.eq_ignore_ascii_case("delete"))
}

/// Every URL the call names: its other words in either reading, and the named options' values.
fn targets(arguments: &[Word], options: &ValueOptions, url_options: &[&str]) -> Vec<Word> {
    let mut found = option_values(arguments, options, url_options);
    for words in readings(arguments, options) {
        found.extend(words);
    }
    found
}

fn targets_are_local(targets: &[Word]) -> bool {
    let hosts: Vec<Word> = targets
        .iter()
        .flat_map(|target| match target.as_deref() {
            None => vec![None],
            Some(target) => target_hosts(target),
        })
        .collect();
    all_loopback(&hosts)
}

/// The hosts a target names: a URL's, or the part before the first `/` of one with no scheme,
/// such as `localhost:8080/items`.
fn target_hosts(target: &str) -> Vec<Word> {
    url_hosts(target).map_or_else(
        || {
            vec![Some(
                target.split('/').next().unwrap_or_default().to_owned(),
            )]
        },
        |hosts| hosts.into_iter().map(Some).collect(),
    )
}

/// `http [METHOD] URL [ITEM...]`. `HTTPie` takes the first word as the method only when it is
/// letters and a URL follows, and reads `:3000/path` as `http://localhost:3000/path`.
fn httpie_delete(arguments: &[Word]) -> bool {
    readings(arguments, &HTTPIE).iter().any(|words| {
        let (Some(first), second) = (words.first(), words.get(1)) else {
            return false;
        };
        let Some(method) = first.as_deref() else {
            return false;
        };
        let method_given = second.is_some() && method.chars().all(|c| c.is_ascii_alphabetic());
        if !method_given || !method.eq_ignore_ascii_case("delete") {
            return false;
        }
        match second.and_then(Option::as_deref) {
            Some(url) if url.starts_with(':') => false,
            Some(url) => !all_loopback(&target_hosts(url)),
            None => true,
        }
    })
}
