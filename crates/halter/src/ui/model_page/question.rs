//! The question before a conversation goes to a program on this machine for the first time.

use halter_core::profile::Profile;
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;

use crate::local_models::{Asks, OnThisMachine};
use crate::model_choices::{ModelChoice, Picked, PickedFor, is_one_model};
use crate::ui::gate_question::{SETTLE, settled};
use crate::ui::item_lines::plain;
use crate::ui::model_page::{Asked, Drawn};

/// The question about one model, while it stands on the page.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Question {
    /// What a yes goes on with, but for the server it is remembered for.
    picked: Picked,
    runs_on: String,
    here: OnThisMachine,
    /// Since when it is in sight.
    shown_at: Option<Timestamp>,
    /// Whether the last draw had room for all of it.
    whole_in_sight: bool,
}

impl Question {
    /// The question that `choice` needs answered first in a session that goes by the profile `now`,
    /// or before the first session. None when it needs none.
    pub(super) fn about(
        choice: &ModelChoice,
        now: Option<&Profile>,
        counts: PickedFor,
    ) -> Option<Question> {
        let model = &choice.profile.model;
        if now.is_some_and(|now| {
            is_one_model(model, &now.model)
                && crate::stored_keys::address(model) == crate::stored_keys::address(&now.model)
        }) {
            return None;
        }
        let here = choice.on_this_machine.clone()?;
        (here.asks != Asks::No).then(|| Question {
            picked: choice.picked(counts),
            runs_on: choice.runs_on.clone(),
            here,
            shown_at: None,
            whole_in_sight: false,
        })
    }

    pub(super) fn drawn_at(&mut self, now: Timestamp, whole_in_sight: bool) {
        // The user's time to read it starts anew once all of it can be read.
        if whole_in_sight && !self.whole_in_sight {
            self.shown_at = Some(now);
        }
        self.shown_at.get_or_insert(now);
        self.whole_in_sight = whole_in_sight;
    }

    pub(super) fn takes_key_at(&self, code: KeyCode, now: Timestamp) -> bool {
        code == KeyCode::Esc || settled(self.shown_at, SETTLE, now)
    }

    /// The answer to a yes.
    pub(super) fn yes(&self) -> Asked {
        if !self.whole_in_sight {
            return Asked::NotInSight;
        }
        let agreed = match &self.here.asks {
            Asks::Once(server) => Some(server.clone()),
            Asks::EachTime | Asks::No => None,
        };
        Asked::Use(Box::new(Picked {
            agreed,
            ..self.picked.clone()
        }))
    }

    pub(super) fn draw(&self, page: &mut Drawn) {
        let from = page.lines.len();
        page.title(&format!("Send this session to {}?", self.runs_on));
        for words in self.words() {
            page.sentence(&words);
            page.gap(1);
        }
        page.chosen = from..page.lines.len();
    }

    fn words(&self) -> Vec<String> {
        let port = self.here.port;
        let who = match self.here.program {
            Some(program) => format!("A program on port {port} says it is {program}."),
            None => format!(
                "A program on port {port} lists models, and Halter can't tell which program it is."
            ),
        };
        let mut words = vec![format!(
            "{who} Halter didn't start it and can't check it. It gets the whole conversation, with \
             the files and the command output in it."
        )];
        let id = plain(&self.picked.profile.model.id);
        match (self.here.leaves, self.here.program) {
            (Some(false), _) => {}
            (Some(true), program) => words.push(format!(
                "{id} runs on {}'s servers, so the conversation leaves this machine. Halter asks \
                 each time you change to such a model, and new sessions don't start with it.",
                program.unwrap_or("another company")
            )),
            (None, _) => words.push(
                "Halter can't tell whether it passes the conversation on to another machine."
                    .to_owned(),
            ),
        }
        if matches!(self.here.asks, Asks::Once(_)) {
            words.push("Halter remembers your yes for this server.".to_owned());
        }
        words
    }
}
