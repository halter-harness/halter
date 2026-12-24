//! A question of the session as the editor puts it to its user, and what an answer means.

use agent_client_protocol::v1::schema::{
    PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    SessionId, ToolCallUpdate, ToolCallUpdateFields,
};
use halter_core::approval::{Decision, Question};
use halter_core::boundary::Boundary;

use crate::markdown::{as_text, as_written};

/// The id of the answer that allows what is asked about.
const ALLOW: &str = "allow";

/// The id of the answer that refuses it.
const REFUSE: &str = "refuse";

/// A question that waits for the user, with what it takes to put it into words.
#[derive(Debug, Clone, PartialEq)]
pub struct AskedQuestion {
    /// The call it is about, by the id the model gave it.
    pub call_id: String,
    /// What is asked.
    pub question: Question,
    /// The command of the call, or for another tool than the shell its input as JSON.
    pub called_with: String,
    /// The ports that the call has a new background job serve, or none when it starts no job.
    pub job_ports: Option<Vec<u16>>,
    /// Whether background jobs run, which stand still while a question about a command is open.
    pub jobs_run: bool,
    /// What the session's commands can reach.
    pub boundary: Option<Box<Boundary>>,
    /// The call's id in the editor.
    pub(crate) shown_id: String,
}

/// A question in the words the user reads. None of them is Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionWords {
    /// What Halter stopped, in a sentence.
    pub first_line: String,
    /// What follows it, one under another.
    pub parts: Vec<QuestionPart>,
    /// What the answer that allows it does, in a few words.
    pub allow: String,
    /// What the answer that refuses it does, in a few words.
    pub refuse: String,
}

/// A part of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionPart {
    /// Sentences.
    Sentences(String),
    /// Lines to show as they are, such as a command.
    Lines(String),
}

/// The request that has the editor ask its user in `words`. It offers two answers. The protocol
/// has two more, for an answer that holds from then on, and an editor may give those by itself.
pub(crate) fn permission_request(
    session: SessionId,
    asked: &AskedQuestion,
    words: &QuestionWords,
) -> RequestPermissionRequest {
    let mut text = format!("**{}**", as_text(&words.first_line));
    for part in &words.parts {
        text.push_str("\n\n");
        text.push_str(&match part {
            QuestionPart::Sentences(sentences) => as_text(sentences),
            QuestionPart::Lines(lines) => as_written(lines),
        });
    }
    let call = ToolCallUpdate::new(
        asked.shown_id.clone(),
        ToolCallUpdateFields::new().content(vec![text.into()]),
    );
    let options = vec![
        PermissionOption::new(ALLOW, words.allow.clone(), PermissionOptionKind::AllowOnce),
        PermissionOption::new(
            REFUSE,
            words.refuse.clone(),
            PermissionOptionKind::RejectOnce,
        ),
    ];
    RequestPermissionRequest::new(session, call, options)
}

/// The answer the user picked of the two they were offered. An editor that sends anything else
/// has not shown what its user wants, so the call is not made.
pub(crate) fn picked(outcome: &RequestPermissionOutcome) -> Option<Decision> {
    let RequestPermissionOutcome::Selected(chosen) = outcome else {
        return None;
    };
    match &*chosen.option_id.0 {
        ALLOW => Some(Decision::Allowed),
        REFUSE => Some(Decision::Refused),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use agent_client_protocol::v1::schema::SelectedPermissionOutcome;
    use serde_json::json;

    use super::*;

    #[test]
    fn the_editor_offers_two_answers_and_nothing_in_the_words_is_read_as_markdown() {
        let asked = AskedQuestion {
            call_id: "call_1".to_owned(),
            question: Question::Hosts { hosts: Vec::new() },
            called_with: String::new(),
            job_ports: None,
            jobs_run: false,
            boundary: None,
            shown_id: "1.1.call_1".to_owned(),
        };
        let words = QuestionWords {
            first_line: "Halter stopped it:".to_owned(),
            parts: vec![
                QuestionPart::Lines("echo ```\n# done".to_owned()),
                QuestionPart::Sentences("It runs *.sh from [here](x).".to_owned()),
            ],
            allow: "Run it".to_owned(),
            refuse: "Don't".to_owned(),
        };
        let request = permission_request(SessionId::new("s1"), &asked, &words);
        let sent = serde_json::to_value(request).unwrap();
        assert_eq!(
            sent["options"],
            json!([
                {"optionId": "allow", "name": "Run it", "kind": "allow_once"},
                {"optionId": "refuse", "name": "Don't", "kind": "reject_once"},
            ])
        );
        assert_eq!(sent["toolCall"]["toolCallId"], "1.1.call_1");
        assert_eq!(
            sent["toolCall"]["content"][0]["content"]["text"],
            "**Halter stopped it:**\n\n````\necho ```\n# done\n````\n\n\
             It runs \\*.sh from \\[here\\](x)."
        );
    }

    #[test]
    fn only_the_two_offered_answers_are_what_the_user_picked() {
        let chosen = |id: &'static str| {
            RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(id))
        };
        assert_eq!(picked(&chosen("allow")), Some(Decision::Allowed));
        assert_eq!(picked(&chosen("refuse")), Some(Decision::Refused));
        assert_eq!(picked(&chosen("allow_always")), None);
        assert_eq!(picked(&RequestPermissionOutcome::Cancelled), None);
    }
}
