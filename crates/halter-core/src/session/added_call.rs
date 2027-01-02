//! Runs a call to a tool beyond the shell and the edit tool.

use std::borrow::Cow;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;

use super::hooks_before::HookVerdict;
use super::push_call::{ReadyPush, was_answered_with};
use super::{
    Answer, AskedAbout, Before, Session, SessionError, Shown, Watched, finished, millis,
    only_when_sent, recorded_servers_off, recorded_tool_words, unless_cancelled, until_done,
    writes_by_a_server,
};
use crate::added_tool::{
    ANSWERED_WITH_NO_TEXT, AddedTool, CallEnding, MAY_HAVE_BEEN_DONE, OwnTool,
    REFUSED_HOLDS_A_CREDENTIAL, REFUSED_NOT_SET_UP, RunTool, ToolAnswer, ToolRunner, listed_names,
    switched_off, tool_switched_off,
};
use crate::approval::{DecidedBy, Decision, Finding, Question, need_a_certain_person};
use crate::brew::{
    BREW_INSTALL, BrewInput, PLAN_LIMIT, PlanInstall,
    REFUSED_NOBODY_TO_ASK as REFUSED_NOBODY_TO_INSTALL,
};
use crate::call_gate::findings_text;
use crate::clock::Clock;
use crate::compaction::most_conversation_tokens;
use crate::copy_out::{COPY_OUT, CopyInput, CopyPlaces, REFUSED_NOBODY_TO_ASK, unread};
use crate::event::{EndReason, Entry, ToolStatus};
use crate::model::ModelClient;
use crate::more_tools::offered_tools;
use crate::nested_git::GitFindings;
use crate::nested_git::state::Repositories;
use crate::network_use::NetworkUse;
use crate::notes::proposal;
use crate::person_at::PersonAt;
use crate::picture::SavedPicture;
use crate::push::push_tool::{PUSH, PushInput};
use crate::reviewer::Fallback;
use crate::shown_page::ShownPage;
use crate::tool::ToolSpec;
use crate::tool::file_read::FileRequest;
use crate::tool::shell::{Ending, KeptAnswer, TimeLimit};
use crate::tool_findings::tool_findings;
use crate::tool_word::ToolWord;
use crate::web_tools::{REFUSED_ADDRESS, the_user_answered_last};
use crate::when_asked::WhenAsked;

/// How long the look at a file may take that the user is asked about copying.
const CHECK_LIMIT: Duration = Duration::from_secs(20);

/// What was looked at before anyone is asked about a call.
enum FirstLook {
    Nothing,
    /// The file and the folder of a copy.
    Copy {
        /// The folder that the user could open to commands instead.
        opens: Option<String>,
    },
    Push(Box<ReadyPush>),
    /// What an install would bring.
    Install {
        plan: Vec<String>,
    },
}

/// The answer to a call that was made, once it is saved.
pub(super) struct SavedAnswer {
    pub(super) status: ToolStatus,
    /// The exit code of a command that ran to its end.
    pub(super) exit_code: Option<i32>,
    /// A call that was never sent has no duration.
    pub(super) was_sent: bool,
    pub(super) kept: KeptAnswer,
    pub(super) network: Option<NetworkUse>,
    pub(super) outside_text: bool,
    pub(super) addresses: Vec<String>,
    pub(super) pictures: Vec<SavedPicture>,
    pub(super) page: Option<Box<ShownPage>>,
}

