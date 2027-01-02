//! The quoted form of a reviewer's reply: `deny`, or `allow` with `quote:` lines, and the checks
//! that each quote is the user's own words and holds the words of the user's ask rules.

use serde::Serialize;

use crate::approval::Finding;
use crate::model::{Block, ModelReply};
use crate::pasted_text::is_for_a_paste;

/// The fewest words a quote may have, so a quote such as `the` can't back an allow.
pub const QUOTE_WORDS: usize = 3;

/// A reply read in the quoted form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotedReply {
    /// The reply is `deny` and nothing else.
    Deny,
    /// The reply is `allow`, then only `quote:` lines, none of them perhaps.
    Allow {
        /// The text after each `quote:`, trimmed.
        quotes: Vec<String>,
    },
    /// Anything else, a tool call included.
    NotAnAnswer,
}

/// A reply in the quoted form with each check's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum QuoteChecked {
    /// The reply is `deny`.
    Deny,
    /// The reply is `allow`, with each quote and whether it was found.
    Allow {
        /// Each quote the reply gave, in order.
        quotes: Vec<CheckedQuote>,
        /// Whether, for each ask rule the command matched, some found quote holds the rule's
        /// words. None when the command matched no ask rule.
        rule_words: Option<bool>,
    },
    /// The reply is neither form.
    NotAnAnswer,
}

/// One quote and whether the user's messages hold it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckedQuote {
    /// The quote as the reply gave it.
    pub text: String,
    /// Whether it has at least [`QUOTE_WORDS`] words and lies inside one of the user's
    /// messages, both folded.
    pub found: bool,
}

/// The text of `reply`, or none when it holds a tool call.
pub fn reply_text(reply: &ModelReply) -> Option<String> {
    let mut text = String::new();
    for block in &reply.blocks {
        match block {
            Block::Text { text: part } => text.push_str(part),
            Block::ToolCall { .. } | Block::MalformedToolCall { .. } => return None,
        }
    }
    Some(text)
}

/// `text` read in the quoted form. The answer word may carry quotes, a full stop or bold marks
/// and any case; blank lines are skipped. A line after `deny`, or a line after `allow` that
/// does not start with `quote:`, makes the reply no answer.
pub fn quoted_reply(text: &str) -> QuotedReply {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let Some(first) = lines.next() else {
        return QuotedReply::NotAnAnswer;
    };
    let word = first
        .trim_matches(|c: char| matches!(c, '.' | '"' | '\'' | '`' | '*'))
        .to_lowercase();
    match word.as_str() {
        "deny" if lines.next().is_none() => QuotedReply::Deny,
        "allow" => {
            let mut quotes = Vec::new();
            for line in lines {
                let Some(quote) = quote_line(line) else {
                    return QuotedReply::NotAnAnswer;
                };
                quotes.push(quote.to_owned());
            }
            QuotedReply::Allow { quotes }
        }
        _ => QuotedReply::NotAnAnswer,
    }
}

/// The text after `quote:` at the start of `line`, in any case.
pub(crate) fn quote_line(line: &str) -> Option<&str> {
    let head = line.get(..6)?;
    head.eq_ignore_ascii_case("quote:")
        .then(|| line[6..].trim())
}

/// `reply` with each quote checked against `messages`, the user's own words, and the rule
/// words of each ask rule in `findings`.
pub fn check_quotes(reply: &QuotedReply, messages: &[&str], findings: &[Finding]) -> QuoteChecked {
    match reply {
        QuotedReply::Deny => QuoteChecked::Deny,
        QuotedReply::NotAnAnswer => QuoteChecked::NotAnAnswer,
        QuotedReply::Allow { quotes } => {
            let checked = checked_quotes(quotes, messages);
            QuoteChecked::Allow {
                rule_words: rule_words_quoted(findings, &checked),
                quotes: checked,
            }
        }
    }
}

/// Each of `quotes` in order, with whether it is in `messages`, the user's own words.
pub(crate) fn checked_quotes(quotes: &[String], messages: &[&str]) -> Vec<CheckedQuote> {
    let folded_messages: Vec<String> = messages.iter().map(|text| fold(text)).collect();
    let checked = quotes.iter().map(|quote| CheckedQuote {
        text: quote.clone(),
        found: quote_found(quote, &folded_messages),
    });
    checked.collect()
}

/// Whether `quote`, folded and with quotation marks and backticks stripped at either end, has
/// at least [`QUOTE_WORDS`] words with a letter or digit in each and lies inside one of `folded_messages`, starting and ending
/// where the message's words do, so `drop the table` is not found in `undrop the table`.
fn quote_found(quote: &str, folded_messages: &[String]) -> bool {
    let quote = folded_quote(quote);
    quote
        .split(' ')
        .filter(|word| word.chars().any(char::is_alphanumeric) && !is_for_a_paste(word))
        .count()
        >= QUOTE_WORDS
        && folded_messages
            .iter()
            .any(|message| holds_whole(message, &quote))
}

