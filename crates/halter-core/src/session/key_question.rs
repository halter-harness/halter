//! The question whether this session's commands may have a credential, asked before its first use where
//! a reviewer answers what comes after.

use super::{Answer, AskedAbout, Session, SessionError, Shown};
use crate::approval::{DecidedBy, Decision, Finding, Question};
use crate::clock::Clock;
use crate::first_key_use::{REFUSED_KEY, first_used, just_refused};
use crate::model::ModelClient;
use crate::person_at::PersonAt;
use crate::reviewer::Fallback;
use crate::when_asked::WhenAsked;

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Asks the person about each credential among `findings` that no command of this session was given
    /// before, or returns none when nothing is new. Only in the mode `allow`, since a person who
    /// answers every question sees the credential in the question about the command. A refused call gets
    /// its result here.
    pub(super) async fn ask_about_first_use(
        &mut self,
        call_id: &str,
        input: &serde_json::Value,
        findings: &[Finding],
    ) -> Result<Option<Answer>, SessionError> {
        if first_used(&self.log.lines, findings).is_empty() {
            return Ok(None);
        }
        // What the user wrote or switched to by now counts.
        self.write_arrived().await?;
        if !self.is_in_allow_mode() {
            return Ok(None);
        }
        let names = first_used(&self.log.lines, findings);
        let refused = just_refused(&self.log.lines, &names);
        if !refused.is_empty() {
            let text = REFUSED_KEY.replace("{names}", &refused.join(", "));
            self.refuse(call_id, text).await?;
            return Ok(Some(Answer::Refused(None)));
        }
        let asked = Shown {
            findings: grants_of(&names),
            script_files: Vec::new(),
        };
        if !self
            .write_question(call_id, input, Question::Keys { names })
            .await?
        {
            return Ok(Some(Answer::Refused(None)));
        }
        let asked_at = self.clock.now();
        let spent = self.prompt_time();
        let decided = self.answer_about_keys(call_id, &asked.findings).await?;
        let waited = self.since(asked_at);
        self.go_on_from_prompt_time(spent);
        self.decide(call_id, AskedAbout::Command, asked, decided, waited)
            .await
            .map(Some)
    }

    /// The person's answer about the credentials in `findings`. The reviewer is never asked. The user of
    /// an editor is, though it gets no other question while a reviewer answers.
    pub(super) async fn answer_about_keys(
        &mut self,
        call_id: &str,
        findings: &[Finding],
    ) -> Result<(Decision, DecidedBy), SessionError> {
        let in_an_editor = matches!(
            self.person,
            PersonAt::Editor(_) | PersonAt::PerhapsEditor(_)
        );
        if self.when_asked() == WhenAsked::Ask
            || (in_an_editor && self.fallback() == Some(Fallback::Refuse))
        {
            return self.wait_for_person(call_id).await;
        }
        self.fallback_answer(call_id, findings).await
    }
}

/// The findings that a question about the credentials `names` stands for.
pub(crate) fn grants_of(names: &[String]) -> Vec<Finding> {
    names
        .iter()
        .map(|name| Finding::Grant { name: name.clone() })
        .collect()
}
