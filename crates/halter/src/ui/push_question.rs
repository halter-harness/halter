//! The question about pushing a branch to GitHub.

use halter_core::approval::Finding;
use halter_core::push::push_facts::{Erased, PushFacts};
use halter_core::unseen_characters::with_unseen_written_out;

use crate::ui::gate_question::{Asking, GateQuestion};

/// The first line, which says what Halter would do.
const PUSHES: &str = "Halter wants to push to GitHub:";

/// The first line of a push that takes commits off a branch.
const ERASES: &str = "Halter wants to push to GitHub and erase commits there:";

/// What a yes covers when Halter asks about each such push.
const THIS_ONE: &str = "A yes is for this push alone. A rewind does not take it back.";

/// The question about the call `call_id`, or none when it is not about a push.
pub(crate) fn push_question(call_id: &str, findings: &[Finding]) -> Option<GateQuestion> {
    let [Finding::Pushes(facts)] = findings else {
        return None;
    };
    let PushFacts {
        repository, branch, ..
    } = &**facts;
    let first_line = if facts.erases.is_some() {
        ERASES
    } else {
        PUSHES
    };
    let reach = if facts.asks_each_time() {
        THIS_ONE.to_owned()
    } else {
        format!(
            "A yes also covers later pushes to {repository} in this session. Halter still asks about \
             the main branch, a forced push, a CI file or a possible key. A rewind does not take a \
             push back."
        )
    };
    Some(GateQuestion {
        call_id: call_id.to_owned(),
        asking: Asking::Push,
        first_line: first_line.to_owned(),
        short: line(&format!("{branch} to {repository}")),
        command: what_it_sends(facts),
        hanging: 2,
        finding: what_to_look_at(facts).join(" "),
        reach: line(&reach),
        script_files: Vec::new(),
        files: Vec::new(),
        opens: None,
        command_top: 0,
        shown_at: None,
        seen_all: false,
        scrolls: false,
    })
}

/// `text` on one line, with every character that does not show written out.
fn line(text: &str) -> String {
    with_unseen_written_out(text).replace('\n', "\\n")
}

fn counted(count: u32, one: &str) -> String {
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} {one}{ending}")
}

/// The branch and its commits, then each list that needs a look, one entry to a row.
fn what_it_sends(facts: &PushFacts) -> String {
    let new = if facts.is_new_branch {
        ", a new branch"
    } else {
        ""
    };
    let mut rows = vec![line(&format!(
        "{} to {}{new}",
        facts.branch, facts.repository
    ))];
    let mut list = |heading: String, entries: Vec<String>| {
        if !entries.is_empty() {
            rows.push(heading);
            rows.extend(entries.iter().map(|entry| format!("  {}", line(entry))));
        }
    };
    let titles = with_the_rest(&facts.titles, facts.commits);
    list(counted(facts.commits, "commit"), titles);
    if let Some(Erased {
        commits, titles, ..
    }) = &facts.erases
    {
        let mut erased = with_the_rest(titles, *commits);
        if erased.is_empty() {
            erased.push("with no titles from GitHub".to_owned());
        }
        list(format!("erases {}", number_erased(*commits)), erased);
    }
    let left_out = facts.left_out;
    let ci_files = with_more(facts.ci_files.clone(), left_out.ci_files);
    list("changes CI files".to_owned(), ci_files);
    let keys = facts.may_hold_keys.iter();
    let keys = keys.map(|key| format!("{}: {}", key.place, key.what));
    let keys = with_more(keys.collect(), left_out.may_hold_keys);
    list("may hold a key or a password".to_owned(), keys);
    let too_large = with_more(facts.not_searched.clone(), left_out.not_searched);
    list("too large to search for keys".to_owned(), too_large);
    rows.join("\n")
}

/// How many `commits` are erased, where 0 stands for a number that GitHub can't tell.
fn number_erased(commits: u32) -> String {
    match commits {
        0 => "all commits there".to_owned(),
        commits => counted(commits, "commit"),
    }
}

/// The `titles`, with a last row for the commits out of `count` that have none here.
fn with_the_rest(titles: &[String], count: u32) -> Vec<String> {
    let shown = u32::try_from(titles.len()).unwrap_or(u32::MAX);
    if titles.is_empty() {
        return Vec::new();
    }
    with_more(titles.to_vec(), count.saturating_sub(shown))
}

/// The `rows`, with a last one for `more` that are not among them.
fn with_more(mut rows: Vec<String>, more: u32) -> Vec<String> {
    if more > 0 {
        rows.push(format!("and {more} more"));
    }
    rows
}

