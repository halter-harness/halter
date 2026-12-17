//! One word of a shell command as bash would see it: its text once quotes are removed, when that
//! text is fixed, and the commands its substitutions run.

use brush_parser::ParserOptions;
use brush_parser::word::{self, BraceExpressionOrText, WordPiece, WordPieceWithSource};

/// A word the gate has read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShellWord {
    /// The word's text with its quotes removed, or `None` when bash builds it at run time from a
    /// variable, a substitution, a wildcard or a brace pattern.
    pub(crate) text: Option<String>,
    /// The text of each command the word's substitutions run, outermost first.
    pub(crate) commands: Vec<String>,
}

/// A word that does not parse as bash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WordDoesNotParse;

/// Reads a word as it stands in a command.
pub(crate) fn read_word(raw: &str) -> Result<ShellWord, WordDoesNotParse> {
    let options = ParserOptions::default();
    let pieces = word::parse(raw, &options).map_err(|_| WordDoesNotParse)?;
    let mut reader = PieceReader::default();
    reader.read(&pieces, Quoting::None, raw)?;
    if has_brace_pattern(raw, &options)? {
        reader.literal = false;
    }
    Ok(reader.finish())
}

/// Reads the body of a here-document whose delimiter was not quoted, where `$` and `` ` `` still
/// expand.
pub(crate) fn read_expanding_text(raw: &str) -> Result<ShellWord, WordDoesNotParse> {
    let pieces =
        word::parse_heredoc(raw, &ParserOptions::default()).map_err(|_| WordDoesNotParse)?;
    let mut reader = PieceReader::default();
    reader.read(&pieces, Quoting::HereDocument, raw)?;
    Ok(reader.finish())
}

/// Where a piece stands, which decides what a backslash and a wildcard character mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quoting {
    None,
    Double,
    HereDocument,
}

#[derive(Debug)]
struct PieceReader {
    text: String,
    literal: bool,
    commands: Vec<String>,
}

impl Default for PieceReader {
    fn default() -> Self {
        Self {
            text: String::new(),
            literal: true,
            commands: Vec::new(),
        }
    }
}

impl PieceReader {
    fn finish(self) -> ShellWord {
        ShellWord {
            text: self.literal.then_some(self.text),
            commands: self.commands,
        }
    }

    fn read(
        &mut self,
        pieces: &[WordPieceWithSource],
        quoting: Quoting,
        source: &str,
    ) -> Result<(), WordDoesNotParse> {
        for piece in pieces {
            self.read_piece(piece, quoting, source)?;
        }
        Ok(())
    }

    fn read_piece(
        &mut self,
        piece: &WordPieceWithSource,
        quoting: Quoting,
        source: &str,
    ) -> Result<(), WordDoesNotParse> {
        match &piece.piece {
            WordPiece::Text(text) => {
                if quoting == Quoting::None && is_pattern(text) {
                    self.literal = false;
                }
                self.text.push_str(text);
            }
            WordPiece::SingleQuotedText(text) => self.text.push_str(text),
            WordPiece::AnsiCQuotedText(text) => {
                // `$'\x74'` is a `t` to bash. Rather than decode every escape, a backslash
                // makes the word one the gate does not trust.
                if text.contains('\\') {
                    self.literal = false;
                }
                self.text.push_str(text);
            }
            WordPiece::DoubleQuotedSequence(inner)
            | WordPiece::GettextDoubleQuotedSequence(inner) => {
                self.read(inner, Quoting::Double, source)?;
            }
            WordPiece::TildeExpansion(_) => self.text.push('~'),
            WordPiece::EscapeSequence(escape) => self.push_escape(escape, quoting),
            WordPiece::CommandSubstitution(command)
            | WordPiece::BackquotedCommandSubstitution(command) => {
                self.literal = false;
                self.commands.push(command.clone());
            }
            WordPiece::ParameterExpansion(_) => {
                self.literal = false;
                // `${X:-$(cmd)}` runs `cmd`. The text between the braces is read again for
                // substitutions like that one.
                let inside = source
                    .get(piece.start_index..piece.end_index)
                    .ok_or(WordDoesNotParse)?;
                let inside = inside
                    .strip_prefix("${")
                    .and_then(|rest| rest.strip_suffix('}'));
                if let Some(inside) = inside {
                    self.read_inner(inside)?;
                }
            }
            WordPiece::ArithmeticExpression(expression) => {
                self.literal = false;
                self.read_inner(&expression.value)?;
            }
        }
        Ok(())
    }

