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
    /// What its calls cost in US dollars, or none when that isn't known.
    pub cost_usd: Option<f64>,
}

/// What each model that answered in the session of `lines` cost, the reviewer model and the
/// helpers' models included. The costs add up to the session's.
pub(super) fn model_costs(lines: &[Line]) -> Vec<ModelCost> {
    let mut costs: Vec<(&str, RunningCost, bool)> = Vec::new();
    let mut in_force = "";
    let mut helpers = BTreeMap::new();
    for line in lines {
        let (model, has_answered) = match &line.entry {
            Entry::SessionStarted(manifest) => {
                in_force = &manifest.profile.model.id;
                continue;
            }
            Entry::SessionChanged(change) => {
                if let Some(profile) = &change.profile {
                    in_force = &profile.settings.model.id;
                }
                continue;
            }
            Entry::AssistantMessage { .. } => (in_force, true),
            Entry::ModelCallFailed { usage, .. } | Entry::ModelCallStopped { usage, .. } => {
                (in_force, usage.is_some())
            }
            Entry::NotesWritten { model, usage, .. } => (model.as_str(), usage.is_some()),
            Entry::ApprovalReviewed { model, .. } => (model.as_str(), true),
            Entry::HelperStarted { helper, model, .. } => {
                helpers.insert(*helper, model.as_str());
                continue;
            }
            Entry::HelperEnded { helper, used, .. } => {
                let model = helpers.get(helper).copied().unwrap_or(in_force);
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
        .map(|(model, cost, _)| ModelCost {
            model: model.to_owned(),
            cost_usd: cost.usd(false),
        })
        .collect()
}
