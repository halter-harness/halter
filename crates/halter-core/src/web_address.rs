//! Which addresses on the web a session may open: those the user wrote and those a web search
//! returned.

use thiserror::Error;
use url::{Host, Url};

use crate::active_path::active_path;
use crate::attached_files::own_words;
use crate::event::{Entry, Line};
use crate::public_address::is_public;
use crate::request_target::{TargetHost, read_host};

/// The ends of names that only a machine or a local network knows.
const LOCAL_NAMES: [&str; 4] = [".localhost", ".local", ".internal", ".home.arpa"];

/// What a sentence or Markdown puts right before an address that has no `https://`.
const BEFORE_AN_ADDRESS: &[char] = &['(', '[', '{', '<', '"', '\'', '*', '_', '`'];

/// What a sentence or Markdown puts right after an address. Each can also be its last letter.
const AFTER_AN_ADDRESS: &[char] = &[
    '.', ',', ';', ':', '!', '?', ')', ']', '}', '>', '"', '\'', '*', '_', '`', '~',
];

/// What no address holds as it is, so an address in a text ends before it.
const NEVER_IN_AN_ADDRESS: &[char] = &['<', '>', '"', '`', '|', '\\', '^', '{', '}'];

/// Why a text is no address that Halter opens on the web.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BadWebAddress {
    /// It is not an address of a web page.
    #[error("it is not an address that starts with https:// or http:// and names a site")]
    NotAnAddress,
    /// It holds a user name or a password.
    #[error("it holds a user name or a password")]
    HoldsAUser,
    /// It names something the public web can't reach.
    #[error("it is not on the public web")]
    NotPublic,
}

/// An address of a page on the public web, in the one form every way to write it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAddress(Url);

impl WebAddress {
    /// Reads `text` the way a browser does.
    pub fn read(text: &str) -> Result<Self, BadWebAddress> {
        let url = Url::parse(text).map_err(|_| BadWebAddress::NotAnAddress)?;
        if !matches!(url.scheme(), "https" | "http") {
            return Err(BadWebAddress::NotAnAddress);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(BadWebAddress::HoldsAUser);
        }
        let host = url.host_str().and_then(read_host);
        let is_on_the_web = match host.ok_or(BadWebAddress::NotAnAddress)? {
            TargetHost::Address(address) => is_public(address),
            TargetHost::Name(name) => {
                name.contains('.') && !LOCAL_NAMES.iter().any(|local| name.ends_with(local))
            }
        };
        if !is_on_the_web {
            return Err(BadWebAddress::NotPublic);
        }
        Ok(Self(url))
    }

    /// The address as a request holds it, in ASCII.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Whether this and `other` are one page to a person: `http` or `https`, and a slash at the
    /// end or none, make no difference.
    ///
    /// A page can learn only which of these few forms was asked for, so a secret has no room in
    /// the difference.
    fn is_the_page_of(&self, other: &Self) -> bool {
        fn parts(url: &Url) -> (Option<Host<&str>>, Option<u16>, &str, Option<&str>) {
            // One slash and not all of them, since their number could tell a page something.
            let path = url.path().strip_suffix('/').unwrap_or(url.path());
            (url.host(), url.port(), path, url.query())
        }
        let place = self.0.fragment();
        parts(&self.0) == parts(&other.0) && (place.is_none() || place == other.0.fragment())
    }
}

/// Whether the session may open `address`: it stands in the user's own words, or among the
/// addresses a web search returned, on the branch of the record the conversation is on.
///
/// An address in a page, a command's output or a file that came with a prompt does not count.
/// Whoever wrote it could have put what the model knows into it.
pub(crate) fn may_open(address: &WebAddress, lines: &[Line]) -> bool {
    active_path(lines).into_iter().any(|line| {
        if let Entry::PromptStarted { text, .. } | Entry::UserMessage { text, .. } = &line.entry {
            addresses_in(own_words(text)).any(|known| address.is_the_page_of(&known))
        } else if let Entry::ToolCallFinished { addresses, .. } = &line.entry {
            let known = addresses.iter().map(|known| WebAddress::read(known));
            known.flatten().any(|known| address.is_the_page_of(&known))
        } else {
            false
        }
    })
}

/// Every address a person can mean by a word of `text`, `example.com/docs` without its
/// `https://` included. A word has more than one reading when marks follow the address, since a
/// mark can belong to it.
fn addresses_in(text: &str) -> impl Iterator<Item = WebAddress> {
    text.split_whitespace().flat_map(|word| {
        let starts = starts_in(word);
        let mut readings: Vec<String> = Vec::new();
        for (number, &start) in starts.iter().enumerate() {
            let written = &word[start..];
            let next = starts.get(number + 1).map_or(word.len(), |next| *next);
            for end in ends_of(written, next - start) {
                readings.extend(ends_without_marks(&written[..end]).map(str::to_owned));
            }
        }
        if starts.is_empty() {
            let bare = word.trim_start_matches(BEFORE_AN_ADDRESS);
            for end in ends_of(bare, bare.len()) {
                let forms = ends_without_marks(&bare[..end]);
                readings.extend(forms.map(|bare| format!("https://{bare}")));
            }
        }
        readings
            .into_iter()
            .filter_map(|reading| WebAddress::read(&reading).ok())
    })
}

