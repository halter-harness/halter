//! Where the time of a session went, from the times of its lines.

use crate::approval::DecidedBy;
use crate::event::{Entry, Line};
use crate::helper_run::HelperRole;

/// How long a session spent on what, in milliseconds. The parts add up to its length.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TimeSpent {
    /// The model's calls, those for notes and the reviewer model's included.
    pub model_ms: u64,
    /// The commands and the other tools, with the user's hooks.
    pub commands_ms: u64,
    /// The user's check.
    pub check_ms: u64,
    /// Inspections of the work.
    pub inspection_ms: u64,
    /// Waiting to call the model again after a call failed.
    pub model_waits_ms: u64,
    /// A question that waited for its answer, or a prompt that was cut off and waited for the user to
    /// go on with it.
    pub questions_ms: u64,
    /// Between two prompts, when nothing was asked of Halter.
    pub between_prompts_ms: u64,
    /// With no Halter running, after one stopped in the middle of a prompt.
    pub stopped_ms: u64,
    /// Halter's own work, such as snapshots.
    pub halter_ms: u64,
}

impl TimeSpent {
    /// The session's length: from its first line to its last.
    #[must_use]
    pub fn length_ms(&self) -> u64 {
        let TimeSpent {
            model_ms,
            commands_ms,
            check_ms,
            inspection_ms,
            model_waits_ms,
            questions_ms,
            between_prompts_ms,
            stopped_ms,
            halter_ms,
        } = self;
        model_ms
            + commands_ms
            + check_ms
            + inspection_ms
            + model_waits_ms
            + questions_ms
            + between_prompts_ms
            + stopped_ms
            + halter_ms
    }
}

/// What a session does between two of its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doing {
    /// It waits for a prompt.
    Nothing,
    Halter,
    Model,
    /// It waits this long and then calls the model again.
    WaitToCallAgain(u64),
    Command,
    Check,
    Inspection,
    Question,
}

/// Where the time between the first and the last of `lines` went. Time counts by what the lines on
/// both sides of it say. A clock that was set back in between adds nothing.
pub(super) fn time_spent(lines: &[Line]) -> TimeSpent {
    let mut spent = TimeSpent::default();
    let mut doing = Doing::Nothing;
    let mut has_open_call = false;
    let mut in_a_prompt = false;
    let mut last = lines.first().map(|line| line.ts);
    for line in lines {
        let since = last.replace(line.ts).unwrap_or(line.ts);
        let passed = line.ts.as_millisecond() - since.as_millisecond();
        let passed = u64::try_from(passed).unwrap_or(0);
        add(&mut spent, doing, line, passed);
        if let Doing::WaitToCallAgain(wait) = &mut doing {
            *wait = wait.saturating_sub(passed);
        }
        match line.entry {
            Entry::ToolCallStarted { .. } => has_open_call = true,
            Entry::ToolCallFinished { .. } | Entry::SessionResumed { .. } => has_open_call = false,
            Entry::PromptStarted { .. } => in_a_prompt = true,
            Entry::PromptEnded { .. } => in_a_prompt = false,
            _ => {}
        }
        doing = after(line, doing, has_open_call);
        // After an inspection that the user asked for between two prompts, and when Halter takes over a
        // session that was stopped in one, no prompt is there to go on.
        let is_over = matches!(
            line.entry,
            Entry::Inspected { .. } | Entry::SessionResumed { .. }
        );
        if is_over && !in_a_prompt {
            doing = Doing::Nothing;
        }
    }
    spent
}

