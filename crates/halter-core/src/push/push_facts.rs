//! What the user is told of a push, and when an earlier yes covers it.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::active_path::active_path;
use crate::approval::{DecidedBy, Decision, Finding, Question};
use crate::checkpoint_store::object_reader::is_object_id;
use crate::earlier_no::push_was_just_refused;
use crate::event::{Entry, Line};
use crate::grant::Mask;
use crate::push::look::{KeyPlace, LeftOut, PushLook};
use crate::push::push_server::{OnlyThere, PushServer, ServerCommit, ServerView};

/// The most commits that an answer about erased ones is worked out from.
const MOST_COMPARED: usize = 10;

/// The most branches whose last seen commit the server is asked about.
const MOST_ASKED_ABOUT: usize = 5;

/// How many titles of erased commits are shown.
const TITLES_SHOWN: usize = 5;

/// The names that a project's main branch usually has, beside the one that the server shows first.
const MAIN_BRANCHES: [&str; 2] = ["main", "master"];

/// What Halter found out about a push before anything is sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PushFacts {
    /// The repository on GitHub, such as `acme/shop`.
    pub repository: String,
    /// The branch, which has the same name in the project and on GitHub.
    pub branch: String,
    /// The commit that the branch would be at.
    pub commit: String,
    /// How many commits GitHub does not have yet.
    pub commits: u32,
    /// The first lines of the newest of them.
    pub titles: Vec<String>,
    /// Whether GitHub has no such branch yet.
    pub is_new_branch: bool,
    /// Whether it is the project's main branch.
    pub is_main_branch: bool,
    /// Whether it goes to another repository than the project's `origin`.
    // Left out of the line when false, as it is for nearly every push.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_other_repository: bool,
    /// The files that a CI server goes by and that the push changes.
    pub ci_files: Vec<String>,
    /// Where something looks like a password or a key.
    pub may_hold_keys: Vec<KeyPlace>,
    /// The files that are too large to search for keys.
    pub not_searched: Vec<String>,
    /// How many files are kept by Git LFS, which the push does not send.
    pub lfs_pointers: u32,
    /// How many places the lists above leave out.
    pub left_out: LeftOut,
    /// What a forced push takes off the branch, or none when it only adds to it.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Erased")]
    pub erases: Option<Erased>,
}

/// The commits that a forced push takes off a branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Erased {
    /// How many there are, or 0 when GitHub could not say since the branches share no commit.
    pub commits: u32,
    /// The first lines of some of them.
    pub titles: Vec<String>,
    /// Those who wrote them, beside the user.
    pub others: Vec<String>,
    /// How many of them GitHub gave no author for.
    pub without_author: u32,
}

impl PushFacts {
    /// What is known of the push of `branch` that `look` looked at, to a repository as `view` shows
    /// it, which `erases` commits there.
    pub(crate) fn new(
        view: &ServerView,
        branch: &str,
        look: PushLook,
        erases: Option<Erased>,
    ) -> PushFacts {
        PushFacts {
            repository: view.repository.clone(),
            branch: branch.to_owned(),
            commit: look.commit,
            commits: look.commits,
            titles: look.titles,
            is_new_branch: !view.branches.contains_key(branch),
            is_main_branch: branch == view.default_branch || MAIN_BRANCHES.contains(&branch),
            is_other_repository: false,
            ci_files: look.ci_files,
            may_hold_keys: look.may_hold_keys,
            not_searched: look.not_searched,
            lfs_pointers: look.lfs_pointers,
            left_out: look.left_out,
            erases,
        }
    }

    /// The same facts without any value of a granted credential, for a question and the record.
    pub(crate) fn masked(mut self, mask: &Mask) -> PushFacts {
        let keys = self.may_hold_keys.iter_mut().map(|key| &mut key.place);
        let lists = [&mut self.titles, &mut self.ci_files, &mut self.not_searched];
        let texts = [&mut self.repository, &mut self.branch].into_iter();
        let texts = texts.chain(keys).chain(lists.into_iter().flatten());
        let erased = self.erases.iter_mut();
        let of_the_erased =
            erased.flat_map(|erased| erased.titles.iter_mut().chain(&mut erased.others));
        for text in texts.chain(of_the_erased) {
            *text = mask.text(text);
        }
        self
    }

