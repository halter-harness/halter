//! Finds the keys in the words of a command, which Halter neither writes to a file nor shows.

use std::ops::Range;

use halter_core::policy::ends_like_a_credential;

/// What stands before a key in the header that sends it.
const BEARER: &str = "bearer ";

/// Where in `word` a key is, or none when it holds none: after a name such as `api_key=` or
/// `Authorization:`, after `Bearer`, or in an address before the `@`.
pub(crate) fn key_in(word: &str) -> Option<Range<usize>> {
    [named_key(word), bearer_key(word), key_in_address(word)]
        .into_iter()
        .flatten()
        .filter(|key| !key.is_empty())
        .min_by_key(|key| key.start)
}

/// Whether `word` is a flag named like a key, so that the word after it is one.
pub(crate) fn is_flag_for_a_key(word: &str) -> bool {
    word.starts_with('-')
        && !word.contains(['=', ':', ' '])
        && ends_like_a_credential(&word.to_ascii_uppercase())
}

/// What stands before the first key in `words`, or none when they hold none.
pub(crate) fn before_a_key<'a>(words: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut words = words.peekable();
    while let Some(word) = words.next() {
        if let Some(key) = key_in(word) {
            return Some(word[..key.start].trim_end_matches([' ', '=', ':', '/']));
        }
        let has_value = words.peek().is_some_and(|next| !next.starts_with('-'));
        if has_value && is_flag_for_a_key(word) {
            return Some(word);
        }
    }
    None
}

fn named_key(word: &str) -> Option<Range<usize>> {
    let is_in_a_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    word.match_indices(['=', ':']).find_map(|(at, _)| {
        let name = word[..at].rsplit(|c| !is_in_a_name(c)).next()?;
        let name = name.to_ascii_uppercase();
        let is_for_a_key = ends_like_a_credential(&name) || name.ends_with("AUTHORIZATION");
        let value = word[at + 1..].trim_start();
        is_for_a_key.then(|| word.len() - value.len()..word.len())
    })
}

fn bearer_key(word: &str) -> Option<Range<usize>> {
    let at = word.to_ascii_lowercase().find(BEARER)?;
    let is_a_word = !word[..at].ends_with(|c: char| c.is_alphanumeric());
    is_a_word.then(|| at + BEARER.len()..word.len())
}

/// The password in an address, or all that stands before the `@` in one that starts with `http`,
/// where a key can take the place of the user's name.
fn key_in_address(word: &str) -> Option<Range<usize>> {
    let start = word.find("://")? + "://".len();
    let rest = &word[start..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let user = &rest[..rest[..end].rfind('@')?];
    let key = match user.split_once(':') {
        Some((name, _)) => name.len() + 1,
        None if word[..start].to_ascii_lowercase().contains("http") => 0,
        None => return None,
    };
    Some(start + key..start + user.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_found_wherever_a_word_holds_it() {
        for (word, before) in [
            ("--api-key=made-up", "--api-key"),
            ("ACME_TOKEN=made-up", "ACME_TOKEN"),
            ("-eACME_TOKEN=made-up", "-eACME_TOKEN"),
            ("Authorization: Bearer made-up", "Authorization"),
            ("proxy-authorization:made-up", "proxy-authorization"),
            ("\"X-Api-Key: made-up\"", "\"X-Api-Key"),
            ("--header=Authorization: made-up", "--header=Authorization"),
            ("--auth-header=bearer made-up", "--auth-header=bearer"),
            (
                "https://a.example/mcp?b=c&api_key=made-up",
                "https://a.example/mcp?b=c&api_key",
            ),
            ("postgresql://dev:made-up@db.example/a", "postgresql://dev"),
            ("https://made-up@a.example/b", "https"),
        ] {
            let key = key_in(word).unwrap_or_else(|| panic!("no key in {word}"));
            assert!(word[key.clone()].contains("made-up"), "{word}: {key:?}");
            assert!(!word[..key.start].contains("made-up"), "{word}: {key:?}");
            assert_eq!(before_a_key(["serve", word].into_iter()), Some(before));
        }
        let address = "postgresql://dev:made-up@db.example/a";
        assert_eq!(&address[key_in(address).unwrap()], "made-up");
    }

    #[test]
    fn a_word_without_a_key_has_none() {
        for word in [
            "",
            "--all",
            "--api-key",
            "--api-key=",
            "Authorization: ",
            "Bearer ",
            "--mode=fast",
            "forbearer x",
            "https://a.example/mcp?b=c",
            "https://a.example/@acme/b",
            "ssh://git@a.example/b",
            "a@b.example",
        ] {
            assert_eq!(key_in(word), None, "{word}");
        }
    }

    #[test]
    fn the_word_after_a_flag_for_a_key_is_one() {
        let before = |words: &[&'static str]| before_a_key(words.iter().copied());
        assert_eq!(before(&["serve", "--token", "made-up"]), Some("--token"));
        assert_eq!(before(&["serve", "--token"]), None);
        assert_eq!(before(&["serve", "--token", "--all"]), None);
        assert_eq!(before(&["serve", "token", "b"]), None);
        assert_eq!(before(&["serve", "--tokens-file", "b"]), None);
    }
}
