//! Writes text so that a browser reads none of it as HTML, and reads such text back.

/// `text` as it stands in HTML, between tags and in an attribute in double quotes, without the
/// characters that turn the text around.
pub(crate) fn escaped(text: &str) -> String {
    let mut html = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            turning if turns_text(turning) => {}
            other => html.push(other),
        }
    }
    html
}

/// `html` with each of the usual escapes as the character that it stands for.
pub(crate) fn without_escapes(html: &str) -> String {
    let escapes = [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&nbsp;", " "),
        ("&ndash;", "\u{2013}"),
        ("&mdash;", "\u{2014}"),
        // Last, since what it leaves is no escape.
        ("&amp;", "&"),
    ];
    let text = html.to_owned();
    escapes.iter().fold(text, |text, (escape, character)| {
        text.replace(escape, character)
    })
}

/// Whether `character` starts or ends a stretch of text with a direction of its own. Enough of them
/// reach past every limit that a page sets, and then the name of a host reads backwards. Text in
/// Arabic or Hebrew needs none.
pub(crate) fn turns_text(character: char) -> bool {
    matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
