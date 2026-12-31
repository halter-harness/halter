//! The questions of a session that an editor runs: their words, and where an answer is kept.

use std::path::Path;
use std::sync::Arc;

use halter_acp::{AskedQuestion, QuestionPart, QuestionWords, Questions};
use halter_core::approval::{Decision, Finding, Question};
use halter_core::clock::SystemClock;
use halter_core::policy::PolicyChange;
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::when_asked::WhenAsked;

use crate::own_runtime::aside;
use crate::policy_settings::{PolicySettings, keep_answer};
use crate::ui::copy_question::WHAT_STAYS;
use crate::ui::gate_question::{Asking, GateQuestion};
use crate::ui::settings_page::capitalized;

/// Where hosts can be allowed for good, for someone who has no `/settings` in front of them.
const HOSTS_IN_EVERY_SESSION: &str = "To allow them in every session of this project, start \
    halter in a terminal there and add them under Allowed hosts in /settings.";

/// How the questions of a session in `workspace`, whose links are followed already and whose
/// commands `sandbox` holds, are put to the editor's user, in the words of the terminal UI. `when_asked` and `certain_person` say who
/// answers them. An answer about the web search is kept in the policy file, as in the terminal.
pub(crate) fn questions(
    workspace: &Path,
    sandbox: SandboxSetting,
    when_asked: WhenAsked,
    certain_person: bool,
) -> Questions {
    let settings = Arc::new(PolicySettings::new(workspace, sandbox));
    Questions {
        when_asked,
        certain_person,
        words,
        answered: Box::new(move |question, decision| {
            let settings = Arc::clone(&settings);
            let choice = search_choice(question, decision);
            Box::pin(async move {
                let choice = choice?;
                let kept =
                    aside(move || keep_answer(settings.as_ref().as_ref(), &choice, &SystemClock));
                let not_kept = |_| "A bug in Halter kept your answer from being saved.".to_owned();
                Some(kept.await.unwrap_or_else(not_kept))
            })
        }),
    }
}

/// What the answer says about the web search, or none when the question was about something else.
fn search_choice(question: &Question, decision: Decision) -> Option<PolicyChange> {
    match question {
        Question::ToolCall { findings, .. } => findings
            .contains(&Finding::SearchNotChosen)
            .then_some(PolicyChange::Search(decision == Decision::Allowed)),
        Question::Command { .. }
        | Question::Keys { .. }
        | Question::Hosts { .. }
        | Question::Folder { .. } => None,
    }
}

/// The question in the words the terminal UI has for it.
fn words(asked: &AskedQuestion) -> QuestionWords {
    let question = GateQuestion::new(
        &asked.call_id,
        &asked.question,
        &asked.called_with,
        asked.job_ports.as_deref(),
        asked.boundary.as_deref(),
    );
    let question = if asked.jobs_run {
        question.while_jobs_run()
    } else {
        question
    };
    let (allow, refuse) = question.answers();
    let reach = match question.asking {
        Asking::Hosts => HOSTS_IN_EVERY_SESSION.to_owned(),
        // An editor offers two answers, so there is none that opens the folder.
        Asking::Copy => WHAT_STAYS.to_owned(),
        Asking::Command
        | Asking::Folder
        | Asking::Keys
        | Asking::ToolCall
        | Asking::Search
        | Asking::Address
        | Asking::Push
        | Asking::Install => question.reach,
    };
    let mut parts = vec![
        QuestionPart::Lines(question.command),
        QuestionPart::Sentences(question.finding),
        QuestionPart::Sentences(reach),
    ];
    let code = question.script_files.into_iter();
    parts.extend(code.map(QuestionPart::Sentences));
    QuestionWords {
        first_line: question.first_line,
        parts,
        allow: capitalized(allow),
        refuse: capitalized(refuse),
    }
}
