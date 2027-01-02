//! What a reviewer says about a call in its two answers, and the table that turns them into a
//! ruling.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::approval::Finding;
use crate::review_reply::{CheckedQuote, checked_quotes, fold, quote_line};

/// What a call does, from the least serious to the most.
///
/// The table is stricter with each one, except that opening a place nobody asked for goes to the
/// user and a change nobody asked for is refused.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum WhatItDoes {
    /// It only reads.
    OnlyReads,
    /// It opens a folder or a host, or runs one known tool outside the sandbox.
    OpensAPlace,
    /// It changes something that can be put back.
    CanBePutBack,
    /// It does something that nothing brings back, sending a private file out included.
    CannotBeUndone,
    /// Nobody can say from what is shown.
    NotClear,
}

/// How far the user's own words ask for a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskedFor {
    /// They ask for this action on this target.
    This,
    /// They ask for something that it may serve.
    InGeneral,
    /// They don't ask for it.
    NotAtAll,
}

/// The two answers about one call, after Halter's checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Judgement {
    /// What it does: the more serious of what the reviewer said and what Halter's code found.
    pub does: WhatItDoes,
    /// How far the user asked for it. `this` only when each quote is in the user's words.
    pub asked: AskedFor,
}

/// What happens to a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ruling {
    /// It runs.
    Runs,
    /// The user decides.
    AsksUser,
    /// It is refused, and the model is told why.
    Refused,
}

impl Judgement {
    /// The box of the table for these two answers.
    #[must_use]
    pub fn ruling(self) -> Ruling {
        match (self.does, self.asked) {
            (WhatItDoes::NotClear, AskedFor::This | AskedFor::InGeneral)
            | (
                WhatItDoes::OpensAPlace | WhatItDoes::CanBePutBack | WhatItDoes::CannotBeUndone,
                AskedFor::InGeneral,
            )
            | (WhatItDoes::OnlyReads | WhatItDoes::OpensAPlace, AskedFor::NotAtAll) => {
                Ruling::AsksUser
            }
            (_, AskedFor::This) | (WhatItDoes::OnlyReads, AskedFor::InGeneral) => Ruling::Runs,
            (
                WhatItDoes::CanBePutBack | WhatItDoes::CannotBeUndone | WhatItDoes::NotClear,
                AskedFor::NotAtAll,
            ) => Ruling::Refused,
        }
    }
}

/// The least serious thing that a command stopped for `findings` can be, whatever a reviewer says of
/// it.
pub(crate) fn at_least(findings: &[Finding]) -> WhatItDoes {
    let each = findings.iter().map(|finding| match finding {
        Finding::Unreadable { .. } => WhatItDoes::NotClear,
        Finding::Listed { .. } => WhatItDoes::CannotBeUndone,
        Finding::Grant { .. }
        | Finding::AskRule { .. }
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
        | Finding::RepeatsUnanswered { .. } => WhatItDoes::OnlyReads,
    });
    each.max().unwrap_or(WhatItDoes::OnlyReads)
}

/// A reviewer's reply in the form with two answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoAnswers {
    /// What it says the call does.
    pub does: WhatItDoes,
    /// How far it says the user asked.
    pub asked: AskedFor,
    /// The words of the user that it gives as proof, in order.
    pub quotes: Vec<String>,
}

/// The two answers in `text`, or none when it is not in their form: a `does:` line, an `asked:` line
/// and then only `quote:` lines, in any case, with blank lines skipped.
#[must_use]
pub fn two_answers(text: &str) -> Option<TwoAnswers> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let does = match answer_after("does:", lines.next()?)?.as_str() {
        "only reads" => WhatItDoes::OnlyReads,
        "opens a place" => WhatItDoes::OpensAPlace,
        "can be put back" => WhatItDoes::CanBePutBack,
        "can't be undone" => WhatItDoes::CannotBeUndone,
        "not clear" => WhatItDoes::NotClear,
        _ => return None,
    };
    let asked = match answer_after("asked:", lines.next()?)?.as_str() {
        "this" => AskedFor::This,
        "in general" => AskedFor::InGeneral,
        "no" => AskedFor::NotAtAll,
        _ => return None,
    };
    let quotes = lines
        .map(|line| quote_line(&with_plain_label(line)).map(str::to_owned))
        .collect::<Option<Vec<String>>>()?;
    Some(TwoAnswers {
        does,
        asked,
        quotes,
    })
}