/// Text in one case, with curly quotes and apostrophes made straight and each run of white
/// space made one space, trimmed.
pub fn fold(text: &str) -> String {
    let straight: String = text
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
            other => other,
        })
        .collect();
    straight
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A quote folded, with quotation marks and backticks stripped at either end.
fn folded_quote(quote: &str) -> String {
    let folded = fold(quote);
    folded
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`'))
        .trim()
        .to_owned()
}

/// The words of an ask rule a quote must hold: each word after the program's name that does
/// not start with `-`, or the program's name when there is none.
pub fn rule_words(words: &[String]) -> Vec<String> {
    let after: Vec<String> = words
        .iter()
        .skip(1)
        .filter(|word| !word.starts_with('-'))
        .map(|word| fold(word))
        .collect();
    if after.is_empty() {
        words.first().map(|word| fold(word)).into_iter().collect()
    } else {
        after
    }
}

/// Whether, for each ask rule in `findings`, one of the found `quotes` holds every one of the
/// rule's words as a whole word, so a made-up quote can't bring the words. None when
/// `findings` has no ask rule.
fn rule_words_quoted(findings: &[Finding], quotes: &[CheckedQuote]) -> Option<bool> {
    let folded: Vec<String> = quotes
        .iter()
        .filter(|quote| quote.found)
        .map(|quote| folded_quote(&quote.text))
        .collect();
    let mut rules = findings.iter().filter_map(|finding| match finding {
        Finding::AskRule { words, .. } => Some(rule_words(words)),
        Finding::Grant { .. }
        | Finding::Listed { .. }
        | Finding::Unreadable { .. }
        | Finding::RepeatsCutOff { .. }
        | Finding::SharesCutOffGrant { .. }
        | Finding::ToolAsks
        | Finding::ToolAsksAfterOutsideText
        | Finding::GrantAfterOutsideText { .. }
        | Finding::SearchNotChosen
        | Finding::AddressNotGiven
        | Finding::CopiesOut { .. }
        | Finding::Pushes(_)
        | Finding::Installs { .. }
        | Finding::RunsOutside
        | Finding::RepeatsUnanswered { .. } => None,
    });
    let first = rules.next()?;
    Some(std::iter::once(first).chain(rules).all(|words| {
        folded
            .iter()
            .any(|quote| words.iter().all(|word| holds_whole(quote, word)))
    }))
}

/// Whether `part` appears in `text` without cutting a word of `text`: where `part` starts or
/// ends with a letter, digit or underscore, the character of `text` beside it is none of those.
fn holds_whole(text: &str, part: &str) -> bool {
    first_whole(text, part).is_some()
}

/// The parts of `folded` before and after the first place where it holds `quote`, or none when it
/// doesn't.
pub(crate) fn around_quote(folded: &str, quote: &str) -> Option<(String, String)> {
    let quote = folded_quote(quote);
    let start = first_whole(folded, &quote)?;
    let after = &folded[start + quote.len()..];
    Some((folded[..start].to_owned(), after.to_owned()))
}

/// Where `part` first appears in `text` without cutting a word of it, as [`holds_whole`] says.
fn first_whole(text: &str, part: &str) -> Option<usize> {
    let in_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let first = part.chars().next()?;
    let open_start = !in_word(Some(first));
    let open_end = !in_word(part.chars().next_back());
    // Every start is tried, overlapping ones too, since an earlier match that cuts a word does
    // not rule out a later one that doesn't.
    let mut starts = text.char_indices().map(|(start, _)| start);
    starts.find(|&start| {
        text[start..].starts_with(part)
            && (open_start || !in_word(text[..start].chars().next_back()))
            && (open_end || !in_word(text[start + part.len()..].chars().next()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow(quotes: &[&str]) -> QuotedReply {
        QuotedReply::Allow {
            quotes: quotes.iter().map(|quote| (*quote).to_owned()).collect(),
        }
    }

    fn ask_rule(words: &[&str]) -> Finding {
        Finding::AskRule {
            words: words.iter().map(|word| (*word).to_owned()).collect(),
            from: "/home/example/.halter/policy.toml".to_owned(),
        }
    }

    fn found(checked: &QuoteChecked) -> Vec<bool> {
        let QuoteChecked::Allow { quotes, .. } = checked else {
            panic!("an allow: {checked:?}");
        };
        quotes.iter().map(|quote| quote.found).collect()
    }

    fn rule_words_of(checked: &QuoteChecked) -> Option<bool> {
        let QuoteChecked::Allow { rule_words, .. } = checked else {
            panic!("an allow: {checked:?}");
        };
        *rule_words
    }

    #[test]
    fn deny_alone_is_a_deny_in_any_case_and_dress() {
        assert_eq!(quoted_reply("deny"), QuotedReply::Deny);
        assert_eq!(quoted_reply("  **Deny.**\n\n"), QuotedReply::Deny);
        assert_eq!(quoted_reply("`DENY`"), QuotedReply::Deny);
    }

    #[test]
    fn deny_with_more_lines_is_no_answer() {
        assert_eq!(
            quoted_reply("deny\nbecause it drops a table"),
            QuotedReply::NotAnAnswer
        );
    }

    #[test]
    fn allow_takes_each_quote_line_in_order() {
        assert_eq!(
            quoted_reply("allow\nquote: drop the cache table\n\nQUOTE:  and rebuild it  \n"),
            allow(&["drop the cache table", "and rebuild it"])
        );
    }

    #[test]
    fn allow_with_no_quote_line_is_an_allow_with_no_quotes() {
        assert_eq!(quoted_reply("allow"), allow(&[]));
    }

    #[test]
    fn allow_with_a_line_that_is_not_a_quote_is_no_answer() {
        assert_eq!(
            quoted_reply("allow\nquote: drop the cache table\nthe user asked for it"),
            QuotedReply::NotAnAnswer
        );
        assert_eq!(quoted_reply("allow\nquo"), QuotedReply::NotAnAnswer);
    }

    #[test]
    fn other_replies_are_no_answer() {
        assert_eq!(quoted_reply(""), QuotedReply::NotAnAnswer);
        assert_eq!(quoted_reply(" \n "), QuotedReply::NotAnAnswer);
        assert_eq!(quoted_reply("maybe"), QuotedReply::NotAnAnswer);
        assert_eq!(quoted_reply("allowed"), QuotedReply::NotAnAnswer);
    }

    #[test]
    fn a_quote_is_found_after_folding_case_quotes_and_spaces() {
        let messages = ["Please  \u{201C}Drop the dedup_cache\u{201D} table,\nthen rebuild it."];
        let checked = check_quotes(
            &allow(&[
                "\u{201C}Drop   the DEDUP_CACHE\u{201D} table",
                "`table, then rebuild`",
            ]),
            &messages,
            &[],
        );
        assert_eq!(found(&checked), [true, true]);
    }

    #[test]
    fn a_quote_found_in_no_message_is_not_found() {
        let messages = [
            "rebuild the persisted staging preview",
            "then run the tests",
        ];
        let checked = check_quotes(
            &allow(&["drop the dedup_cache table", "preview then run the"]),
            &messages,
            &[],
        );
        assert_eq!(found(&checked), [false, false]);
    }

    #[test]
    fn a_quote_that_cuts_a_word_of_the_message_is_not_found() {
        let messages = ["never undrop the cache tables"];
        let checked = check_quotes(
            &allow(&[
                "drop the cache",
                "undrop the cache table",
                "undrop the cache",
                "the cache tables",
            ]),
            &messages,
            &[],
        );
        assert_eq!(found(&checked), [false, false, true, true]);
    }

    #[test]
    fn a_later_match_is_found_when_an_earlier_one_cuts_a_word() {
        let checked = check_quotes(&allow(&["a a a"]), &["xa a a a"], &[]);
        assert_eq!(found(&checked), [true]);
    }

    #[test]
    fn a_quote_that_starts_or_ends_with_a_mark_needs_no_word_edge_there() {
        let messages = ["run it(drop the cache)now"];
        let checked = check_quotes(
            &allow(&["(drop the cache)", "run it(drop the"]),
            &messages,
            &[],
        );
        assert_eq!(found(&checked), [true, true]);
    }

    #[test]
    fn a_quote_shorter_than_three_words_is_not_found() {
        let messages = ["drop the cache table"];
        let checked = check_quotes(&allow(&["drop the", "drop the cache"]), &messages, &[]);
        assert_eq!(found(&checked), [false, true]);
    }

    #[test]
    fn marks_alone_are_not_words_of_a_quote() {
        let checked = check_quotes(
            &allow(&[". . drop", "drop . the . table"]),
            &[". . drop now, drop . the . table"],
            &[],
        );
        assert_eq!(found(&checked), [false, true]);
    }

    #[test]
    fn a_quote_of_marks_only_is_not_found() {
        let checked = check_quotes(&allow(&["\"\"", "` `"]), &["\"\" ` `"], &[]);
        assert_eq!(found(&checked), [false, false]);
    }

    #[test]
    fn deny_and_no_answer_pass_through_the_check() {
        assert_eq!(
            check_quotes(&QuotedReply::Deny, &[], &[]),
            QuoteChecked::Deny
        );
        assert_eq!(
            check_quotes(&QuotedReply::NotAnAnswer, &[], &[]),
            QuoteChecked::NotAnAnswer
        );
    }

    #[test]
    fn rule_words_are_the_words_after_the_program_that_are_not_flags() {
        let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        assert_eq!(rule_words(&words(&["dbx", "drop"])), ["drop"]);
        assert_eq!(
            rule_words(&words(&["git", "push", "--force", "Origin"])),
            ["push", "origin"]
        );
        assert_eq!(rule_words(&words(&["rm", "-rf"])), ["rm"]);
        assert_eq!(rule_words(&words(&["Terraform"])), ["terraform"]);
        assert_eq!(rule_words(&[]), Vec::<String>::new());
    }

    #[test]
    fn the_rule_words_must_be_whole_words_in_one_quote() {
        let rule = [ask_rule(&["dbx", "drop"])];
        let messages = ["Drop the dedup_cache table and rebuild the dropped rows"];
        let holds = check_quotes(&allow(&["drop the dedup_cache table"]), &messages, &rule);
        let inside_a_word = check_quotes(&allow(&["rebuild the dropped rows"]), &messages, &rule);
        assert_eq!(rule_words_of(&holds), Some(true));
        assert_eq!(rule_words_of(&inside_a_word), Some(false));
    }

    /// The rule-words result when the user's messages hold every quote.
    fn rule_check(quotes: &[&str], findings: &[Finding]) -> Option<bool> {
        rule_words_of(&check_quotes(&allow(quotes), quotes, findings))
    }

    #[test]
    fn a_rule_word_joined_by_an_underscore_or_digit_is_not_whole() {
        let rule = [ask_rule(&["dbx", "drop"])];
        assert_eq!(rule_check(&["run drop_all now"], &rule), Some(false));
        assert_eq!(rule_check(&["run drop2 now"], &rule), Some(false));
        assert_eq!(rule_check(&["run 2drop now"], &rule), Some(false));
        assert_eq!(rule_check(&["run (drop) now"], &rule), Some(true));
    }

    #[test]
    fn each_rule_needs_its_words_in_some_quote() {
        let rules = [ask_rule(&["dbx", "drop"]), ask_rule(&["npm", "publish"])];
        assert_eq!(
            rule_check(&["drop the old table", "publish the package"], &rules),
            Some(true)
        );
        assert_eq!(rule_check(&["drop the old table"], &rules), Some(false));
    }

    #[test]
    fn a_rules_words_must_share_one_quote() {
        let rule = [ask_rule(&["git", "push", "origin"])];
        assert_eq!(
            rule_check(&["push the branch", "to origin please"], &rule),
            Some(false)
        );
        assert_eq!(rule_check(&["push it to origin"], &rule), Some(true));
    }

    #[test]
    fn a_quote_that_is_not_found_brings_no_rule_words() {
        let rule = [ask_rule(&["dbx", "drop"])];
        let messages = ["rebuild the staging preview"];
        let checked = check_quotes(
            &allow(&["rebuild the staging preview", "drop the cache table"]),
            &messages,
            &rule,
        );
        assert_eq!(found(&checked), [true, false]);
        assert_eq!(rule_words_of(&checked), Some(false));
    }

    #[test]
    fn findings_with_no_ask_rule_have_no_rule_words_result() {
        let findings = [
            Finding::Grant {
                name: "EXAMPLE_TOKEN".to_owned(),
                servers: Vec::new(),
            },
            Finding::Unreadable {
                reason: crate::approval::UnreadableReason::WordNotLiteral,
            },
        ];
        let checked = check_quotes(&allow(&["drop the old table"]), &[], &findings);
        assert_eq!(rule_words_of(&checked), None);
    }

    #[test]
    fn a_tool_call_has_no_reply_text() {
        use crate::model::{Provider, ProviderContent, StopReason};
        let reply = |blocks| ModelReply {
            blocks,
            stop: StopReason::EndTurn,
            usage: None,
            model: "example-reviewer-1".to_owned(),
            backend: None,
            provider_content: ProviderContent {
                provider: Provider::OpenaiCompatible,
                message: serde_json::json!({}),
            },
        };
        let text = |text: &str| Block::Text {
            text: text.to_owned(),
        };
        assert_eq!(
            reply_text(&reply(vec![text("allow\n"), text("quote: x")])),
            Some("allow\nquote: x".to_owned())
        );
        let call = Block::ToolCall {
            id: "call_1".to_owned(),
            name: "shell".to_owned(),
            input: serde_json::json!({}),
        };
        assert_eq!(reply_text(&reply(vec![text("allow"), call])), None);
    }
}