/// What a person should think of before the yes, the worst first.
fn what_to_look_at(facts: &PushFacts) -> Vec<String> {
    let mut sentences = Vec::new();
    if let Some(erased) = &facts.erases {
        if erased.commits == 0 {
            sentences
                .push("The two branches share no commit, so it erases all of the old one.".into());
        }
        if !erased.others.is_empty() {
            let others = line(&with_a_limit(&erased.others));
            sentences.push(format!("It erases commits by {others}."));
        }
        if erased.without_author > 0 {
            let commits = counted(erased.without_author, "erased commit");
            sentences.push(format!("Halter could not read who wrote {commits}."));
        }
    }
    if !facts.may_hold_keys.is_empty() {
        sentences
            .push("A key that was pushed once is known to others, even if you delete it.".into());
    }
    if !facts.not_searched.is_empty() {
        sentences.push("Halter could not search every file for keys.".to_owned());
    }
    if !facts.ci_files.is_empty() {
        sentences.push("CI files run with your repository's secrets.".to_owned());
    }
    if facts.is_main_branch {
        let branch = line(&facts.branch);
        sentences.push(format!("{branch} is the project's main branch."));
    }
    if facts.lfs_pointers > 0 {
        let files = counted(facts.lfs_pointers, "Git LFS file");
        sentences.push(format!("The contents of {files} are not sent."));
    }
    if sentences.is_empty() {
        sentences.push("Halter found no key and no changed CI file in it.".to_owned());
    }
    sentences
}

/// The first three of `names`, with how many more there are.
fn with_a_limit(names: &[String]) -> String {
    let shown = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(3) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use halter_core::push::look::{KeyPlace, LeftOut};

    use super::*;

    /// A push of a branch that is new and holds nothing to look at.
    pub(crate) fn plain_push() -> PushFacts {
        PushFacts {
            repository: "acme/shop".to_owned(),
            branch: "fix-dates".to_owned(),
            commit: "2".repeat(40),
            commits: 2,
            titles: vec![
                "Parse dates with a zone".to_owned(),
                "Add a failing test".to_owned(),
            ],
            is_new_branch: true,
            is_main_branch: false,
            is_other_repository: false,
            ci_files: Vec::new(),
            may_hold_keys: Vec::new(),
            not_searched: Vec::new(),
            lfs_pointers: 0,
            left_out: LeftOut::default(),
            erases: None,
        }
    }

    /// A push with everything that a person has to look at.
    pub(crate) fn risky_push() -> PushFacts {
        PushFacts {
            is_new_branch: false,
            is_main_branch: true,
            is_other_repository: false,
            branch: "main".to_owned(),
            ci_files: vec![".github/workflows/test.yml".to_owned()],
            may_hold_keys: vec![KeyPlace {
                place: "src/config.txt".to_owned(),
                what: "a GitHub token".to_owned(),
            }],
            not_searched: vec!["data/orders.bin".to_owned()],
            lfs_pointers: 1,
            left_out: LeftOut {
                ci_files: 2,
                may_hold_keys: 3,
                not_searched: 4,
            },
            erases: Some(Erased {
                commits: 3,
                titles: vec!["Add the \u{202e}cart".to_owned()],
                others: ["ana", "ben", "cleo", "dan"].map(str::to_owned).to_vec(),
                without_author: 1,
            }),
            ..plain_push()
        }
    }

    fn asked(facts: PushFacts) -> GateQuestion {
        push_question("call_1", &[Finding::Pushes(Box::new(facts))]).unwrap()
    }

    #[test]
    fn a_plain_push_says_that_a_yes_covers_later_ones() {
        let question = asked(plain_push());
        assert_eq!(
            question.command,
            "fix-dates to acme/shop, a new branch\n2 commits\n  Parse dates with a zone\n  \
             Add a failing test"
        );
        assert_eq!(
            question.finding,
            "Halter found no key and no changed CI file in it."
        );
        assert!(question.reach.contains("later pushes to acme/shop"));
        assert_eq!(push_question("call_1", &[Finding::ToolAsks]), None);
    }

    #[test]
    fn a_risky_push_lists_each_thing_to_look_at_and_covers_nothing_else() {
        let question = asked(risky_push());
        assert_eq!(question.first_line, ERASES);
        assert_eq!(
            question.command,
            "main to acme/shop\n2 commits\n  Parse dates with a zone\n  Add a failing test\n\
             erases 3 commits\n  Add the \\u{202e}cart\n  and 2 more\n\
             changes CI files\n  .github/workflows/test.yml\n  and 2 more\n\
             may hold a key or a password\n  src/config.txt: a GitHub token\n  and 3 more\n\
             too large to search for keys\n  data/orders.bin\n  and 4 more"
        );
        for said in [
            "commits by ana, ben, cleo and 1 more.",
            "could not read who wrote 1 erased commit.",
            "A key that was pushed once",
            "run with your repository's secrets",
            "could not search every file",
            "main is the project's main branch.",
            "The contents of 1 Git LFS file are",
        ] {
            assert!(question.finding.contains(said), "{}", question.finding);
        }
        assert_eq!(question.reach, THIS_ONE);
    }

    #[test]
    fn erased_commits_are_named_even_when_github_gives_no_titles() {
        let erases = |commits: u32| PushFacts {
            erases: Some(Erased {
                commits,
                titles: Vec::new(),
                others: Vec::new(),
                without_author: commits,
            }),
            ..plain_push()
        };
        let all = asked(erases(0));
        assert!(all.command.contains("\nerases all commits there\n"));
        assert!(all.finding.contains("share no commit"), "{}", all.finding);
        assert!(!all.finding.contains("who wrote"), "{}", all.finding);
        let many = asked(erases(300));
        assert!(many.command.contains("\nerases 300 commits\n"));
    }
}
