//! Finds what looks like a password or a key in the files of a push.

/// A key that is known by how it starts.
struct Known {
    start: &'static str,
    /// The fewest characters that follow in a real one.
    rest: usize,
    what: &'static str,
}

const fn known(start: &'static str, rest: usize, what: &'static str) -> Known {
    Known { start, rest, what }
}

const KNOWN: [Known; 32] = [
    known("ghp_", 30, "a GitHub token"),
    known("gho_", 30, "a GitHub token"),
    known("ghu_", 30, "a GitHub token"),
    known("ghs_", 30, "a GitHub token"),
    known("ghr_", 30, "a GitHub token"),
    known("github_pat_", 50, "a GitHub token"),
    known("glpat-", 20, "a GitLab token"),
    known("AKIA", 16, "an AWS key"),
    known("ASIA", 16, "an AWS key"),
    known("AIza", 35, "a Google API key"),
    known("GOCSPX-", 24, "a Google client secret"),
    known("sk-ant-", 30, "an Anthropic API key"),
    known("sk-proj-", 30, "an OpenAI API key"),
    known("sk-or-v1-", 30, "an OpenRouter API key"),
    known("xoxb-", 20, "a Slack token"),
    known("xoxp-", 20, "a Slack token"),
    known("xoxa-", 20, "a Slack token"),
    known("xoxs-", 20, "a Slack token"),
    known("sk_live_", 20, "a Stripe key"),
    known("rk_live_", 20, "a Stripe key"),
    known("npm_", 36, "an npm token"),
    known("pypi-", 50, "a PyPI token"),
    known("hf_", 30, "a Hugging Face token"),
    known("dop_v1_", 40, "a DigitalOcean token"),
    known("dckr_pat_", 20, "a Docker token"),
    known("xapp-", 20, "a Slack token"),
    known("sk_test_", 20, "a Stripe key"),
    known("rk_test_", 20, "a Stripe key"),
    known("sk-svcacct-", 30, "an OpenAI API key"),
    known("sk-admin-", 30, "an OpenAI API key"),
    // Older keys of OpenAI, and those of many services that took over its form.
    known("sk-", 32, "an API key"),
    known("gsk_", 40, "a Groq API key"),
];

/// The names of files that hold passwords by what they are for.
const KEY_FILES: [&str; 7] = [
    ".env",
    ".netrc",
    ".pgpass",
    "id_rsa",
    "id_ecdsa",
    "id_ed25519",
    "credentials.json",
];

/// What `bytes` seem to hold, in words for the user, or none.
///
/// It knows keys by their usual start, so an ordinary password goes unseen.
pub fn key_in(bytes: &[u8]) -> Option<&'static str> {
    if is_private_key(bytes) {
        return Some("a private key");
    }
    let found = |known: &&Known| {
        let starts = memchr_all(bytes, known.start.as_bytes());
        starts.into_iter().any(|at| {
            let is_inside_a_word = at > 0 && is_of_a_key(bytes[at - 1]);
            let rest = &bytes[at + known.start.len()..];
            let length = rest.iter().take_while(|byte| is_of_a_key(**byte)).count();
            !is_inside_a_word && length >= known.rest
        })
    };
    KNOWN.iter().find(found).map(|known| known.what)
}

/// What a file at `path` holds by its name, or none.
pub fn key_file(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let is_one = KEY_FILES.contains(&name)
        || name
            .strip_prefix(".env.")
            .is_some_and(|rest| !["example", "sample", "template", "dist"].contains(&rest));
    is_one.then_some("a file that usually holds passwords")
}

/// More than the longest name of a kind of key takes, such as `ENCRYPTED PRIVATE KEY`.
const MOST_WORDS: usize = 40;

fn is_private_key(bytes: &[u8]) -> bool {
    const START: &[u8] = b"-----BEGIN ";
    memchr_all(bytes, START).into_iter().any(|at| {
        // The words up to the next dashes. The rest of the line can be long: a key in JSON or in a
        // variable has all of its lines on one.
        let words = bytes[at + START.len()..].iter().take(MOST_WORDS);
        let words = words.take_while(|byte| !matches!(byte, b'-' | b'\n'));
        let words: Vec<u8> = words.copied().collect();
        !memchr_all(&words, b"PRIVATE KEY").is_empty()
    })
}

fn is_of_a_key(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

/// Every place in `bytes` where `wanted` starts.
fn memchr_all(bytes: &[u8], wanted: &[u8]) -> Vec<usize> {
    let windows = bytes.windows(wanted.len()).enumerate();
    windows
        .filter(|(_, window)| *window == wanted)
        .map(|(at, _)| at)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stand_in::KNOWN_STARTS;

    #[test]
    fn every_start_that_a_stand_in_keeps_is_found() {
        for start in KNOWN_STARTS {
            let file = format!("KEY={start}{}", "a1B2".repeat(20));
            assert!(key_in(file.as_bytes()).is_some(), "{start}");
        }
        assert_eq!(key_in(b"class=\"sk-circle sk-fading-circle\""), None);
    }

    #[test]
    fn a_key_is_known_by_its_start_and_its_length() {
        // Put together here, so that no scanner takes this file for a leak.
        for (start, rest, what) in [
            ("ghp_", 36, Some("a GitHub token")),
            ("ghp_", 29, None),
            ("AKIA", 16, Some("an AWS key")),
            ("sk-ant-", 60, Some("an Anthropic API key")),
        ] {
            let key = format!("{start}{}", "A".repeat(rest));
            assert_eq!(key_in(key.as_bytes()), what, "{start}");
            let used = format!("token = \"{key}\"\n");
            assert_eq!(key_in(used.as_bytes()), what, "{start}");
            // Part of a longer word, as in text that was encoded.
            assert_eq!(key_in(format!("zz{key}").as_bytes()), None, "{start}");
        }
        assert_eq!(key_in(b"the prefix ghp_ marks a token"), None);
    }

    #[test]
    fn a_private_key_is_known_by_its_first_line() {
        for kind in ["", "RSA ", "OPENSSH "] {
            let file = format!("-----BEGIN {kind}PRIVATE KEY-----\nmade up\n");
            assert_eq!(key_in(file.as_bytes()), Some("a private key"), "{kind}");
        }
        let on_one_line = format!(
            r#"{{"key": "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----"}}"#,
            "madeup".repeat(200)
        );
        assert_eq!(key_in(on_one_line.as_bytes()), Some("a private key"));
        assert_eq!(key_in(b"-----BEGIN PUBLIC KEY-----\nPRIVATE KEY\n"), None);
        assert_eq!(key_in(b"-----BEGIN CERTIFICATE----- PRIVATE KEY"), None);
    }

    #[test]
    fn a_file_for_passwords_is_known_by_its_name() {
        for (path, is_one) in [
            (".env", true),
            ("services/shop/.env.production", true),
            (".env.example", false),
            ("deploy/id_ed25519", true),
            ("deploy/id_ed25519.pub", false),
            ("docs/env", false),
        ] {
            assert_eq!(key_file(path).is_some(), is_one, "{path}");
        }
    }
}