    /// Whether the user is asked about this push even when they said yes to an earlier one.
    pub fn asks_each_time(&self) -> bool {
        self.is_main_branch
            || self.erases.is_some()
            || !self.ci_files.is_empty()
            || !self.may_hold_keys.is_empty()
            || !self.not_searched.is_empty()
    }

    /// Whether no reviewer may answer for the user: it goes to the main branch or to another
    /// repository, changes what a CI server runs, may hold a key, or takes off commits that may be
    /// someone else's.
    pub(crate) fn only_the_user_answers(&self) -> bool {
        let may_be_of_others = |erased: &Erased| {
            erased.commits == 0 || erased.without_author > 0 || !erased.others.is_empty()
        };
        self.is_main_branch
            || self.is_other_repository
            || !self.ci_files.is_empty()
            || !self.may_hold_keys.is_empty()
            || !self.not_searched.is_empty()
            || self.erases.as_ref().is_some_and(may_be_of_others)
    }

    /// Whether both are about the same branch of the same repository.
    pub(crate) fn is_the_same_place(&self, other: &PushFacts) -> bool {
        (&self.repository, &self.branch) == (&other.repository, &other.branch)
    }
}

/// The commits that the branch at `old` loses when it moves to a commit that has all of `built_on` below
/// it, and none of the server's others. None when it loses nothing.
///
/// It counts what the server lists. A list that the server cut short, or a project that builds on very
/// many of its commits, can only make the push look forced when it is not.
pub(crate) async fn erased_by(
    server: &dyn PushServer,
    repository: &str,
    old: &str,
    built_on: &[String],
) -> Result<Option<Erased>, String> {
    if built_on.iter().any(|commit| commit == old) {
        return Ok(None);
    }
    let mut left: Option<OnlyThere> = None;
    for here in built_on.iter().take(MOST_COMPARED) {
        let Some(only_there) = server.only_there(repository, old, here).await? else {
            continue;
        };
        left = Some(match left {
            Some(left) => in_both(left, &only_there),
            None => only_there,
        });
        if left.as_ref().is_some_and(|left| left.count == 0) {
            return Ok(None);
        }
    }
    let Some(left) = left else {
        return Ok(Some(Erased {
            commits: 0,
            titles: Vec::new(),
            others: Vec::new(),
            without_author: 0,
        }));
    };
    let mut others: Vec<String> = Vec::new();
    for commit in left.commits.iter().filter(|commit| !commit.is_by_the_user) {
        if !others.contains(&commit.author) {
            others.push(commit.author.clone());
        }
    }
    // The newest say best what is lost.
    let titles = left.commits.iter().rev().take(TITLES_SHOWN);
    Ok(Some(Erased {
        commits: left.count,
        titles: titles.map(|commit| commit.title.clone()).collect(),
        others,
        without_author: left.count.saturating_sub(count(&left.commits)),
    }))
}

/// The commits that are in both `one` and `other`. Its count is too high when either is no full list.
fn in_both(one: OnlyThere, other: &OnlyThere) -> OnlyThere {
    let is_full = |list: &OnlyThere| list.commits.len() == list.count as usize;
    let can_count = is_full(&one) && is_full(other);
    let most = one.count.min(other.count);
    let mut commits = one.commits;
    commits.retain(|commit| other.commits.iter().any(|there| there.id == commit.id));
    OnlyThere {
        count: if can_count { count(&commits) } else { most },
        commits,
    }
}

fn count(commits: &[ServerCommit]) -> u32 {
    u32::try_from(commits.len()).unwrap_or(u32::MAX)
}

/// Those of the commits that git last saw on the branches of a remote which the server still has,
/// below the branch of the same name in `view`. A clone that is behind knows no commit that a branch
/// is at now, and these tell what is new in it.
///
/// It asks about the `pushed` branch and the main one first, and about a few of the others.
pub(crate) async fn still_there(
    server: &dyn PushServer,
    view: &ServerView,
    last_seen: &BTreeMap<String, String>,
    pushed: &str,
) -> Result<Vec<String>, String> {
    let is_first = |branch: &str| branch == pushed || branch == view.default_branch;
    let (first, others): (Vec<_>, Vec<_>) =
        last_seen.iter().partition(|(branch, _)| is_first(branch));
    let moved = first
        .into_iter()
        .chain(others)
        .filter_map(|(branch, seen)| {
            let now = view.branches.get(branch)?;
            let is_a_tip = view.branches.values().any(|commit| commit == seen);
            (!is_a_tip && is_object_id(seen)).then_some((seen, now))
        });
    let mut there = Vec::new();
    for (seen, now) in moved.take(MOST_ASKED_ABOUT) {
        let gone = server.only_there(&view.repository, seen, now).await?;
        if gone.is_some_and(|gone| gone.count == 0) {
            there.push(seen.clone());
        }
    }
    Ok(there)
}

