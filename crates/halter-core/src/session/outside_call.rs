//! Decides whether a command may run again outside the sandbox.

use super::Session;
use crate::approval::Finding;
use crate::call_gate::{CallGate, Earlier, GateStep};
use crate::clock::Clock;
use crate::event::ToolStatus;
use crate::listed_keys::ListedKeys;
use crate::model::ModelClient;
use crate::run_outside::{
    OutsideInput, REFUSED_NOT_IN_BYPASS, REFUSED_NOT_TRIED, REFUSED_OTHER_VALUE,
    REFUSED_UNREADABLE, RUN_OUTSIDE, has_just_failed, variable_of_the_sandbox,
};
use crate::sandbox_setting::SandboxSetting;
use crate::when_asked::WhenAsked;

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// The status and the text of the result of a call to run what `input` says outside the sandbox when
    /// it may not run there, or none when it may.
    pub(super) fn refused_outside(
        &self,
        input: &serde_json::Value,
    ) -> Option<(ToolStatus, String)> {
        let asked = match OutsideInput::read(input) {
            Ok(asked) => asked,
            Err(problem) => {
                let text = format!("the input does not fit the {RUN_OUTSIDE} tool: {problem}");
                return Some((ToolStatus::Rejected, text));
            }
        };
        let refused = |text: &str| Some((ToolStatus::RefusedByBoundary, text.to_owned()));
        if self.when_asked() != WhenAsked::Bypass {
            return refused(REFUSED_NOT_IN_BYPASS);
        }
        match self.gate_outside(&asked.command) {
            GateStep::Refuse(text) => return refused(&text),
            GateStep::Ask(findings)
                if findings
                    .iter()
                    .any(|finding| matches!(finding, Finding::Unreadable { .. })) =>
            {
                return refused(REFUSED_UNREADABLE);
            }
            GateStep::Ask(_) | GateStep::Run => {}
        }
        if let Some(name) = variable_of_the_sandbox(&asked.command) {
            return refused(&REFUSED_OTHER_VALUE.replace("{name}", name));
        }
        if has_just_failed(&self.log.lines, &asked.command) {
            None
        } else {
            refused(REFUSED_NOT_TRIED)
        }
    }

    /// What a call to run what `input` says outside the sandbox needs an answer for: that it runs there,
    /// and what the gate finds in its command.
    pub(super) fn findings_outside(&self, input: &serde_json::Value) -> Vec<Finding> {
        let mut findings = vec![Finding::RunsOutside];
        if let Ok(asked) = OutsideInput::read(input)
            && let GateStep::Ask(more) = self.gate_outside(&asked.command)
        {
            findings.extend(more);
        }
        findings
    }

    /// What the gate makes of `command` where no sandbox holds it.
    fn gate_outside(&self, command: &str) -> GateStep {
        let gate = CallGate {
            sandbox: SandboxSetting::Outside,
            ..self.gate_now()
        };
        gate.check(
            command,
            &ListedKeys::default(),
            &Earlier::of(&self.log.lines),
        )
    }
}
