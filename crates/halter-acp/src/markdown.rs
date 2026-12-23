//! Text from elsewhere in the Markdown an editor reads, so that none of it is taken for Markdown.

/// `text` in a code block. The fence is longer than any run of backticks in the text, so the text
/// can't end it.
pub(crate) fn as_written(text: &str) -> String {
    let longest = text
        .split(|other| other != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let text = text.trim_end_matches('\n');
    format!("{fence}\n{text}\n{fence}")
}

/// `text` as running text, with a backslash before each character that would start something in
/// Markdown.
pub(crate) fn as_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if "\\`*_[]<>#|~&!".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_ends_no_code_block_and_starts_no_markdown() {
        assert_eq!(as_written("a\n\n"), "```\na\n```");
        assert_eq!(as_written("a ```` b"), "`````\na ```` b\n`````");
        assert_eq!(as_text("Run `a_b` <now>."), "Run \\`a\\_b\\` \\<now\\>.");
    }
}
