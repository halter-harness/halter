//! Finds out what a push would do before the user is asked about it, and sends it.

use std::ops::ControlFlow;

use tokio::sync::oneshot;

use super::{
    Session, SessionError, Watched, finished, only_when_sent, unless_cancelled, until_done,
};
use crate::added_tool::{AddedTool, CallEnding, ToolAnswer};
use crate::approval::{Decision, Finding, Question};
use crate::clock::Clock;
use crate::event::{EndReason, Entry, Line, ToolStatus};
use crate::model::ModelClient;
use crate::push::look_job::PushLookJob;
use crate::push::push_facts::{Erased, PushFacts, erased_by, needs_a_yes, still_there};
use crate::push::push_server::{PushOrder, Pushed, ServerView};
use crate::push::push_tool::{PushInput, Pusher, REFUSED_NOBODY_TO_PUSH, github_repository};
use crate::web_tools::the_user_answered_last;

/// A push that was looked at, with the bytes that were.
#[derive(Debug)]
pub(super) struct ReadyPush {
    facts: PushFacts,
    order: PushOrder,
}

/// The result of a push that the end of the prompt's time came before.
const NO_TIME_LEFT: &str = "Nothing was pushed: the time of this prompt is up.";

/// Why no push comes of a call, as its result has it.
type NoPush = (ToolStatus, String);

impl ReadyPush {
    /// What the user must say yes to, in the session of `lines`.
    pub(super) fn findings(&self, lines: &[Line]) -> Vec<Finding> {
        if needs_a_yes(lines, &self.facts) {
            vec![Finding::Pushes(Box::new(self.facts.clone()))]
        } else {
            Vec::new()
        }
    }
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Looks at the push that `input` asks for. Gives the call its result when no push can come of
    /// it, or when the user must be asked about it and nobody `can_ask`, and breaks then with how the
    /// prompt goes on.
    pub(super) async fn look_before_pushing(
        &mut self,
        call_id: &str,
        input: &serde_json::Value,
        pusher: &Pusher,
        can_ask: bool,
    ) -> Result<ControlFlow<Option<EndReason>, ReadyPush>, SessionError> {
        let looked = match self.push_look(input, pusher) {
            Ok((asked, job)) => {
                let time_left = self.limits.time_left(self.prompt_time());
                let clock = self.clock.clone();
                let looking = async {
                    tokio::select! {
                        biased;
                        looked = look(asked, job, pusher, &clock) => looked,
                        () = clock.sleep(time_left) => Err(failed(NO_TIME_LEFT)),
                    }
                };
                let (inbox, log) = (&mut self.inbox, &mut self.log);
                // On the heap, so the future that holds it stays small.
                unless_cancelled(Box::pin(looking), inbox, log, &self.clock, self.prompt).await?
            }
            Err(why) => Some(Err(why)),
        };
        let looked = looked.map(|looked| {
            let mut ready = looked?;
            ready.facts = ready.facts.masked(&self.mask);
            let lines = &self.log.lines;
            let is_answered = can_ask || was_answered_with(lines, call_id, &ready.facts);
            if ready.findings(lines).is_empty() || is_answered {
                Ok(ready)
            } else {
                let text = REFUSED_NOBODY_TO_PUSH.to_owned();
                Err((ToolStatus::RefusedByBoundary, text))
            }
        });
        let ends = match looked {
            Some(Ok(ready)) => return Ok(ControlFlow::Continue(ready)),
            Some(Err((status, text))) => {
                self.write(finished(call_id.to_owned(), status, text))
                    .await?;
                None
            }
            None => {
                self.end_before(call_id.to_owned(), EndReason::Cancelled)
                    .await?
            }
        };
        Ok(ControlFlow::Break(ends))
    }

    fn push_look(
        &self,
        input: &serde_json::Value,
        pusher: &Pusher,
    ) -> Result<(PushInput, PushLookJob), NoPush> {
        let asked = PushInput::read(input).map_err(|why| (ToolStatus::Rejected, why))?;
        let sandbox = self.sandbox.as_ref();
        let sandbox = sandbox.ok_or_else(|| failed("Halter pushes only from its sandbox."))?;
        let job = sandbox.push_look(&pusher.git);
        let job =
            job.map_err(|error| failed(&format!("Halter can't look at the push: {error}.")))?;
        Ok((asked, job))
    }