/// Where `https://` and `http://` stand in `word`.
fn starts_in(word: &str) -> Vec<usize> {
    let lower = word.to_ascii_lowercase();
    let mut starts: Vec<usize> = ["https://", "http://"]
        .iter()
        .flat_map(|scheme| lower.match_indices(scheme).map(|(start, _)| start))
        .collect();
    starts.sort_unstable();
    starts
}

/// Where an address at the start of `text` can end: before what no address holds, before the
/// `next` address of the same word, before the `](` of a Markdown link, and before a letter
/// that is not ASCII, since not every language puts a space there.
fn ends_of(text: &str, next: usize) -> [usize; 4] {
    let last = text.find(NEVER_IN_AN_ADDRESS).unwrap_or(text.len());
    let before = |end: Option<usize>| end.map_or(last, |end| end.min(last));
    [
        last,
        before(Some(next)),
        before(text.find("](")),
        before(text.find(|letter: char| !letter.is_ascii())),
    ]
}

/// `text`, and `text` without the last of the marks at its end, without the last two and so on.
fn ends_without_marks(text: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(text), |text| text.strip_suffix(AFTER_AN_ADDRESS))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the user's `words` let the session open `address`.
    fn named(words: &str, address: &str) -> bool {
        let address = WebAddress::read(address).unwrap();
        addresses_in(words).any(|known| address.is_the_page_of(&known))
    }

    #[test]
    fn an_address_is_found_however_the_user_writes_it() {
        let page = "https://docs.example/a_b/c.html?x=1&y=2";
        for words in [
            "https://docs.example/a_b/c.html?x=1&y=2",
            "Read http://docs.example/a_b/c.html?x=1&y=2 please",
            "docs.example/a_b/c.html?x=1&y=2",
            "(see docs.example/a_b/c.html?x=1&y=2).",
            "See HTTPS://Docs.Example/a_b/c.html?x=1&y=2, then stop",
            "[the docs](https://docs.example/a_b/c.html?x=1&y=2).",
            "[https://docs.example/a_b/c.html?x=1&y=2](https://other.example)",
            "<https://docs.example/a_b/c.html?x=1&y=2>",
            "https://other.example,https://docs.example/a_b/c.html?x=1&y=2;",
            "https://docs.example/a_b/c.html?x=1&y=2,https://other.example",
            "**https://docs.example/a_b/c.html?x=1&y=2**",
            "先看https://docs.example/a_b/c.html?x=1&y=2。谢谢",
            "https://docs.example/a_b/c.html?x=1&y=2#part-3",
        ] {
            assert!(named(words, page), "{words}");
        }
        assert!(named(
            "https://en.example/Ada_(name)",
            "https://en.example/Ada_(name)"
        ));
        assert!(named("https://a.example/docs/", "http://a.example/docs"));
        assert!(named("https://a.example/#b", "https://a.example#b"));
        assert!(named(
            "https://a.example/Übung",
            "https://a.example/%C3%9Cbung"
        ));
    }

    #[test]
    fn an_address_that_only_looks_like_one_the_user_wrote_is_not_it() {
        let words = "Read https://docs.example/guide?x=1 and shop.example/a.";
        for address in [
            "https://docs.example/",
            "https://docs.example/guide",
            "https://docs.example/guide?x=1&key=abc",
            "https://docs.example/guide?x=12",
            "https://docs.example/guide?x=1#abc",
            "https://docs.example/Guide?x=1",
            "https://docs.example/guide/abc?x=1",
            "https://docs.example/guide//?x=1",
            "https://docs.example:8443/guide?x=1",
            "https://docs.example.evil.example/guide?x=1",
            "https://abc.docs.example/guide?x=1",
            "https://evil.example/https://docs.example/guide?x=1",
            "https://dосs.example/guide?x=1",
            "https://shop.example/",
            "https://shop.example/a.b",
            "https://p.example/a",
        ] {
            assert!(!named(words, address), "{address}");
        }
    }

    #[test]
    fn only_a_page_of_the_public_web_is_an_address() {
        use BadWebAddress::{HoldsAUser, NotAnAddress, NotPublic};
        for (text, why) in [
            ("docs.example", NotAnAddress),
            ("", NotAnAddress),
            ("file:///etc/passwd", NotAnAddress),
            ("ftp://docs.example/", NotAnAddress),
            ("https://docs..example/", NotAnAddress),
            ("https://kim@docs.example/", HoldsAUser),
            ("https://:made-up@docs.example/", HoldsAUser),
            ("https://docs.example@evil.example/", HoldsAUser),
            ("http://localhost:3000/", NotPublic),
            ("http://app.localhost/", NotPublic),
            ("https://intranet/", NotPublic),
            ("https://db.internal./", NotPublic),
            ("http://192.168.1.4/", NotPublic),
            ("http://2130706433/", NotPublic),
            ("http://[::1]/", NotPublic),
            ("http://169.254.169.254/latest", NotPublic),
        ] {
            assert_eq!(WebAddress::read(text), Err(why), "{text}");
        }
        for text in ["https://8.8.8.8/", "http://local.example:8080/x"] {
            assert_eq!(WebAddress::read(text).unwrap().as_str(), text);
        }
    }
}
