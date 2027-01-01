//! Turns one HTML file with a script of its own into an app that runs in a locked frame.

use std::collections::HashSet;

use crate::escaped::{escaped, without_escapes};
use crate::served_page::ServedPage;

/// The look of an app that has none of its own. Every rule of the app comes before these. Its colours
/// are light until something turns them with the system.
const BASE_STYLE: &str = include_str!("app.css");

/// Turns the colours of the base style dark where the system is.
const FOLLOWS_THE_SYSTEM: &str = ":where(:root) { color-scheme: light dark; }\n";

/// What an app may do in its frame: run the script, the style and the pictures that are in its file.
/// A browser that knows no `webrtc` leaves it out.
const POLICY: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
    img-src data: blob:; font-src data:; media-src data: blob:; form-action 'none'; \
    base-uri 'none'; frame-src 'none'; webrtc 'block'";

/// The attribute that locks the frame of an app. What is in it belongs to no site, so it reaches
/// nothing of the page around it.
pub(crate) const LOCK: &str = "sandbox=\"allow-scripts\"";

/// An HTML file as Halter keeps it to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// What its first `<title>` says, unless it has none or an empty one.
    pub title: Option<String>,
    /// The HTML to run. Nothing in it is checked, so it belongs only into the answer of
    /// [`app_in_its_frame`] or into an [`app_file`].
    pub content: String,
    /// The addresses of other computers in the file, each once. An app can't load them.
    pub addresses: Vec<String>,
}

/// The app that the file with this `html` makes.
pub fn app(html: &str) -> App {
    App {
        title: title(html),
        // The app's own doctype, head and body go on in this document, as HTML has it.
        content: format!(
            "<!doctype html>\n<meta charset=\"utf-8\">\n<style>\n{BASE_STYLE}{}</style>\n{html}",
            if has_a_look(html) {
                ""
            } else {
                FOLLOWS_THE_SYSTEM
            }
        ),
        addresses: addresses(html),
    }
}

/// The answer that runs an app with this `content`, which is that of an [`App`]. It runs in a frame of
/// Halter's own pages and nowhere else.
pub fn app_in_its_frame(content: &str) -> ServedPage {
    ServedPage {
        html: content.to_owned(),
        policy: format!("{POLICY}; frame-ancestors 'self'; sandbox allow-scripts"),
    }
}

/// The HTML file of an app with this `title` and `content`, which is that of an [`App`].
///
/// It works without Halter, and its frame is as locked as that in Halter's page. A browser loads
/// nothing for it. Its script can still reach another computer in the two ways that no browser closes:
/// WebRTC, and looking up or connecting to a host ahead of time.
pub fn app_file(title: &str, content: &str) -> String {
    let title = escaped(title);
    // Only these two mean something in an attribute, and every other character is the app's own.
    let content = content.replace('&', "&amp;").replace('"', "&quot;");
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\">\n\
         <meta http-equiv=\"x-dns-prefetch-control\" content=\"off\">\n\
         <meta name=\"referrer\" content=\"no-referrer\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <title>{title}</title>\n<style>\n\
         body {{ margin: 0; }}\n\
         iframe {{ display: block; width: 100%; height: 100vh; border: 0; }}\n</style>\n</head>\n\
         <body>\n<iframe {LOCK} title=\"{title}\" srcdoc=\"{content}\"></iframe>\n</body>\n</html>\n"
    )
}

/// Whether the app sets any style. It can count on the black text of a browser then, and set only what
/// is behind it, so that light text would be lost.
fn has_a_look(html: &str) -> bool {
    html.to_ascii_lowercase().contains("style")
}

fn title(html: &str) -> Option<String> {
    // ASCII letters alone change, so every place is the same in both.
    let small = html.to_ascii_lowercase();
    let mut tags = small
        .match_indices("<title")
        .map(|(at, tag)| at + tag.len());
    let after = tags.find(|&after| {
        small[after..].starts_with(|letter: char| letter == '>' || letter.is_whitespace())
    })?;
    let start = after + small[after..].find('>')? + 1;
    let end = start + small[start..].find("</title")?;
    let words = without_escapes(&html[start..end]);
    let words: Vec<&str> = words.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The addresses in `html` that lead to another computer, each once, in the order of the file.
fn addresses(html: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut known = HashSet::new();
    // Where the last address ended. What looks like one within it is a part of it.
    let mut ended = 0;
    for (at, _) in html.match_indices("//") {
        let before = &html[..at];
        let scheme = ["https:", "http:", "wss:", "ws:"]
            .iter()
            .find(|scheme| ends_with_word(before, scheme));
        let is_bare = before.ends_with(['"', '\'', '=', '(']);
        if at < ended || (scheme.is_none() && !is_bare) {
            continue;
        }
        let rest = &html[at..];
        let rest = &rest[..rest.find(ends_an_address).unwrap_or(rest.len())];
        ended = at + rest.len();
        let host = rest[2..].split(['/', '?', '#', ':']).next();
        let host = host.unwrap_or_default();
        // Without a scheme these are also how a comment in a script starts.
        let is_host = !host.is_empty() && (scheme.is_some() || host.contains('.'));
        // The names of SVG and its kin look like addresses, and nothing loads them.
        if !is_host || host == "www.w3.org" {
            continue;
        }
        let address = format!("{}{rest}", scheme.unwrap_or(&""));
        if known.insert(address.clone()) {
            found.push(address);
        }
    }
    found
}

fn ends_an_address(letter: char) -> bool {
    letter.is_whitespace() || "\"'`<>()\\,;{}".contains(letter)
}

/// Whether `text` ends with `word`, in large or small letters, and not with a longer word.
fn ends_with_word(text: &str, word: &str) -> bool {
    let Some(start) = text.len().checked_sub(word.len()) else {
        return false;
    };
    let is_there = text
        .get(start..)
        .is_some_and(|end| end.eq_ignore_ascii_case(word));
    is_there && !text[..start].ends_with(|letter: char| letter.is_ascii_alphanumeric())
}