    /// Whether the user said yes to this very push in the answer that a resume goes on with.
    pub(super) fn yes_was_for(&self, call_id: &str, push: &ReadyPush) -> bool {
        was_answered_with(&self.log.lines, call_id, &push.facts)
    }

    /// Sends `push`. A cancel or the end of its time gives it up, and it may arrive all the same.
    /// Returns the answer, and whether it was asked to stop.
    pub(super) async fn answer_of_push(
        &mut self,
        tool: &AddedTool,
        pusher: &Pusher,
        push: ReadyPush,
    ) -> Result<(ToolAnswer, bool), SessionError> {
        let limit = self.limit_of(tool);
        if limit.is_zero() {
            let why = NO_TIME_LEFT.to_owned();
            return Ok((answer(CallEnding::NotSent { why }), false));
        }
        let clock = self.clock.clone();
        let (stop, stopped) = oneshot::channel::<()>();
        let ReadyPush { facts, order } = push;
        let sending = async {
            let given_up = |why: &str| Pushed::NoAnswer {
                why: why.to_owned(),
            };
            tokio::select! {
                biased;
                sent = pusher.server.push(order) => sent,
                () = only_when_sent(stopped) => given_up("The user stopped this call."),
                () = clock.sleep(limit) => given_up("GitHub took too long to answer."),
            }
        };
        let (outcome, asked_to_stop) = until_done(
            Box::pin(sending),
            stop,
            Watched::nothing(),
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await?;
        Ok((answer(ending_of(outcome, &facts)), asked_to_stop))
    }
}

/// Whether the last question about the call `call_id` had these `facts` and the user themselves
/// answered it with a yes.
fn was_answered_with(lines: &[Line], call_id: &str, facts: &PushFacts) -> bool {
    if !the_user_answered_last(lines) {
        return false;
    }
    let mut newest_first = lines.iter().rev();
    let is_yes = newest_first.find_map(|line| match &line.entry {
        Entry::ApprovalDecided {
            call_id: answered,
            decision,
            ..
        } => Some(answered == call_id && *decision == Decision::Allowed),
        _ => None,
    });
    let asked = newest_first.find_map(|line| match &line.entry {
        Entry::ApprovalRequested { question, .. } => Some(question),
        _ => None,
    });
    let is_about_these = |question: &Question| match question {
        Question::ToolCall { findings, .. } => {
            matches!(&**findings, [Finding::Pushes(asked)] if **asked == *facts)
        }
        Question::Command { .. } | Question::Hosts { .. } | Question::Folder { .. } => false,
    };
    is_yes == Some(true) && asked.is_some_and(is_about_these)
}

fn answer(ending: CallEnding) -> ToolAnswer {
    ToolAnswer {
        ending,
        files: Vec::new(),
        outside_text: false,
        addresses: Vec::new(),
        network: None,
    }
}

fn failed(text: &str) -> NoPush {
    (ToolStatus::Failed, text.to_owned())
}

/// Finds out what the push `asked` for would do, from the project and from GitHub.
async fn look(
    asked: PushInput,
    job: PushLookJob,
    pusher: &Pusher,
    clock: &impl Clock,
) -> Result<ReadyPush, NoPush> {
    let PushInput {
        branch,
        remote,
        force,
    } = asked;
    let unsent = |why: String| failed(&format!("Nothing was pushed: {why}."));
    let known = job.remote(&remote, clock).await.map_err(unsent)?;
    let Some(repository) = github_repository(&known.address) else {
        return Err(failed(&format!(
            "Nothing was pushed: the remote {remote} leads to no repository on GitHub."
        )));
    };
    let server = pusher.server.as_ref();
    let not_told = |why: String| failed(&format!("Nothing was pushed. {why}"));
    let view = server.view(&repository).await.map_err(not_told)?;
    let still_there = still_there(server, &view, &known.last_seen, &branch).await;
    let mut there = still_there.map_err(not_told)?;
    there.extend(view.branches.values().cloned());
    let looked_at = job.commits(&branch, there, clock).await.map_err(unsent)?;
    let from = view.branches.get(&branch).cloned();
    let commit = looked_at.look.commit.clone();
    if from.as_ref() == Some(&commit) {
        let text = format!(
            "{branch} in {} is at {commit} already, so there was nothing to push.",
            view.repository
        );
        return Err((ToolStatus::Completed, text));
    }
    let erases = match &from {
        Some(old) => erased_by(server, &view.repository, old, &looked_at.look.built_on)
            .await
            .map_err(not_told)?,
        None => None,
    };
    if let (Some(erased), false) = (&erases, force) {
        return Err(failed(&needs_force(&view, &branch, erased)));
    }
    let order = PushOrder {
        repository: view.repository.clone(),
        branch: branch.clone(),
        from,
        to: commit,
        pack: looked_at.pack,
    };
    let facts = PushFacts::new(&view, &branch, looked_at.look, erases);
    Ok(ReadyPush { facts, order })
}

/// The result of a push without `force` that would erase commits. It quotes nothing from GitHub, whose
/// text may be anyone's.
fn needs_force(view: &ServerView, branch: &str, erased: &Erased) -> String {
    let count = match erased.commits {
        0 => "commits".to_owned(),
        1 => "1 commit".to_owned(),
        count => format!("{count} commits"),
    };
    format!(
        "Nothing was pushed: {branch} in {} has {count} that the local branch lacks, and the push \
         would erase them. Bring them into the local branch first, or tell the user. Set `force` only \
         when the user wants them gone.",
        view.repository
    )
}

fn ending_of(outcome: Pushed, facts: &PushFacts) -> CallEnding {
    let PushFacts {
        repository,
        branch,
        commit,
        ..
    } = facts;
    match outcome {
        Pushed::Done => {
            let mut text = format!(
                "Pushed. {branch} in {repository} is now at {commit}. The project's own note of it is \
                 old until you run `git update-ref refs/remotes/<remote>/{branch} {commit}`."
            );
            if facts.lfs_pointers > 0 {
                text.push_str(
                    " Some files are kept by Git LFS. Their contents were not sent, so the user has \
                     to run `git lfs push` in their own terminal if they did not yet.",
                );
            }
            CallEnding::Answered {
                text,
                is_error: false,
            }
        }
        Pushed::Refused { why } => {
            let mut text = format!("GitHub refused the push, and nothing changed there. {why}");
            if facts.lfs_pointers > 0 {
                text.push_str(
                    " Some files are kept by Git LFS, and GitHub takes them only once it has their \
                     contents. The user has to run `git lfs push` in their own terminal first.",
                );
            }
            if !facts.ci_files.is_empty() {
                text.push_str(
                    " A push that changes a file in `.github/workflows` needs the permission \
                     Workflows: Read and write for Halter's app. The user gives it at \
                     https://github.com/settings/installations.",
                );
            }
            CallEnding::Answered {
                text,
                is_error: true,
            }
        }
        Pushed::NotSent { why } => CallEnding::NotSent {
            why: format!("Nothing was pushed. {why}"),
        },
        Pushed::NoAnswer { why } => CallEnding::NoAnswer {
            why: format!(
                "{why} The push may have arrived. Call `push` again: it looks at GitHub first and sends \
                 nothing twice."
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::push::push_facts::tests::made_up_push;

    #[test]
    fn a_refused_push_says_what_git_lfs_and_workflow_files_need() {
        let refused = |lfs_pointers: u32, ci_files: &[&str]| {
            let facts = PushFacts {
                lfs_pointers,
                ci_files: ci_files.iter().map(|file| (*file).to_owned()).collect(),
                ..made_up_push()
            };
            let why = "It said: no.".to_owned();
            let CallEnding::Answered { text, is_error } =
                ending_of(Pushed::Refused { why }, &facts)
            else {
                panic!("a refused push has an answer");
            };
            assert!(is_error);
            let says = |what: &str| text.contains(what);
            (says("git lfs push"), says("Workflows: Read and write"))
        };
        assert_eq!(refused(0, &[]), (false, false));
        assert_eq!(refused(1, &[]), (true, false));
        assert_eq!(refused(0, &[".github/workflows/test.yml"]), (false, true));
    }

    #[test]
    fn the_result_speaks_of_git_lfs_only_when_a_file_is_kept_there() {
        for (lfs_pointers, speaks) in [(0, false), (1, true)] {
            let facts = PushFacts {
                lfs_pointers,
                ..made_up_push()
            };
            let CallEnding::Answered { text, .. } = ending_of(Pushed::Done, &facts) else {
                panic!("a push that arrived has an answer");
            };
            assert_eq!(text.contains("git lfs push"), speaks, "{text}");
        }
    }
}