/// Whether the user must say yes to a push with these `facts` in the session of `lines`. One yes to
/// a push holds for every later one to the same repository, unless it [`PushFacts::asks_each_time`]
/// or the user has just said no to one of that branch.
pub(crate) fn needs_a_yes(lines: &[Line], facts: &PushFacts) -> bool {
    facts.asks_each_time()
        || push_was_just_refused(lines, facts)
        || !was_allowed(lines, &facts.repository)
}

/// Whether the user said yes to a push to `repository` that also covers later ones, on the branch of the conversation that the
/// session is on.
fn was_allowed(lines: &[Line], repository: &str) -> bool {
    // The question a decision answers is the last one asked.
    let mut asked_about: Option<(&str, &str)> = None;
    let mut allowed_on_resume: Option<&str> = None;
    for line in active_path(lines) {
        match &line.entry {
            Entry::ApprovalRequested {
                call_id, question, ..
            } => {
                let covers_more = push_in(question).filter(|facts| !facts.asks_each_time());
                asked_about = covers_more.map(|facts| (call_id.as_str(), &*facts.repository));
            }
            Entry::ApprovalDecided {
                call_id,
                decision: Decision::Allowed,
                decided_by: DecidedBy::Person | DecidedBy::Editor,
                ..
            } if asked_about == Some((call_id, repository)) => return true,
            // This yes was to the push as it was shown. Whether that is the one to make now is looked at
            // again, so it holds for others only once its own push was made.
            Entry::ApprovalDecided {
                call_id,
                decision: Decision::Allowed,
                decided_by: DecidedBy::ResumeFlag,
                ..
            } if asked_about == Some((call_id, repository)) => allowed_on_resume = Some(call_id),
            Entry::ToolCallStarted { call_id, .. } if allowed_on_resume == Some(call_id) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// The push that `question` is about, if it is about one.
pub(crate) fn push_in(question: &Question) -> Option<&PushFacts> {
    let Question::ToolCall { findings, .. } = question else {
        return None;
    };
    findings.iter().find_map(|finding| match finding {
        Finding::Pushes(facts) => Some(&**facts),
        _ => None,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;
    use crate::grant::mask_for;
    use crate::push::push_server::{Asking, PushOrder, Pushed};

    /// A push of the branch `fix` to `acme/shop` with nothing to look at.
    pub(crate) fn made_up_push() -> PushFacts {
        PushFacts {
            repository: "acme/shop".to_owned(),
            branch: "fix".to_owned(),
            commit: "2".repeat(40),
            commits: 1,
            titles: vec!["Fix the total".to_owned()],
            is_new_branch: false,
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

    fn line(seq: u64, entry: serde_json::Value) -> Line {
        let mut entry = entry;
        entry["seq"] = json!(seq);
        if let Some(parent) = seq.checked_sub(1) {
            entry["parent"] = json!(parent);
        }
        entry["ts"] = json!("2027-01-10T09:00:00.000Z");
        serde_json::from_value(entry).unwrap()
    }

    /// A question about `facts` and the answer that `decided_by` gave.
    pub(crate) fn answered(facts: &PushFacts, decision: &str, decided_by: &str) -> Vec<Line> {
        let finding = Finding::Pushes(Box::new(facts.clone()));
        vec![
            line(
                0,
                json!({
                    "type": "approval_requested",
                    "call_id": "call_1",
                    "input_sha256": "a".repeat(64),
                    "question": {"kind": "tool_call", "name": "push", "findings": [finding]}
                }),
            ),
            line(
                1,
                json!({
                    "type": "approval_decided",
                    "call_id": "call_1",
                    "decision": decision,
                    "decided_by": decided_by,
                    "waited_ms": 1
                }),
            ),
        ]
    }

    #[test]
    fn a_yes_holds_for_the_same_repository_alone() {
        let facts = made_up_push();
        let other_branch = PushFacts {
            branch: "cart".to_owned(),
            ..made_up_push()
        };
        let elsewhere = PushFacts {
            repository: "acme/site".to_owned(),
            ..made_up_push()
        };
        let yes = answered(&facts, "allowed", "person");
        assert!(needs_a_yes(&[], &facts));
        assert!(!needs_a_yes(&yes, &other_branch));
        let at_a_resume = answered(&facts, "allowed", "resume_flag");
        assert!(needs_a_yes(&at_a_resume, &other_branch));
        let mut made = at_a_resume;
        made.push(line(
            2,
            json!({
                "type": "tool_call_started", "call_id": "call_1", "name": "push",
                "input": {"branch": "fix"}
            }),
        ));
        assert!(!needs_a_yes(&made, &other_branch));
        assert!(needs_a_yes(&made, &elsewhere));
        assert!(needs_a_yes(&yes, &elsewhere));
        for (decision, by) in [("refused", "person"), ("allowed", "allow_setting")] {
            assert!(needs_a_yes(&answered(&facts, decision, by), &facts), "{by}");
        }
    }

    #[test]
    fn a_rewind_past_the_yes_takes_it_back() {
        let facts = made_up_push();
        let mut lines = answered(&facts, "allowed", "person");
        let mut after = line(
            2,
            json!({"type": "user_message", "text": "go on", "prompt": 1}),
        );
        lines.push(after.clone());
        assert!(!needs_a_yes(&lines, &facts));
        after.parent = Some(0);
        lines[2] = after;
        assert!(needs_a_yes(&lines, &facts));
    }

    #[test]
    fn what_can_do_harm_is_asked_about_after_a_yes_too() {
        let yes = answered(&made_up_push(), "allowed", "person");
        let named = || vec!["a".to_owned()];
        let main = PushFacts {
            is_main_branch: true,
            ..made_up_push()
        };
        let ci = PushFacts {
            ci_files: named(),
            ..made_up_push()
        };
        let too_large = PushFacts {
            not_searched: named(),
            ..made_up_push()
        };
        let key = PushFacts {
            may_hold_keys: vec![KeyPlace {
                place: "a".to_owned(),
                what: "a token".to_owned(),
            }],
            ..made_up_push()
        };
        let erases = PushFacts {
            erases: Some(Erased {
                commits: 0,
                titles: Vec::new(),
                others: Vec::new(),
                without_author: 0,
            }),
            ..made_up_push()
        };
        for facts in [main, ci, too_large, key, erases] {
            assert!(needs_a_yes(&yes, &facts), "{facts:?}");
            // And a yes to it was said to be for it alone.
            let yes_to_it = answered(&facts, "allowed", "person");
            assert!(needs_a_yes(&yes_to_it, &made_up_push()), "{facts:?}");
        }
    }

    #[test]
    fn only_the_user_answers_about_a_push_that_can_reach_others() {
        assert!(!made_up_push().only_the_user_answers());
        let erasing = |commits, others: &[&str], without_author| PushFacts {
            erases: Some(Erased {
                commits,
                titles: Vec::new(),
                others: others.iter().map(|name| (*name).to_owned()).collect(),
                without_author,
            }),
            ..made_up_push()
        };
        assert!(!erasing(2, &[], 0).only_the_user_answers());
        let elsewhere = PushFacts {
            is_other_repository: true,
            ..made_up_push()
        };
        let main = PushFacts {
            is_main_branch: true,
            ..made_up_push()
        };
        let ci = PushFacts {
            ci_files: vec!["ci.yml".to_owned()],
            ..made_up_push()
        };
        let too_large = PushFacts {
            not_searched: vec!["film.mov".to_owned()],
            ..made_up_push()
        };
        let key = PushFacts {
            may_hold_keys: vec![KeyPlace {
                place: "a".to_owned(),
                what: "a token".to_owned(),
            }],
            ..made_up_push()
        };
        let erasing = [
            erasing(0, &[], 0),
            erasing(2, &["ana"], 0),
            erasing(2, &[], 1),
        ];
        for facts in [elsewhere, main, ci, too_large, key]
            .into_iter()
            .chain(erasing)
        {
            assert!(facts.only_the_user_answers(), "{facts:?}");
        }
    }

    #[test]
    fn a_branch_that_was_refused_is_asked_about_again_after_a_yes_to_another() {
        let other = PushFacts {
            branch: "cart".to_owned(),
            ..made_up_push()
        };
        let mut lines = answered(&made_up_push(), "refused", "person");
        lines.extend(answered(&other, "allowed", "person"));
        for (line, seq) in lines.iter_mut().zip(0..) {
            line.seq = seq;
            line.parent = seq.checked_sub(1);
        }
        assert!(needs_a_yes(&lines, &made_up_push()));
        assert!(!needs_a_yes(&lines, &other));
        let wrote = json!({"type": "user_message", "text": "push all", "prompt": 1});
        lines.push(line(4, wrote));
        assert!(!needs_a_yes(&lines, &made_up_push()));
    }

    #[test]
    fn a_granted_value_is_in_no_text_of_the_facts() {
        let value = "made-up-value-123";
        let named = || vec![format!("a {value}")];
        let facts = PushFacts {
            branch: value.to_owned(),
            titles: named(),
            ci_files: named(),
            not_searched: named(),
            may_hold_keys: vec![KeyPlace {
                place: value.to_owned(),
                what: "a token".to_owned(),
            }],
            erases: Some(Erased {
                commits: 1,
                titles: named(),
                others: named(),
                without_author: 0,
            }),
            ..made_up_push()
        };
        let granted = ["SHOP_KEY".to_owned()];
        let mask = mask_for(&granted, &[("SHOP_KEY".into(), value.into())]);
        let masked = serde_json::to_string(&facts.masked(&mask)).unwrap();
        assert!(!masked.contains(value), "{masked}");
        assert!(masked.contains("acme/shop"), "{masked}");
    }

    #[tokio::test]
    async fn a_commit_last_seen_on_a_branch_counts_only_when_the_server_still_has_it() {
        let [behind, erased, tip] = ["b", "e", "c"].map(|letter| letter.repeat(40));
        let is_at = |at: &[(&str, &str)]| -> BTreeMap<String, String> {
            let at = at.iter();
            at.map(|(branch, id)| ((*branch).to_owned(), (*id).to_owned()))
                .collect()
        };
        let view = ServerView {
            repository: "acme/shop".to_owned(),
            default_branch: "main".to_owned(),
            branches: is_at(&[("main", &tip), ("fix", &tip), ("same", &tip)]),
        };
        let last_seen = [
            ("main", &*behind),
            ("fix", &*erased),
            ("same", &*tip),
            ("gone", &*behind),
        ];
        // How many commits each has that its branch has not.
        let server = Lacking([(behind.clone(), 0), (erased.clone(), 2)].into());
        let there = still_there(&server, &view, &is_at(&last_seen), "fix").await;
        assert_eq!(there, Ok(vec![behind]));
    }

    #[tokio::test]
    async fn the_pushed_branch_and_the_main_one_are_looked_at_before_all_others() {
        let tip = "f".repeat(40);
        let mut names: Vec<String> = (0..MOST_ASKED_ABOUT).map(|n| format!("a{n}")).collect();
        names.extend(["fix".to_owned(), "main".to_owned()]);
        let seen = |at: usize| format!("{at:040x}");
        let last_seen: BTreeMap<_, _> = names.iter().cloned().zip((1..).map(seen)).collect();
        let view = ServerView {
            repository: "acme/shop".to_owned(),
            default_branch: "main".to_owned(),
            branches: names
                .iter()
                .map(|name| (name.clone(), tip.clone()))
                .collect(),
        };
        let server = Lacking(last_seen.values().map(|id| (id.clone(), 0)).collect());
        let there = still_there(&server, &view, &last_seen, "fix")
            .await
            .unwrap();
        assert_eq!(there.len(), MOST_ASKED_ABOUT);
        assert_eq!(
            there[..2],
            [&last_seen["fix"], &last_seen["main"]].map(Clone::clone)
        );
    }

    /// A server that lacks so many of the commits below each of these.
    #[derive(Debug)]
    struct Lacking(BTreeMap<String, u32>);

    impl PushServer for Lacking {
        fn view<'a>(&'a self, _repository: &'a str) -> Asking<'a, Result<ServerView, String>> {
            unreachable!("only commits are compared")
        }

        fn only_there<'a>(
            &'a self,
            _repository: &'a str,
            there: &'a str,
            _here: &'a str,
        ) -> Asking<'a, Result<Option<OnlyThere>, String>> {
            let lacking = commits(self.0[there], &[]);
            Box::pin(async { Ok(Some(lacking)) })
        }

        fn push(&self, _order: PushOrder) -> Asking<'_, Pushed> {
            unreachable!("only commits are compared")
        }
    }

    /// A server that has the commits that a test gives for each commit they are compared with.
    #[derive(Debug)]
    struct Compared(Vec<(&'static str, Option<OnlyThere>)>);

    impl PushServer for Compared {
        fn view<'a>(&'a self, _repository: &'a str) -> Asking<'a, Result<ServerView, String>> {
            unreachable!("only commits are compared")
        }

        fn only_there<'a>(
            &'a self,
            _repository: &'a str,
            _there: &'a str,
            here: &'a str,
        ) -> Asking<'a, Result<Option<OnlyThere>, String>> {
            let found = self.0.iter().find(|(commit, _)| *commit == here);
            let found = found.map(|(_, only_there)| only_there.clone());
            Box::pin(async { found.ok_or_else(|| "It is not known.".to_owned()) })
        }

        fn push(&self, _order: PushOrder) -> Asking<'_, Pushed> {
            unreachable!("only commits are compared")
        }
    }

    /// The commits `ids`, by an author named after each, out of `count`.
    fn commits(count: u32, ids: &[&str]) -> OnlyThere {
        let commit = |id: &&str| ServerCommit {
            id: (*id).to_owned(),
            author: format!("by-{id}"),
            is_by_the_user: *id == "mine",
            title: format!("Add {id}"),
        };
        OnlyThere {
            count,
            commits: ids.iter().map(commit).collect(),
        }
    }

    async fn erased(compared: Vec<(&'static str, Option<OnlyThere>)>) -> Option<(u32, String)> {
        let built_on: Vec<String> = compared.iter().map(|(id, _)| (*id).to_owned()).collect();
        let found = erased_by(&Compared(compared), "acme/shop", "old", &built_on).await;
        let erased = found.unwrap()?;
        let said = format!(
            "{} by {}",
            erased.titles.join(", "),
            erased.others.join(", ")
        );
        assert!(erased.without_author <= erased.commits);
        Some((erased.commits, said))
    }

    #[tokio::test]
    async fn only_what_every_commit_it_builds_on_lacks_is_erased() {
        let nothing = erased(vec![("a", Some(commits(0, &[])))]).await;
        assert_eq!(nothing, None);
        let onto_old = erased(vec![("old", None)]).await;
        assert_eq!(onto_old, None);
        // A merge of two branches of the server brings everything back.
        let merged = vec![
            ("a", Some(commits(1, &["x"]))),
            ("b", Some(commits(1, &["y"]))),
        ];
        assert_eq!(erased(merged).await, None);
        let one_is_lost = vec![
            ("a", Some(commits(2, &["x", "mine"]))),
            ("b", Some(commits(1, &["mine"]))),
        ];
        assert_eq!(
            erased(one_is_lost).await,
            Some((1, "Add mine by ".to_owned()))
        );
        let both = vec![("a", Some(commits(2, &["x", "y"])))];
        let said = "Add y, Add x by by-x, by-y".to_owned();
        assert_eq!(erased(both).await, Some((2, said)));
    }

    #[tokio::test]
    async fn a_list_that_was_cut_short_still_counts_as_erased() {
        let cut_short = vec![
            ("a", Some(commits(300, &["x"]))),
            ("b", Some(commits(200, &["y"]))),
        ];
        assert_eq!(erased(cut_short).await, Some((200, " by ".to_owned())));
        let one_is_whole = vec![
            ("a", Some(commits(1, &["x"]))),
            ("b", Some(commits(200, &["y"]))),
        ];
        assert_eq!(erased(one_is_whole).await, Some((1, " by ".to_owned())));
        // Two histories that share nothing, and a branch that builds on nothing there.
        for apart in [vec![("a", None)], Vec::new()] {
            assert_eq!(erased(apart).await, Some((0, " by ".to_owned())));
        }
        let (server, built_on) = (Compared(Vec::new()), ["a".to_owned()]);
        let unknown = erased_by(&server, "acme/shop", "old", &built_on).await;
        assert_eq!(unknown, Err("It is not known.".to_owned()));
    }
}
