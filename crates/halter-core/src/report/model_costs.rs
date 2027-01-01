//! What each model of a session cost.

use std::collections::BTreeMap;

use crate::event::{Entry, Line};
use crate::model::Usage;
use crate::totals::RunningCost;

/// What one model cost.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelCost {
    /// The name its profile gives it.
    pub model: String,
    /// The saved account named by the profile, when the record identifies it.
    pub account: Option<String>,
    /// What its calls cost in US dollars, or none when that isn't known.
    pub cost_usd: Option<f64>,
}

type ModelAccount<'a> = (&'a str, Option<&'a str>);

/// What each model that answered in the session of `lines` cost, the reviewer model and the
/// helpers' models included. The costs add up to the session's.
pub(super) fn model_costs(lines: &[Line]) -> Vec<ModelCost> {
    let mut costs: Vec<(ModelAccount<'_>, RunningCost, bool)> = Vec::new();
    let mut in_force = ("", None);
    let mut helpers = BTreeMap::new();
    for line in lines {
        let (model, has_answered) = match &line.entry {
            Entry::SessionStarted(manifest) => {
                in_force = (
                    &manifest.profile.model.id,
                    manifest.profile.model.key.as_deref(),
                );
                continue;
            }
            Entry::SessionChanged(change) => {
                if let Some(profile) = &change.profile {
                    in_force = (
                        &profile.settings.model.id,
                        profile.settings.model.key.as_deref(),
                    );
                }
                continue;
            }
            Entry::AssistantMessage { .. } => (in_force, true),
            Entry::ModelCallFailed { usage, .. }
            | Entry::ModelCallStopped { usage, .. }
            | Entry::PartTitled { usage, .. } => (in_force, usage.is_some()),
            Entry::NotesWritten { model, usage, .. } => ((model.as_str(), None), usage.is_some()),
            Entry::ApprovalReviewed { model, .. } => ((model.as_str(), None), true),
            Entry::HelperStarted { helper, model, .. } => {
                helpers.insert(*helper, model.as_str());
                continue;
            }
            Entry::HelperEnded { helper, used, .. } => {
                let model = helpers
                    .get(helper)
                    .copied()
                    .map_or(in_force, |model| (model, None));
                (model, used.turns > 0 || used.usage != Usage::default())
            }
            _ => continue,
        };
        let at = costs.iter().position(|(name, ..)| *name == model);
        let at = at.unwrap_or_else(|| {
            costs.push((model, RunningCost::default(), false));
            costs.len() - 1
        });
        let (_, cost, answered) = &mut costs[at];
        cost.take_in(&line.entry);
        *answered |= has_answered;
    }
    let answered = costs.into_iter().filter(|(.., answered)| *answered);
    answered
        .map(|((model, account), cost, _)| ModelCost {
            model: model.to_owned(),
            account: account.map(str::to_owned),
            cost_usd: cost.usd(false),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_title_counts_for_the_account_that_the_session_uses() {
        let first = include_str!("../../tests/fixtures/long_run_record.jsonl").lines();
        let mut started: Value = serde_json::from_str(first.clone().next().unwrap()).unwrap();
        started["profile"]["model"]["key"] = json!("work");
        let model = started["profile"]["model"]["id"].clone();
        let usage = json!({"input_tokens": 10, "cache_read_tokens": 0,
            "cache_write_tokens": 0, "output_tokens": 5});
        let titled = json!({"seq": 2, "parent": 1, "ts": started["ts"],
            "type": "part_titled", "model": model, "through_seq": 0, "title": "Mend the dates",
            "so_far": "", "usage": usage, "cost_usd": 0.5, "failure": null});
        let answered = json!({"seq": 1, "parent": 0, "ts": started["ts"],
            "type": "assistant_message", "turn": 1, "stop": "end_turn", "blocks": [],
            "usage": usage, "cost_usd": 0.25, "model": model,
            "provider_content": {"provider": "openai-compatible", "message": {}}});
        let lines = [started, answered, titled].map(|line| serde_json::from_value(line).unwrap());

        let [cost] = <[_; 1]>::try_from(model_costs(&lines)).unwrap();

        assert_eq!(cost.account.as_deref(), Some("work"));
        assert_eq!(cost.cost_usd, Some(0.75));
    }
}