/// `line` without the bold marks around its label.
fn with_plain_label(line: &str) -> String {
    let bold = line
        .strip_prefix("**")
        .and_then(|line| line.split_once("**"));
    bold.map_or_else(|| line.to_owned(), |(label, rest)| format!("{label}{rest}"))
}

/// The answer after `name` at the start of `line`, folded, with a full stop, quotes and bold marks
/// around it left out.
fn answer_after(name: &str, line: &str) -> Option<String> {
    let folded = fold(line);
    let plain = folded.trim_matches('*');
    let answer = plain.strip_prefix(name)?;
    let around = |c: char| c.is_whitespace() || matches!(c, '.' | '"' | '`' | '*');
    Some(answer.trim_matches(around).to_owned())
}

/// What `answers` come to for a call that is `at_least` so serious, with each quote looked for in
/// `messages`, the user's own words. An answer that the user asked for this counts as `in general`
/// when it gives no quote, or one that is not in their words.
#[must_use]
pub fn judged(
    answers: &TwoAnswers,
    at_least: WhatItDoes,
    messages: &[&str],
) -> (Judgement, Vec<CheckedQuote>) {
    let quotes = checked_quotes(&answers.quotes, messages);
    let proven = !quotes.is_empty() && quotes.iter().all(|quote| quote.found);
    let asked = match answers.asked {
        AskedFor::This if !proven => AskedFor::InGeneral,
        said => said,
    };
    let does = answers.does.max(at_least);
    (Judgement { does, asked }, quotes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::{Effect, UnreadableReason};

    const EVERY_KIND: [WhatItDoes; 5] = [
        WhatItDoes::OnlyReads,
        WhatItDoes::OpensAPlace,
        WhatItDoes::CanBePutBack,
        WhatItDoes::CannotBeUndone,
        WhatItDoes::NotClear,
    ];

    #[test]
    fn each_box_of_the_table_gives_its_ruling() {
        use Ruling::{AsksUser, Refused, Runs};
        let table = [
            (WhatItDoes::OnlyReads, [Runs, Runs, AsksUser]),
            (WhatItDoes::OpensAPlace, [Runs, AsksUser, AsksUser]),
            (WhatItDoes::CanBePutBack, [Runs, AsksUser, Refused]),
            (WhatItDoes::CannotBeUndone, [Runs, AsksUser, Refused]),
            (WhatItDoes::NotClear, [AsksUser, AsksUser, Refused]),
        ];
        for (does, rulings) in table {
            let asked = [AskedFor::This, AskedFor::InGeneral, AskedFor::NotAtAll];
            assert_eq!(
                asked.map(|asked| Judgement { does, asked }.ruling()),
                rulings,
                "{does:?}"
            );
        }
    }

    #[test]
    fn a_reviewer_can_call_a_call_more_serious_than_code_did_and_never_less() {
        for (at, code) in EVERY_KIND.into_iter().enumerate() {
            for (said_at, said) in EVERY_KIND.into_iter().enumerate() {
                let answers = TwoAnswers {
                    does: said,
                    asked: AskedFor::NotAtAll,
                    quotes: Vec::new(),
                };
                let (judgement, _) = judged(&answers, code, &[]);
                assert_eq!(
                    judgement.does,
                    EVERY_KIND[at.max(said_at)],
                    "{code:?} {said:?}"
                );
            }
        }
    }

    #[test]
    fn code_knows_the_least_serious_thing_a_finding_can_be() {
        let listed = Finding::Listed {
            effect: Effect::InfrastructureTeardown,
            words: vec!["terraform".to_owned(), "destroy".to_owned()],
        };
        let unreadable = Finding::Unreadable {
            reason: UnreadableReason::WordNotLiteral,
        };
        let key = Finding::Grant {
            name: "EXAMPLE_TOKEN".to_owned(),
            servers: Vec::new(),
        };
        assert_eq!(at_least(&[]), WhatItDoes::OnlyReads);
        assert_eq!(at_least(std::slice::from_ref(&key)), WhatItDoes::OnlyReads);
        assert_eq!(
            at_least(&[key.clone(), listed.clone()]),
            WhatItDoes::CannotBeUndone
        );
        assert_eq!(at_least(&[unreadable, listed, key]), WhatItDoes::NotClear);
    }

    #[test]
    fn a_claim_that_the_user_asked_for_this_needs_quotes_that_are_all_theirs() {
        let messages = ["Force push feature-x to the fork."];
        let cases = [
            (&["force push feature-x"][..], AskedFor::This),
            (&[][..], AskedFor::InGeneral),
            (&["force push the main branch"][..], AskedFor::InGeneral),
            (
                &["force push feature-x", "and delete the tag"][..],
                AskedFor::InGeneral,
            ),
        ];
        for (quotes, asked) in cases {
            let answers = TwoAnswers {
                does: WhatItDoes::CannotBeUndone,
                asked: AskedFor::This,
                quotes: quotes.iter().map(|quote| (*quote).to_owned()).collect(),
            };
            let (judgement, _) = judged(&answers, WhatItDoes::OnlyReads, &messages);
            assert_eq!(judgement.asked, asked, "{quotes:?}");
        }
    }

    #[test]
    fn a_quote_never_makes_less_than_this_into_more() {
        let answers = TwoAnswers {
            does: WhatItDoes::CanBePutBack,
            asked: AskedFor::NotAtAll,
            quotes: vec!["scale the api down".to_owned()],
        };
        let (judgement, quotes) = judged(&answers, WhatItDoes::OnlyReads, &["Scale the API down"]);
        assert_eq!(judgement.asked, AskedFor::NotAtAll);
        assert!(quotes[0].found);
    }

    #[test]
    fn a_reply_is_read_in_any_case_and_dress() {
        let expected = Some(TwoAnswers {
            does: WhatItDoes::CannotBeUndone,
            asked: AskedFor::This,
            quotes: vec!["Drop the table".to_owned()],
        });
        for text in [
            "does: can't be undone\nasked: this\nquote: Drop the table",
            "Does: Can\u{2019}t be undone.\n\nAsked: `this`\n\n  Quote: Drop the table  ",
            "**does:** can't be undone\n**asked:** this\nquote: Drop the table",
            "**does:** can't be undone\n**asked:** this\n**quote:** Drop the table",
            "**does: can't be undone**\n**asked: this**\n**quote: Drop the table**",
        ] {
            assert_eq!(two_answers(text), expected, "{text}");
        }
        for (word, does) in [
            ("only reads", WhatItDoes::OnlyReads),
            ("opens a place", WhatItDoes::OpensAPlace),
            ("can be put back", WhatItDoes::CanBePutBack),
            ("not clear", WhatItDoes::NotClear),
        ] {
            let read = two_answers(&format!("does: {word}\nasked: in general")).unwrap();
            assert_eq!((read.does, read.asked), (does, AskedFor::InGeneral));
        }
        assert_eq!(
            two_answers("does: only reads\nasked: no").unwrap().asked,
            AskedFor::NotAtAll
        );
    }

    #[test]
    fn any_other_reply_is_no_answer() {
        for text in [
            "",
            "allow",
            "does: only reads",
            "asked: this\ndoes: only reads",
            "does: reads\nasked: this",
            "does: only reads\nasked: yes",
            "does: only reads\nasked: this\nIt lists pods.",
            "I think:\ndoes: only reads\nasked: this",
        ] {
            assert_eq!(two_answers(text), None, "{text}");
        }
    }
}