    fn push_escape(&mut self, escape: &str, quoting: Quoting) {
        let escaped = escape.strip_prefix('\\').unwrap_or(escape);
        let kept = match quoting {
            Quoting::None => true,
            Quoting::Double => escaped.starts_with(['$', '`', '"', '\\', '\n']),
            Quoting::HereDocument => escaped.starts_with(['$', '`', '\\', '\n']),
        };
        if !kept {
            self.text.push('\\');
        }
        if escaped != "\n" {
            self.text.push_str(escaped);
        }
    }

    /// Collects the commands of the substitutions inside an expansion's own text.
    fn read_inner(&mut self, inside: &str) -> Result<(), WordDoesNotParse> {
        if !inside.contains(['$', '`']) {
            return Ok(());
        }
        let inner = read_expanding_text(inside)?;
        self.commands.extend(inner.commands);
        Ok(())
    }
}

/// Whether unquoted text holds a wildcard or an extended pattern, which bash matches against
/// file names. A `[` with no `]` after it, as in the `[` command, is plain text.
fn is_pattern(text: &str) -> bool {
    let bracket = text
        .find('[')
        .is_some_and(|start| text[start..].contains(']'));
    bracket || text.contains(['*', '?', '('])
}

/// Whether bash would expand a brace pattern such as `{a,b}` or `{1..3}` in the word.
fn has_brace_pattern(raw: &str, options: &ParserOptions) -> Result<bool, WordDoesNotParse> {
    if !raw.contains('{') {
        return Ok(false);
    }
    let parts = word::parse_brace_expansions(raw, options).map_err(|_| WordDoesNotParse)?;
    Ok(parts.is_some_and(|parts| {
        parts
            .iter()
            .any(|part| matches!(part, BraceExpressionOrText::Expr(_)))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(raw: &str) -> Option<String> {
        read_word(raw).unwrap().text
    }

    #[test]
    fn quotes_are_removed_from_a_fixed_word() {
        assert_eq!(text("'terraform'").as_deref(), Some("terraform"));
        assert_eq!(text("\"des\"troy").as_deref(), Some("destroy"));
        assert_eq!(text("de\\stroy").as_deref(), Some("destroy"));
        assert_eq!(text("\"a\\$b\\q\"").as_deref(), Some("a$b\\q"));
        assert_eq!(text("'*'").as_deref(), Some("*"));
        assert_eq!(text("'{a,b}'").as_deref(), Some("{a,b}"));
        assert_eq!(text("~/repo").as_deref(), Some("~/repo"));
    }

    #[test]
    fn a_word_bash_builds_has_no_text() {
        for raw in [
            "$verb",
            "${verb}",
            "\"$verb\"",
            "$(echo destroy)",
            "`echo destroy`",
            "de*",
            "de?troy",
            "[d]estroy",
            "{destroy,apply}",
            "x{1..3}",
            "$'\\x64estroy'",
            "$((1+2))",
            "@(destroy)",
        ] {
            assert_eq!(text(raw), None, "{raw}");
        }
        assert_eq!(text("[").as_deref(), Some("["));
    }

    #[test]
    fn substitutions_are_collected_wherever_they_sit() {
        let word = read_word("\"a$(b \"c\")d\"`e`").unwrap();
        assert_eq!(word.commands, ["b \"c\"", "e"]);
        let word = read_word("${X:-$(rm -rf y)}").unwrap();
        assert_eq!(word.commands, ["rm -rf y"]);
        let word = read_word("$((1+$(id -u)))").unwrap();
        assert_eq!(word.commands, ["id -u"]);
        let word = read_expanding_text("a $(b) \\$(c) 'd'\n").unwrap();
        assert_eq!(word.commands, ["b"]);
        assert_eq!(word.text, None);
        let body = read_expanding_text("a \\$(c) 'd'\n").unwrap();
        assert_eq!(body.text.as_deref(), Some("a $(c) 'd'\n"));
    }
}
