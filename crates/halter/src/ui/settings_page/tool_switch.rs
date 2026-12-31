//! The settings page's switch for one of Halter's own tools, which the open session can have or go
//! without.

use std::collections::BTreeMap;

use halter_core::policy::{Policy, PolicyChange};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::tool_word::ToolWord;

use super::joining::{ON_FROM_THE_NEXT_PROMPT, from_the_next_prompt};
use super::servers::{here_and_in_new_sessions, on_or_off};
use super::{InForce, OnReturn, Row, capitalized};
use crate::additions::Addition;
use crate::listed_servers::NEW_SESSIONS_ARE_OUTSIDE;

/// What the page needs to know of the tool.
pub(super) struct ToolSwitch {
    /// The name the model calls it by.
    pub(super) tool: &'static str,
    /// What a session without the tool is given when the user turns it on.
    pub(super) addition: Addition,
    /// The name of the row.
    pub(super) row: &'static str,
    /// What it brings, as in "proposed notes are on".
    pub(super) brings: &'static str,
    /// What the model does with it, as in "the model can propose notes".
    pub(super) lets: &'static str,
    /// What the row says of it.
    pub(super) about: String,
    /// Whether only sessions in Halter's sandbox get it.
    pub(super) needs_sandbox: bool,
    /// Why it can be turned on nowhere, as the end of a sentence, or none when it can.
    pub(super) cannot_be_on: Option<&'static str>,
    /// Whether the policy file has it on.
    pub(super) in_file: bool,
    /// Why the open session can't be given it, in a sentence, or none when it can.
    pub(super) why_not_here: Option<&'static str>,
    /// The change that turns it on or off in the policy file.
    pub(super) change: fn(bool) -> PolicyChange,
}

/// The word that lets the model of an open session call `tool` or keeps it from it, by its name.
pub(crate) fn words_for_a_tool(tool: &str, on: bool) -> BTreeMap<String, ToolWord> {
    let word = if on { ToolWord::Read } else { ToolWord::Off };
    [(tool.to_owned(), word)].into()
}

impl ToolSwitch {
    fn is_there(&self, in_force: &InForce) -> bool {
        in_force.tools.contains_key(self.tool)
    }

    /// Whether turning it on takes effect now, and not once the session is opened again, as for
    /// another advisor than the one it has.
    fn comes_on_now(&self, in_force: &InForce) -> bool {
        self.is_there(in_force) && !in_force.outdated.contains(&self.addition)
    }

    /// The switch. Return acts on the open session where that has the tool, and on new ones alone
    /// where it doesn't. Where new ones could not use it, it is turned on in this session alone.
    pub(super) fn settings_row(&self, policy: &Policy, in_force: &InForce) -> Row {
        let word = in_force.tools.get(self.tool);
        let here = word.is_some_and(|word| *word != ToolWord::Off);
        let in_file = self.in_file;
        let is_usable = !self.needs_sandbox || policy.sandbox != Some(SandboxSetting::Outside);
        let is_getting_it = in_force.is_getting(&self.addition) && !here;
        let turns_on = !(if word.is_some() {
            here || is_getting_it
        } else if self.why_not_here.is_none() && is_usable {
            is_getting_it
        } else {
            in_file
        });
        let not_for_new_ones = turns_on && !in_file && !is_usable;
        let blocked = if not_for_new_ones && !self.is_there(in_force) {
            Some(NEW_SESSIONS_ARE_OUTSIDE)
        } else {
            self.cannot_be_on.filter(|_| turns_on)
        };
        let mut about = vec![self.about.clone()];
        if let Some(why) = blocked {
            about.push(format!("It can't be turned on: {why}."));
        } else {
            if !is_usable && (in_file || turns_on) {
                about.push(format!(
                    "New sessions can't use it: {NEW_SESSIONS_ARE_OUTSIDE}."
                ));
            }
            about.push(self.effect(turns_on, in_force));
        }
        Row {
            name: self.row.to_owned(),
            value: if is_getting_it {
                ON_FROM_THE_NEXT_PROMPT
            } else {
                here_and_in_new_sessions(here, in_file, is_usable)
            }
            .to_owned(),
            more: Vec::new(),
            about,
            does: format!("turn {} {}", self.brings, on_or_off(turns_on)),
            then: if blocked.is_some() {
                OnReturn::Nothing
            } else if in_file == turns_on || not_for_new_ones {
                OnReturn::SwitchHere((self.change)(turns_on))
            } else {
                OnReturn::Change((self.change)(turns_on))
            },
            removes: None,
        }
    }

    /// What the switch does in the open session, and what it costs.
    pub(super) fn effect(&self, turns_on: bool, in_force: &InForce) -> String {
        let is_there = if turns_on {
            self.comes_on_now(in_force)
        } else {
            self.is_there(in_force)
        };
        let effect = match (turns_on, is_there) {
            (true, true) => {
                "Turning it on takes effect now and costs nothing. The tool is still in the prompt."
            }
            (true, false) => {
                let is_in_the_prompt = in_force.told_of.contains(self.tool);
                return self.why_not_here.map_or_else(
                    || from_the_next_prompt(is_in_the_prompt, in_force),
                    str::to_owned,
                );
            }
            (false, true) => {
                "Turning it off takes effect now and costs nothing. Halter refuses every call to \
                 the tool, which stays in the prompt so the cache still hits."
            }
            (false, false) => "This session goes on without it, and new sessions start without it.",
        };
        effect.to_owned()
    }

    /// What the page says once the policy file has it on or off, and the open session goes by
    /// `in_force`.
    pub(super) fn saved(&self, on: bool, in_force: &InForce) -> String {
        let lets = self.lets;
        let is_there = if on {
            self.comes_on_now(in_force)
        } else {
            self.is_there(in_force)
        };
        let now = match (on, is_there) {
            (true, true) => format!("The model can {lets} in this session and in new ones."),
            (true, false) => match self.why_not_here {
                Some(why) => format!("{} are on. {why}", capitalized(self.brings)),
                None => format!(
                    "The model can {lets} in new sessions, and in this one from the next prompt on."
                ),
            },
            (false, true) => format!(
                "The model can't {lets} in this session or in new ones. Other sessions that are \
                 open go on as they are."
            ),
            (false, false) => format!("New sessions start without {}.", self.brings),
        };
        format!("Saved to policy.toml. {now}")
    }

    /// What the page says once it is switched in the open session alone, since the policy file has
    /// it that way already.
    pub(super) fn switched_here(&self, on: bool, in_force: &InForce) -> String {
        let brings = capitalized(self.brings);
        match (self.is_there(in_force), on) {
            (true, false) => format!("{brings} are off in this session now."),
            (true, true) if self.comes_on_now(in_force) => {
                format!("{brings} are on in this session now.")
            }
            (true | false, true) => {
                format!("{brings} are on in this session from the next prompt on.")
            }
            (false, false) => format!("{brings} stay off in this session."),
        }
    }
}