impl SavedAnswer {
    /// The call's result line.
    pub(super) fn line(
        self,
        call_id: String,
        lasted: Duration,
        workspace_after: Option<String>,
    ) -> Entry {
        Entry::ToolCallFinished {
            call_id,
            status: self.status,
            output: self.kept.text,
            exit_code: self.exit_code,
            duration_ms: self.was_sent.then(|| millis(lasted)),
            bytes_left_out: self.kept.bytes_left_out,
            output_file: self.kept.output_file,
            network: self.network.map(Box::new),
            workspace_after,
            closed_late: false,
            outside_text: self.outside_text,
            addresses: self.addresses,
            pictures: self.pictures,
            page: self.page,
        }
    }
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Runs a call to a tool beyond the shell and the edit tool, and writes its lines. A call
    /// that can't run or is refused gets only its result line, after the question about it if
    /// there was one. A call that was `allowed` before a resume is not asked about again. The
    /// user's hooks see the call before the question, and again after a yes. Only a call that may
    /// write in the workspace, by itself or by a hook after it, gets a snapshot before and after
    /// it. Returns the reason the prompt ends, if it was stopped.
    pub(super) async fn run_added(
        &mut self,
        call_id: String,
        name: String,
        input: serde_json::Value,
        allowed: bool,
    ) -> Result<Option<EndReason>, SessionError> {
        let tool = match self.tool_to_run(&name, &input) {
            Ok(tool) => tool,
            Err((status, text)) => {
                self.write(finished(call_id, status, text)).await?;
                return Ok(None);
            }
        };
        // Only the user's own yes sends something to the web. The yes of a setting before a resume
        // doesn't, and neither does it copy a file out of the project or install a program.
        let only_the_user = matches!(
            tool.own,
            Some(OwnTool::Web(_) | OwnTool::CopyOut | OwnTool::BrewInstall)
        );
        let mut allowed = allowed && (!only_the_user || the_user_answered_last(&self.log.lines));
        let findings = self.findings_of(&tool, &input);
        // A person can judge one address, and a setting that answers every question can't. A no
        // to a question about the search as well would not say what it is a no to. The mode bypass says
        // yes to both.
        let is_one = findings.len() == 1 || self.when_asked() == WhenAsked::Bypass;
        let can_ask = self.a_yes_can_come() && is_one;
        if findings.contains(&Finding::AddressNotGiven) && !can_ask && !allowed {
            let text = REFUSED_ADDRESS.to_owned();
            self.write(finished(call_id, ToolStatus::RefusedByBoundary, text))
                .await?;
            return Ok(None);
        }
        let looked = match self
            .look_first(&tool, &call_id, &input, can_ask, &mut allowed)
            .await?
        {
            ControlFlow::Continue(looked) => looked,
            ControlFlow::Break(ends) => return Ok(ends),
        };
        let hooks_of = tool.name_for_hooks();
        if let HookVerdict::Over(ends) = self.run_hooks_before(&call_id, hooks_of, &input).await? {
            return Ok(ends);
        }
        let can_write = self.can_write(&tool);
        let before = loop {
            if let ControlFlow::Break(ends) = self
                .ask_once(&call_id, (&tool, &input), &looked, &mut allowed)
                .await?
            {
                return Ok(ends);
            }
            if !can_write {
                break None;
            }
            let before = match self.checkpoint_before(Some(&call_id), &[], &[]).await? {
                Before::Ready { snapshot, .. } => snapshot,
                Before::Ended(end) => return self.end_before(call_id, end).await,
            };
            // The user can mark the tool as one to ask about while the snapshot is taken. The
            // files may change while that question is open, so a yes to it needs a new snapshot.
            if allowed || self.findings_after(&looked, &tool, &input).is_empty() {
                break before;
            }
        };
        // The user can switch the server off while the question is open or the snapshot is taken.
        if let Some((status, text)) = self.refused_as_off(&tool) {
            self.write(finished(call_id, status, text)).await?;
            return Ok(None);
        }
        let before = self.checkpoints.newest_before(before);
        self.write(Entry::ToolCallStarted {
            call_id: call_id.clone(),
            name: name.clone(),
            input: Box::new(input.clone()),
            before_sha256: None,
            after_sha256: None,
            workspace_before: before,
            server: tool.server.clone(),
            cannot_write_workspace: !can_write,
            settled_by: None,
        })
        .await?;
        let seq = self.last_seq();
        let began = self.clock.now();
        let (answer, asked_to_stop) = self.answer_of(&tool, &call_id, &input, looked).await?;
        let lasted = self.since(began);
        let answered = answer.ending.is_an_answer();
        if asked_to_stop && answered {
            // It ended before the cancel reached it, so the cancel is for the next step.
            self.inbox.cancel_waiting = true;
        }
        let mut ends = (asked_to_stop && !answered).then_some(EndReason::Cancelled);
        let mut answer = self.keep(answer, asked_to_stop, seq);
        // A hook that was switched on while the call ran waits for the next one, since the files
        // it could change are in no snapshot of this call.
        if ends.is_none() && answer.was_sent && can_write {
            let result = &mut answer.kept.text;
            ends = self
                .run_hooks_after(&call_id, hooks_of, &input, answer.status, result)
                .await?;
        }
        let mut after = None;
        if can_write {
            let taken = self.checkpoint_after(Some(&call_id)).await?;
            after = taken.snapshot;
            if taken.stopped {
                ends = Some(EndReason::Cancelled);
            }
        }
        self.write(answer.line(call_id, lasted, after)).await?;
        Ok(ends)
    }

    /// Whether a call to `tool` may change the workspace, by itself or by a hook after it. A helper
    /// that runs commands may where no sandbox holds them, and by a hook after one of them.
    pub(super) fn can_write(&self, tool: &AddedTool) -> bool {
        let has_a_shell =
            matches!(&tool.runner, ToolRunner::Helper(helper) if helper.role.runs_commands());
        let by_helper = has_a_shell && (self.sandbox.is_none() || self.has_hook_after("shell"));
        tool.writes_workspace || by_helper || self.has_hook_after(tool.name_for_hooks())
    }

