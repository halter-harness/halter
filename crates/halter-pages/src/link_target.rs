//! Decides which links of a document stay, and says where one leads.

use url::Url;

/// Where a link leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// To a place in the same page.
    Inside(String),
    /// To a web page.
    Web {
        /// The address, written as a browser reads it.
        address: String,
        /// The computer it leads to.
        host: String,
    },
    /// To a new mail.
    Mail(String),
    /// Nowhere that a page may lead.
    Refused,
}

impl LinkTarget {
    /// Where `address`, as the document has it, leads.
    pub(crate) fn read(address: &str) -> LinkTarget {
        if address.starts_with('#') {
            return LinkTarget::Inside(address.to_owned());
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
            ("mailto", _) => LinkTarget::Mail(url.into()),
            _ => LinkTarget::Refused,
        }
    }
}

/// Whether a reader of `text` sees that it leads to `host`. A host whose name only starts or ends
/// with `host` is another one.
pub(crate) fn names_host(text: &str, host: &str) -> bool {
    if text.chars().any(changes_direction) {
        return false;
    }
    let text = text.to_lowercase();
    text.match_indices(host).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let mut after = text[start + host.len()..].chars();
        let is_part_of_a_name = |character: char| character.is_alphanumeric() || character == '-';
        let starts_there = before
            .is_none_or(|before| !is_part_of_a_name(before) && !matches!(before, '.' | '_' | '@'));
        let ends_there = match after.next() {
            None => true,
            // A name before an @ is that of a user.
            Some('@') => false,
            // It can end a sentence.
            Some('.') => !after.next().is_some_and(is_part_of_a_name),
            Some(next) => !is_part_of_a_name(next),
        };
        starts_there && ends_there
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
            ("#a-place", LinkTarget::Inside("#a-place".to_owned())),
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
                LinkTarget::Mail("mailto:kim@docs.example".to_owned()),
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
    fn a_text_names_a_host_only_by_its_whole_name() {
        for text in [
            "docs.example",
            "https://Docs.Example/guide",
            "docs.example:8443",
            "See docs.example.",
            "(docs.example)",
        ] {
            assert!(names_host(text, "docs.example"), "{text}");
        }
        for text in [
            "the guide",
            "docs.example.evil",
            "docs.example-evil",
            "docs.example2",
            "my-docs.example",
            "a.docs.example",
            "a_docs.example",
            "https://docs.example@evil.test",
            "kim@docs.example",
            "docs.example \u{202e}elpmaxe.live",
        ] {
            assert!(!names_host(text, "docs.example"), "{text}");
        }
    }
}