/// Counts the time `passed` in which the session was `doing` something, up to `line`.
fn add(spent: &mut TimeSpent, doing: Doing, line: &Line, passed: u64) {
    let part = match (doing, &line.entry) {
        (Doing::Nothing, _) => &mut spent.between_prompts_ms,
        (Doing::Question, Entry::ApprovalReviewed { .. }) => &mut spent.model_ms,
        (Doing::Question, Entry::ApprovalDecided { decided_by, .. }) => match decided_by {
            DecidedBy::RefuseSetting
            | DecidedBy::AllowSetting
            | DecidedBy::BypassSetting
            | DecidedBy::Reviewer => &mut spent.halter_ms,
            DecidedBy::Person
            | DecidedBy::Editor
            | DecidedBy::Unanswered
            | DecidedBy::ResumeFlag
            | DecidedBy::Cancel => &mut spent.questions_ms,
        },
        (Doing::Question, _) => &mut spent.questions_ms,
        (_, Entry::SessionResumed { .. }) => &mut spent.stopped_ms,
        // The user's own programs, which run before a call starts too.
        (Doing::Command, _) | (_, Entry::HookFinished { .. }) => &mut spent.commands_ms,
        (Doing::Model, _) | (_, Entry::NotesWritten { .. }) => &mut spent.model_ms,
        (Doing::WaitToCallAgain(wait), _) => {
            let waited = passed.min(wait);
            spent.model_waits_ms += waited;
            spent.model_ms += passed - waited;
            return;
        }
        (Doing::Check, _) => &mut spent.check_ms,
        (Doing::Inspection, _) => &mut spent.inspection_ms,
        (Doing::Halter, _) => &mut spent.halter_ms,
    };
    *part += passed;
}

/// What the session does once `line` is written, when it was `doing` something before.
fn after(line: &Line, doing: Doing, has_open_call: bool) -> Doing {
    let in_a_call = if has_open_call {
        Doing::Command
    } else {
        Doing::Halter
    };
    match &line.entry {
        Entry::SessionStarted(_) | Entry::PromptEnded { .. } => Doing::Nothing,
        Entry::TurnStarted { .. } => Doing::Model,
        Entry::ModelCallFailed {
            retry_in_ms: Some(wait),
            ..
        } => Doing::WaitToCallAgain(*wait),
        Entry::ApprovalRequested { .. } | Entry::ApprovalReviewed { .. } => Doing::Question,
        Entry::ToolCallStarted { .. } => Doing::Command,
        Entry::ApprovalDecided { .. } | Entry::HookFinished { .. } => in_a_call,
        Entry::CheckStarted { .. } => Doing::Check,
        Entry::HelperStarted {
            role: HelperRole::Inspector,
            ..
        } => Doing::Inspection,
        Entry::PromptStarted { .. }
        | Entry::GuardMessage { .. }
        | Entry::ModelCallFailed {
            retry_in_ms: None, ..
        }
        | Entry::ModelCallStopped { .. }
        | Entry::AssistantMessage { .. }
        | Entry::ToolCallFinished { .. }
        | Entry::CheckFinished { .. }
        | Entry::Inspected { .. } => Doing::Halter,
        // Halter that takes a session over waits for a prompt, for an answer or for the user to say
        // whether the prompt goes on.
        Entry::SessionResumed { .. } => match doing {
            Doing::Nothing => Doing::Nothing,
            Doing::Question
            | Doing::Halter
            | Doing::Model
            | Doing::WaitToCallAgain(_)
            | Doing::Command
            | Doing::Check
            | Doing::Inspection => Doing::Question,
        },
        // None of these says what goes on around it, and some come at any time.
        Entry::UserMessage { .. }
        | Entry::SessionChanged(_)
        | Entry::CheckpointFailed { .. }
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::NotesWritten { .. }
        | Entry::PartTitled { .. }
        | Entry::Compacted { .. }
        | Entry::JobStarted { .. }
        | Entry::GitChecked { .. }
        | Entry::JobEnded { .. }
        // The other helpers run inside a call, and an inspection goes on until its files are put back.
        | Entry::HelperStarted {
            role: HelperRole::Explorer | HelperRole::Advisor,
            ..
        }
        | Entry::HelperEnded { .. } => doing,
    }
}
