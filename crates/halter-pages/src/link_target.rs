//! Decides which links of a document stay, and says where one leads.

use percent_encoding::percent_decode_str;
use url::Url;

/// Where a link leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// To the place in the same page with this name.
    Inside(String),
    /// To a web page.
    Web {
        /// The address, written as a browser reads it.
        address: String,
        /// The computer it leads to.
        host: String,
    },
    /// To a new mail to this address, or to several with commas between them.
    Mail(String),
    /// Nowhere that a page may lead.
    Refused,
}

impl LinkTarget {
    /// Where `address`, as the document has it, leads. A mail keeps its receivers alone, since the
    /// rest could add others that nobody sees.
    pub(crate) fn read(address: &str) -> LinkTarget {
        if let Some(name) = address.strip_prefix('#') {
            let name = percent_decode_str(name).decode_utf8_lossy();
            return LinkTarget::Inside(place_name(&name));
        }
        // A browser can read an odd address in another way than it looks, so the page gets the
        // address as it was read here.
        let Ok(url) = Url::parse(address) else {
            return LinkTarget::Refused;
        };
        match (url.scheme(), url.host_str()) {
            ("http" | "https", Some(host)) => LinkTarget::Web {
                host: host.to_owned(),
                address: url.into(),
            },
            ("mailto", _) => LinkTarget::Mail(url.path().to_owned()),
            _ => LinkTarget::Refused,
        }
    }

    /// What a reader has to be told beside the `words` of the link: the computer or the mail address
    /// it leads to, unless the words are just that.
    pub(crate) fn untold_by(&self, words: &str) -> Option<&str> {
        match self {
            LinkTarget::Web { host, .. } => (!is_address_at(words, host)).then_some(host),
            LinkTarget::Mail(address) => (words.trim() != address).then_some(address),
            LinkTarget::Inside(_) | LinkTarget::Refused => None,
        }
    }
}

/// The name that a place in a page has, for a heading with these `words` or for a link to it. A link
/// that was written for GitHub finds its heading.
pub(crate) fn place_name(words: &str) -> String {
    words
        .to_lowercase()
        .chars()
        .filter(|character| character.is_alphanumeric() || matches!(character, ' ' | '-' | '_'))
        .map(|character| if character == ' ' { '-' } else { character })
        .collect()
}

/// Whether `words` are a web address and nothing else, and one that a reader takes to be at `host`.
/// It may lack `https://`.
fn is_address_at(words: &str, host: &str) -> bool {
    let words = words.trim().to_lowercase();
    let after_scheme = words
        .strip_prefix("https://")
        .or_else(|| words.strip_prefix("http://"))
        .unwrap_or(&words);
    // The letters have to be the same ones too, since a browser takes some for others.
    after_scheme.starts_with(host)
        && !words
            .contains(|character: char| character.is_whitespace() || changes_direction(character))
        && Url::parse(&format!("https://{after_scheme}")).is_ok_and(|url| {
            url.host_str() == Some(host) && url.username().is_empty() && url.password().is_none()
        })
}

/// Whether `character` changes the direction of the text around it, so that a name can read as
/// another.
fn changes_direction(character: char) -> bool {
    matches!(
        character,
        '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_leads_to_the_web_to_a_mail_or_into_the_page() {
        let web = |address: &str, host: &str| LinkTarget::Web {
            address: address.to_owned(),
            host: host.to_owned(),
        };
        for (address, target) in [
            ("#a-place", LinkTarget::Inside("a-place".to_owned())),
            (
                "http://docs.example",
                web("http://docs.example/", "docs.example"),
            ),
            (
                "https:\\\\docs.example\\a",
                web("https://docs.example/a", "docs.example"),
            ),
            (
                "https://bank.example@evil.example/",
                web("https://bank.example@evil.example/", "evil.example"),
            ),
            (
                "https://dосs.example/",
                web("https://xn--ds-fmcm.example/", "xn--ds-fmcm.example"),
            ),
            (
                "mailto:kim@docs.example",
                LinkTarget::Mail("kim@docs.example".to_owned()),
            ),
            (
                "mailto:kim@docs.example,x@evil.example?bcc=y@evil.example",
                LinkTarget::Mail("kim@docs.example,x@evil.example".to_owned()),
            ),
            ("javascript:alert(1)", LinkTarget::Refused),
            ("java\nscript:alert(1)", LinkTarget::Refused),
            ("data:text/html,x", LinkTarget::Refused),
            ("file:///etc/passwd", LinkTarget::Refused),
            ("//evil.example/x", LinkTarget::Refused),
            ("other.md", LinkTarget::Refused),
            ("", LinkTarget::Refused),
        ] {
            assert_eq!(LinkTarget::read(address), target, "{address}");
        }
    }

    #[test]
    fn words_tell_where_a_link_leads_only_when_they_are_its_address() {
        for words in [
            "docs.example",
            " https://Docs.Example/guide ",
            "http://docs.example",
            "docs.example:8443",
            "docs.example?a#b",
        ] {
            assert!(is_address_at(words, "docs.example"), "{words}");
        }
        for words in [
            "the guide",
            "",
            "See docs.example",
            "docs.example.evil.test",
            "docs.example-evil.test",
            "a.docs.example",
            "https://bank.example/docs.example",
            "https://bank.example/?to=docs.example",
            "https://docs.example@bank.example/",
            "https://docs.example:x@bank.example/",
            "docs.example@docs.example",
            ":x@docs.example",
            "docs.example_.bank.example",
            "docs.example/\u{202e}elpmaxe.live",
        ] {
            assert!(!is_address_at(words, "docs.example"), "{words}");
        }
        // The second letter is a Cyrillic one.
        assert!(!is_address_at("d\u{43e}cs.example", "xn--dcs-tdd.example"));
        let mail = LinkTarget::read("mailto:kim@docs.example");
        assert_eq!(mail.untold_by("kim@docs.example"), None);
        assert_eq!(mail.untold_by("kim@bank.example"), Some("kim@docs.example"));
    }
}
