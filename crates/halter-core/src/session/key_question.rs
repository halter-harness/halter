//! The question whether this session's commands may have a credential, asked before its first use where
//! a reviewer answers what comes after.

use super::{Answer, AskedAbout, Session, SessionError, Shown};
use crate::approval::{DecidedBy, Decision, Finding};
use crate::clock::Clock;
use crate::first_key_use::{KeyUse, REFUSED_KEY, first_used, just_refused, question_about};
use crate::model::ModelClient;
use crate::person_at::PersonAt;
use crate::reviewer::Fallback;
use crate::when_asked::WhenAsked;

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Asks the person about each credential among `findings` that no command of this session was given
    /// before, or returns none when nothing is new. A refused call gets its result here.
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
        let keys = self.keys_to_ask_about(findings);
        if keys.is_empty() {
            return Ok(None);
        }
        let refused = just_refused(&self.log.lines, &keys);
        if !refused.is_empty() {
            let text = REFUSED_KEY.replace("{names}", &refused.join(", "));
            self.refuse(call_id, text).await?;
            return Ok(Some(Answer::Refused(None)));
        }
        let asked = Shown {
            findings: keys.iter().map(KeyUse::finding).collect(),
            script_files: Vec::new(),
        };
        if !self
            .write_question(call_id, input, question_about(&keys))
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

    /// The credentials among `findings` that the person is asked about on their own. Only while a
    /// reviewer answers, since a person who answers every question sees the credential in the question
    /// about the command. The older setting that names the reviewer leaves the credentials to it,
    /// except one whose server only the model named.
    pub(super) fn keys_to_ask_about(&self, findings: &[Finding]) -> Vec<KeyUse> {
        if self.when_asked() != WhenAsked::Review {
            return Vec::new();
        }
        let mut keys = first_used(&self.log.lines, findings);
        if !self.is_in_allow_mode() {
            keys.retain(|key| self.gate.only_the_model_names_servers_of(&key.name));
        }
        keys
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