    /// Asks about a call to `tool` with `input` where it needs an answer and has none yet, which
    /// `allowed` says and keeps. The question shows what was `looked` at. A yes runs the user's hooks before the call again. Breaks with
    /// how the prompt goes on when the call was refused.
    async fn ask_once(
        &mut self,
        call_id: &str,
        (tool, input): (&AddedTool, &serde_json::Value),
        looked: &FirstLook,
        allowed: &mut bool,
    ) -> Result<ControlFlow<Option<EndReason>>, SessionError> {
        let findings = self.findings_after(looked, tool, input);
        if !*allowed && !findings.is_empty() {
            match self.ask_about(call_id, tool, input, findings).await? {
                Answer::Refused(ends) => return Ok(ControlFlow::Break(ends)),
                Answer::Allowed(_) => *allowed = true,
            }
            if let ControlFlow::Break(ends) =
                self.check_the_plan(call_id, tool, input, looked).await?
            {
                return Ok(ControlFlow::Break(ends));
            }
            // What a hook looks at may have changed while the question was open.
            if let HookVerdict::Over(ends) = self
                .run_hooks_before(call_id, tool.name_for_hooks(), input)
                .await?
            {
                return Ok(ControlFlow::Break(ends));
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Looks at what a copy, an install or a push would do before anyone is asked about it, and breaks with how the
    /// prompt goes on when the call has its result already. The yes that a resume brings counts for an
    /// install or a push only when it still is what the user was shown, and is taken from `allowed` otherwise.
    async fn look_first(
        &mut self,
        tool: &AddedTool,
        call_id: &str,
        input: &serde_json::Value,
        can_ask: bool,
        allowed: &mut bool,
    ) -> Result<ControlFlow<Option<EndReason>, FirstLook>, SessionError> {
        if let ToolRunner::Push(pusher) = &tool.runner {
            let can_ask = self.a_yes_can_come();
            let looked = self
                .look_before_pushing(call_id, input, pusher, can_ask)
                .await?;
            return Ok(match looked {
                ControlFlow::Continue(push) => {
                    *allowed = *allowed && self.yes_was_for(call_id, &push);
                    ControlFlow::Continue(FirstLook::Push(Box::new(push)))
                }
                ControlFlow::Break(ends) => ControlFlow::Break(ends),
            });
        }
        if let ToolRunner::Install(installer) = &tool.runner {
            let installer = installer.as_ref();
            let planned = self
                .look_before_installing(call_id, input, installer, can_ask || *allowed)
                .await?;
            return Ok(match planned {
                ControlFlow::Continue(plan) => {
                    let finding = Finding::Installs { plan: plan.clone() };
                    let lines = &self.log.lines;
                    *allowed = *allowed && was_answered_with(lines, call_id, &finding);
                    ControlFlow::Continue(FirstLook::Install { plan })
                }
                ControlFlow::Break(ends) => ControlFlow::Break(ends),
            });
        }
        if tool.own != Some(OwnTool::CopyOut) || *allowed {
            return Ok(ControlFlow::Continue(FirstLook::Nothing));
        }
        let looked = self.look_before_copying(call_id, input, can_ask).await?;
        Ok(match looked {
            ControlFlow::Continue(opens) => ControlFlow::Continue(FirstLook::Copy { opens }),
            ControlFlow::Break(ends) => ControlFlow::Break(ends),
        })
    }

    /// What a call to `tool` with `input` needs an answer for as things are now, with what was
    /// `looked` at for it.
    fn findings_after(
        &self,
        looked: &FirstLook,
        tool: &AddedTool,
        input: &serde_json::Value,
    ) -> Vec<Finding> {
        match looked {
            FirstLook::Nothing => self.findings_of(tool, input),
            FirstLook::Copy { opens } => vec![Finding::CopiesOut {
                opens: opens.clone(),
            }],
            FirstLook::Push(push) => push.findings(&self.log.lines),
            FirstLook::Install { plan } => vec![Finding::Installs { plan: plan.clone() }],
        }
    }

    /// What a call to `tool` with `input` needs an answer for as things are now. A push has to be
    /// looked at first, so there is nothing for it here.
    pub(super) fn findings_of(&self, tool: &AddedTool, input: &serde_json::Value) -> Vec<Finding> {
        let (word, lines) = (self.word_on(tool), &self.log.lines);
        match tool.own {
            Some(OwnTool::Web(web)) => web.findings(word, input, lines),
            Some(OwnTool::CopyOut) => vec![Finding::CopiesOut { opens: None }],
            Some(OwnTool::BrewInstall) => vec![Finding::Installs { plan: Vec::new() }],
            Some(OwnTool::RunOutside) => self.findings_outside(input),
            Some(OwnTool::Push) => Vec::new(),
            Some(
                OwnTool::ProposeNote
                | OwnTool::View
                | OwnTool::Show
                | OwnTool::Helper
                | OwnTool::ReportFinding,
            )
            | None => tool_findings(word, &tool.spec.name, input, lines),
        }
    }

    /// The user's word on `tool` as it is now.
    fn word_on(&self, tool: &AddedTool) -> ToolWord {
        let given = recorded_tool_words(&self.log.lines);
        given.get(&tool.spec.name).copied().unwrap_or(tool.word)
    }

    /// The status and the text of the result of a call to `tool` while the user has it or its
    /// server switched off, or none while both are on.
    fn refused_as_off(&self, tool: &AddedTool) -> Option<(ToolStatus, String)> {
        let off = recorded_servers_off(&self.log.lines);
        let text = match &tool.server {
            Some(server) if off.contains(&server.name) => switched_off(&server.name),
            Some(_) | None if self.word_on(tool) == ToolWord::Off => {
                tool_switched_off(&tool.spec.name)
            }
            Some(_) | None => match &tool.runner {
                ToolRunner::Push(pusher) if off.contains(&pusher.signed_in_by) => {
                    switched_off(&pusher.signed_in_by)
                }
                _ => return None,
            },
        };
        Some((ToolStatus::RefusedByBoundary, text))
    }

    /// Ends the programs of the servers that are switched off. The first call to one that is on
    /// again starts it.
    pub(super) async fn rest_servers_off(&self) {
        if self.added_tools.is_empty() {
            return;
        }
        let servers_off = recorded_servers_off(&self.log.lines);
        for tool in &self.added_tools {
            if let Some(server) = &tool.server
                && servers_off.contains(&server.name)
            {
                tool.runner.rest().await;
            }
        }
    }

    /// Whether a question that a setting must not say yes to can get a yes as it comes: from a person,
    /// and not from an editor that may say yes by itself, or in the mode bypass, which the person chose
    /// for all of them.
    fn a_yes_can_come(&self) -> bool {
        if self.when_asked() == WhenAsked::Bypass {
            return true;
        }
        if let PersonAt::PerhapsEditor(_) = self.person {
            return false;
        }
        match self.when_asked() {
            WhenAsked::Ask | WhenAsked::Bypass => true,
            WhenAsked::Review => self.fallback() == Some(Fallback::Person),
            WhenAsked::Wait | WhenAsked::Refuse | WhenAsked::Allow => false,
        }
    }

    /// Writes the question about a call to `tool` with `input`, gets the answer the session's
    /// setting gives, and writes the decision. A refused call gets its result here. The reviewer
    /// model is told how to judge commands and nothing else, so `review` goes to its fallback.
    /// The prompt's time does not run while the question is open. Under `wait` the question stays
    /// open and the session stops with `WaitingForDecision`, its prompt not ended.
    async fn ask_about(
        &mut self,
        call_id: &str,
        tool: &AddedTool,
        input: &serde_json::Value,
        findings: Vec<Finding>,
    ) -> Result<Answer, SessionError> {
        let question = Question::ToolCall {
            name: tool.spec.name.clone(),
            server: tool.server.clone(),
            findings: findings.clone(),
        };
        // A switch of who answers that came meanwhile counts for this question.
        self.write_arrived().await?;
        if !self.write_question(call_id, input, question).await? {
            return Ok(Answer::Refused(None));
        }
        let asked_at = self.clock.now();
        let spent = self.prompt_time();
        let decided = match self.when_asked() {
            WhenAsked::Allow if need_a_certain_person(&findings) => {
                (Decision::Refused, DecidedBy::RefuseSetting)
            }
            WhenAsked::Allow => (Decision::Allowed, DecidedBy::AllowSetting),
            WhenAsked::Bypass => (Decision::Allowed, DecidedBy::BypassSetting),
            WhenAsked::Refuse => (Decision::Refused, DecidedBy::RefuseSetting),
            WhenAsked::Wait => {
                return Err(SessionError::WaitingForDecision {
                    call_id: call_id.to_owned(),
                    finding: findings_text(&findings),
                });
            }
            WhenAsked::Ask => self.wait_for_person(call_id).await?,
            WhenAsked::Review => self.fallback_answer(call_id, &findings).await?,
        };
        let waited = self.since(asked_at);
        self.go_on_from_prompt_time(spent);
        let shown = Shown {
            findings,
            script_files: Vec::new(),
        };
        self.decide(call_id, AskedAbout::ToolCall, shown, decided, waited)
            .await
    }

    /// Saves the answer to the call whose `tool_call_started` line is `seq` whole, and shortens its
    /// text as a command's output is.
    pub(super) fn keep(
        &mut self,
        answer: ToolAnswer,
        asked_to_stop: bool,
        seq: u64,
    ) -> SavedAnswer {
        let was_sent = !matches!(answer.ending, CallEnding::NotSent { .. });
        let mut page = None;
        let exit_code = match &answer.ending {
            CallEnding::CommandEnded { exit_code, .. } => Some(*exit_code),
            CallEnding::Answered { .. }
            | CallEnding::Viewed(_)
            | CallEnding::Shown { .. }
            | CallEnding::NotSent { .. }
            | CallEnding::NoAnswer { .. } => None,
        };
        let (status, mut text) = match answer.ending {
            CallEnding::Viewed(viewed) => return self.keep_viewed(*viewed, seq),
            CallEnding::CommandEnded { text, .. } => (ToolStatus::Completed, text),
            CallEnding::Shown { text, page: shown } => {
                let title = self.mask.text(&shown.title);
                page = Some(Box::new(ShownPage { title, ..*shown }));
                (ToolStatus::Completed, text)
            }
            CallEnding::Answered { text, is_error } => {
                let status = if is_error {
                    ToolStatus::Failed
                } else {
                    ToolStatus::Completed
                };
                // A provider may refuse a request that holds a failed result with no text.
                let text = if text.trim().is_empty() {
                    ANSWERED_WITH_NO_TEXT.to_owned()
                } else {
                    text
                };
                (status, text)
            }
            CallEnding::NotSent { why } if asked_to_stop => (ToolStatus::Cancelled, why),
            CallEnding::NotSent { why } => (ToolStatus::Failed, why),
            // It may have been done, whatever stopped it.
            CallEnding::NoAnswer { why } => {
                (ToolStatus::Unknown, format!("{why} {MAY_HAVE_BEEN_DONE}"))
            }
        };
        // At the end, which is kept when the middle is cut out.
        for line in self.shell.keep_files(&answer.files, seq) {
            text.push('\n');
            text.push_str(&line);
        }
        let mut network = answer.network;
        if let Some(network) = &mut network {
            self.mask.network(network);
        }
        self.shell
            .show_for_room(most_conversation_tokens(&self.log.lines));
        SavedAnswer {
            status,
            exit_code,
            was_sent,
            kept: self.shell.keep_answer(&text, seq),
            network,
            outside_text: answer.outside_text,
            addresses: answer.addresses,
            pictures: Vec::new(),
            page,
        }
    }

    /// The tools that the model is offered now.
    fn offered(&self) -> Cow<'_, [ToolSpec]> {
        match self.log.lines.first().map(|line| &line.entry) {
            Some(Entry::SessionStarted(manifest)) => offered_tools(manifest, &self.log.lines),
            Some(_) | None => Cow::default(),
        }
    }

    /// Whether the model is offered a tool by this name. A helper is not offered every one.
    pub(super) fn offers(&self, name: &str) -> bool {
        self.offered().iter().any(|spec| spec.name == name)
    }

    /// The result of a call to the tool `name`, which the model is not offered.
    pub(super) fn no_such_tool(&self, name: &str) -> String {
        let tools = listed_names(&self.offered());
        format!("there is no tool named {name:?}; the tools are {tools}")
    }

    /// The tool beyond the two that a call to `name` with `input` runs, or the status and the
    /// text of its result when it can't run.
    pub(super) fn tool_to_run(
        &self,
        name: &str,
        input: &serde_json::Value,
    ) -> Result<AddedTool, (ToolStatus, String)> {
        if !self.offers(name) {
            return Err((ToolStatus::Rejected, self.no_such_tool(name)));
        }
        if !input.is_object() {
            let text = format!("the input does not fit the {name} tool: it is not a JSON object");
            return Err((ToolStatus::Rejected, text));
        }
        let refused = |text: &str| Err((ToolStatus::RefusedByBoundary, text.to_owned()));
        if self.mask.finds_a_value_in(input) {
            return refused(REFUSED_HOLDS_A_CREDENTIAL);
        }
        let Some(tool) = self.added_tools.iter().find(|tool| tool.spec.name == name) else {
            return refused(REFUSED_NOT_SET_UP);
        };
        if let Some(refusal) = self.refused_as_off(tool) {
            return Err(refusal);
        }
        let refusal = match tool.own {
            Some(OwnTool::Web(web)) => web.refusal(self.word_on(tool), input, &self.log.lines),
            Some(OwnTool::ProposeNote) => proposal::refusal(input, &self.log.lines),
            Some(OwnTool::CopyOut) => CopyInput::read(input).err().map(|problem| {
                let text = format!("the input does not fit the {COPY_OUT} tool: {problem}");
                (ToolStatus::Rejected, text)
            }),
            Some(OwnTool::Push) => PushInput::read(input).err().map(|problem| {
                let text = format!("the input does not fit the {PUSH} tool: {problem}");
                (ToolStatus::Rejected, text)
            }),
            Some(OwnTool::BrewInstall) => BrewInput::read(input).err().map(|problem| {
                let text = format!("the input does not fit the {BREW_INSTALL} tool: {problem}");
                (ToolStatus::Rejected, text)
            }),
            Some(OwnTool::RunOutside) => self.refused_outside(input),
            Some(OwnTool::View | OwnTool::Show | OwnTool::Helper | OwnTool::ReportFinding)
            | None => None,
        };
        match refusal {
            Some(refusal) => Err(refusal),
            None => Ok(tool.clone()),
        }
    }

    /// Finds out what the install that `input` asks for would bring. Gives the call its result when it
    /// can't be made or `can_go_on` is false, as nobody said yes to it and nobody can be asked, and breaks then with how the prompt goes on.
    async fn look_before_installing(
        &mut self,
        call_id: &str,
        input: &serde_json::Value,
        installer: &dyn PlanInstall,
        can_go_on: bool,
    ) -> Result<ControlFlow<Option<EndReason>, Vec<String>>, SessionError> {
        let planned = match BrewInput::read(input) {
            Ok(asked) if can_go_on => {
                let limit = PLAN_LIMIT.min(self.limits.time_left(self.prompt_time()));
                let planning = installer.plan(&asked, limit);
                let (inbox, log) = (&mut self.inbox, &mut self.log);
                let planned = unless_cancelled(planning, inbox, log, &self.clock, self.prompt);
                planned
                    .await?
                    .map(|planned| planned.map_err(|why| Box::new(not_planned(call_id, why))))
            }
            _ => {
                let text = REFUSED_NOBODY_TO_INSTALL.to_owned();
                let refused = ToolStatus::RefusedByBoundary;
                Some(Err(Box::new(finished(call_id.to_owned(), refused, text))))
            }
        };
        self.go_on_after_a_look(call_id, planned).await
    }

    /// Finds out again what an install that got its yes would bring, since the user can have changed
    /// what is there while the question was open. Gives the call its result when that is no longer what
    /// was `looked` at, and breaks then with how the prompt goes on.
    async fn check_the_plan(
        &mut self,
        call_id: &str,
        tool: &AddedTool,
        input: &serde_json::Value,
        looked: &FirstLook,
    ) -> Result<ControlFlow<Option<EndReason>>, SessionError> {
        let (ToolRunner::Install(installer), FirstLook::Install { plan }) = (&tool.runner, looked)
        else {
            return Ok(ControlFlow::Continue(()));
        };
        let planned = self
            .look_before_installing(call_id, input, installer.as_ref(), true)
            .await?;
        Ok(match planned {
            ControlFlow::Continue(now) if now == *plan => ControlFlow::Continue(()),
            ControlFlow::Continue(_) => {
                let text = CHANGED_PLAN.to_owned();
                self.write(finished(call_id.to_owned(), ToolStatus::Failed, text))
                    .await?;
                ControlFlow::Break(None)
            }
            ControlFlow::Break(ends) => ControlFlow::Break(ends),
        })
    }

    /// Breaks with how the prompt goes on when what was `found` out about a call is its result, or
    /// when the user cancelled before that, which is none.
    pub(super) async fn go_on_after_a_look<T>(
        &mut self,
        call_id: &str,
        found: Option<Result<T, Box<Entry>>>,
    ) -> Result<ControlFlow<Option<EndReason>, T>, SessionError> {
        let ends = match found {
            Some(Ok(found)) => return Ok(ControlFlow::Continue(found)),
            Some(Err(result)) => {
                self.write(*result).await?;
                None
            }
            None => {
                self.end_before(call_id.to_owned(), EndReason::Cancelled)
                    .await?
            }
        };
        Ok(ControlFlow::Break(ends))
    }

    /// Gives a call to copy a file its result when nobody `can_ask` about it, its folder is never
    /// offered or its file can't be read, so that the user is never asked about a copy that can't be
    /// made. Breaks then, with how the prompt goes on. Otherwise returns the folder that the user could
    /// open to commands instead.
    async fn look_before_copying(
        &mut self,
        call_id: &str,
        input: &serde_json::Value,
        can_ask: bool,
    ) -> Result<ControlFlow<Option<EndReason>, Option<String>>, SessionError> {
        self.open_recorded_folders().await?;
        let found = match (CopyInput::read(input), &self.sandbox) {
            (Ok(asked), Some(sandbox)) if can_ask => {
                let (places, can_open) = (sandbox.copy_places(), sandbox.git_is_looked_after());
                let found = self.problem_of_a_copy(asked, places).await?;
                found.map(|found| found.map(|opens| opens.filter(|_| can_open)))
            }
            _ => {
                let text = REFUSED_NOBODY_TO_ASK.to_owned();
                Some(Err((ToolStatus::RefusedByBoundary, text)))
            }
        };
        let result = |(status, text)| Box::new(finished(call_id.to_owned(), status, text));
        let found = found.map(|found| found.map_err(result));
        self.go_on_after_a_look(call_id, found).await
    }

    /// The folder that the user could open instead when the copy `asked` for can be made, and otherwise
    /// the status and the text of its result. None when the user cancelled first.
    async fn problem_of_a_copy(
        &mut self,
        asked: CopyInput,
        places: CopyPlaces,
    ) -> Result<Option<Result<Option<String>, (ToolStatus, String)>>, SessionError> {
        let limit = CHECK_LIMIT.min(self.limits.time_left(self.prompt_time()));
        let Session {
            shell,
            workspace,
            clock,
            inbox,
            log,
            prompt,
            ..
        } = self;
        let CopyInput { from, to } = asked;
        let request = FileRequest {
            workspace: workspace.clone(),
            path: PathBuf::from(&from),
        };
        let looking = async {
            let folder = tokio::select! {
                biased;
                folder = places.look(to) => folder,
                () = clock.sleep(limit) => Err("Its folder did not answer in time.".to_owned()),
            };
            let opens = match folder {
                Ok(opens) => opens,
                Err(why) => return Err((ToolStatus::RefusedByBoundary, why)),
            };
            let problem = match shell.read_file(request, clock.sleep(limit), &*clock).await {
                Ok(Ok(_)) => return Ok(opens),
                Ok(Err(problem)) => problem,
                Err(()) => "it could not be read in time".to_owned(),
            };
            Err((ToolStatus::Failed, unread(&from, &problem)))
        };
        unless_cancelled(looking, inbox, log, &*clock, *prompt).await
    }

    /// Makes one call and waits for its answer. A cancel asks it to stop, and a message that
    /// comes meanwhile is written at once. Returns the answer, and whether it was asked to stop.
    async fn answer_of(
        &mut self,
        tool: &AddedTool,
        call_id: &str,
        input: &serde_json::Value,
        looked: FirstLook,
    ) -> Result<(ToolAnswer, bool), SessionError> {
        let runner: &dyn RunTool = match &tool.runner {
            ToolRunner::Tool(runner) => runner.as_ref(),
            ToolRunner::Install(installer) => installer.as_ref(),
            ToolRunner::Helper(helper) => {
                let limit = self.limit_of(tool);
                return self.answer_of_helper(helper, call_id, input, limit).await;
            }
            ToolRunner::Report(work) => {
                return Ok((self.answer_of_report(work, input), false));
            }
            ToolRunner::Push(pusher) => {
                return match looked {
                    FirstLook::Push(push) => self.answer_of_push(tool, pusher, *push).await,
                    FirstLook::Nothing | FirstLook::Copy { .. } | FirstLook::Install { .. } => {
                        unreachable!("every push is looked at before it is sent")
                    }
                };
            }
        };
        if writes_by_a_server(tool) {
            return self.answer_beside_git(tool, runner, call_id, input).await;
        }
        let limit = self.limit_of(tool);
        let (stop, stopped) = oneshot::channel::<()>();
        let stopped = Box::pin(only_when_sent(stopped));
        until_done(
            runner.run(&tool.spec.name, input, limit, stopped),
            stop,
            Watched::nothing(),
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await
    }

    pub(super) fn limit_of(&self, tool: &AddedTool) -> Duration {
        tool.limit.min(self.limits.time_left(self.prompt_time()))
    }

    /// Makes one call to a server that may write the workspace, and takes away what it adds to Git
    /// repositories that could start a program, as after a command.
    ///
    /// The look before it can take a while, so the call isn't made when the prompt was stopped, its
    /// time ran out or the user switched the tool to off or ask meanwhile. A server that gave no
    /// answer may still write, so the state before its call counts for the next undo too.
    async fn answer_beside_git(
        &mut self,
        tool: &AddedTool,
        runner: &dyn RunTool,
        call_id: &str,
        input: &serde_json::Value,
    ) -> Result<(ToolAnswer, bool), SessionError> {
        let was_asked_about = !self.findings_of(tool, input).is_empty();
        let (looked, stopped_early) = self.look_before_a_server().await?;
        let before = match looked {
            Ok(before) => before,
            Err(ending) => return Ok((not_called(why_not_called(&ending)), stopped_early)),
        };
        let refusal = if stopped_early {
            Some(why_not_called(&Ending::Cancelled).to_owned())
        } else if let Some((_, text)) = self.refused_as_off(tool) {
            Some(text)
        } else {
            let to_ask_now = !was_asked_about && !self.findings_of(tool, input).is_empty();
            to_ask_now.then(|| NOW_TO_ASK.to_owned())
        };
        let limit = self.limit_of(tool);
        let (shell, clock) = (&self.shell, &self.clock);
        let (stop, stopped) = oneshot::channel::<()>();
        let running = async {
            let answer = if let Some(why) = refusal {
                not_called(&why)
            } else {
                let stopped = Box::pin(only_when_sent(stopped));
                runner.run(&tool.spec.name, input, limit, stopped).await
            };
            let Some(before) = before else {
                return (answer, GitFindings::default());
            };
            // A copy, since an undo forgets a state that only it still holds.
            let kept = matches!(answer.ending, CallEnding::NoAnswer { .. })
                .then(|| Repositories::clone(&before));
            let findings = shell.undo_in_git(before, clock).await;
            if let Some(kept) = kept {
                shell.count_as_before(kept).await;
            }
            (answer, findings)
        };
        let ((mut answer, findings), stopped_late) = until_done(
            // On the heap, so the future that holds it stays small.
            Box::pin(running),
            stop,
            Watched::nothing(),
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await?;
        if !findings.is_empty() {
            add_line(&mut answer.ending, &findings.for_the_model());
            self.write(Entry::GitChecked {
                call_id: Some(call_id.to_owned()),
                findings,
            })
            .await?;
        }
        Ok((answer, stopped_early || stopped_late))
    }

    /// Looks at the Git repositories before a call to a server. Returns what is there, or how the
    /// call counts as ended, and whether it was asked to stop. It gives up with the prompt's time.
    async fn look_before_a_server(&mut self) -> Result<(Looked, bool), SessionError> {
        self.open_recorded_folders().await?;
        let left = self.limits.time_left(self.prompt_time());
        let (stop, stopped) = oneshot::channel::<()>();
        let stop_for = async {
            tokio::select! {
                biased;
                () = only_when_sent(stopped) => Ending::Cancelled,
                () = self.clock.sleep(left) => Ending::TimedOut(TimeLimit::PromptTime(left)),
            }
        };
        until_done(
            Box::pin(self.shell.look_at_git(stop_for, &self.clock)),
            stop,
            Watched::nothing(),
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await
    }
}

/// What a look before a call found, or how the call counts as ended when it can't be made.
type Looked = Result<Option<Arc<Repositories>>, Ending>;

/// Why a call was not made whose tool the user set to ask during the look before it.
const NOW_TO_ASK: &str = "the user has just set this tool to ask before each call. Make the call \
    again if you still need it, and Halter asks then.";

/// Why an install that got its yes was not made.
const CHANGED_PLAN: &str = "Nothing was installed: since the question was asked, what Homebrew would \
    install has changed. Make the call again if you still need it, and Halter asks then.";

/// Adds `line` to what the model reads of a call that ended so.
fn add_line(ending: &mut CallEnding, line: &str) {
    let text = match ending {
        CallEnding::Answered { text, .. }
        | CallEnding::CommandEnded { text, .. }
        | CallEnding::Shown { text, .. } => text,
        CallEnding::NotSent { why } | CallEnding::NoAnswer { why } => why,
        // Only Halter's own tool opens a file for the model.
        CallEnding::Viewed(_) => return,
    };
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(line);
}

/// Why a call is not made when the look at the Git repositories before it ended so.
fn why_not_called(ending: &Ending) -> &str {
    match ending {
        Ending::CouldNotStart(problem) => problem,
        Ending::TimedOut(_) => "the prompt's time ran out first",
        Ending::Cancelled
        | Ending::Exited(_)
        | Ending::Signalled(_)
        | Ending::Abandoned(_)
        | Ending::ClosedFileOpened(_)
        | Ending::DiskFilled(_) => "the prompt was stopped first",
    }
}

/// The answer for a call that was not made, and why.
fn not_called(why: &str) -> ToolAnswer {
    ToolAnswer {
        ending: CallEnding::NotSent {
            why: format!("The tool was not called: {why}"),
        },
        files: Vec::new(),
        outside_text: false,
        addresses: Vec::new(),
        network: None,
    }
}

/// The result of the call `call_id`, for which `why` tells that there is no plan. It can hold what
/// Homebrew printed, which has words from the package.
fn not_planned(call_id: &str, why: String) -> Entry {
    let mut result = finished(call_id.to_owned(), ToolStatus::Failed, why);
    if let Entry::ToolCallFinished { outside_text, .. } = &mut result {
        *outside_text = true;
    }
    result
}
