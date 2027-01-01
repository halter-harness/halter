//! The question about installing a program with Homebrew.

use halter_core::approval::Finding;
use halter_core::brew::{BREW_INSTALL, BrewInput};
use halter_core::unseen_characters::with_unseen_written_out;

use crate::ui::gate_question::{Asking, GateQuestion};

/// The first line, which says what Halter would do.
const INSTALLS: &str = "Halter wants to install a program on your machine with Homebrew:";

/// What an install can do that a command can't.
const OUTSIDE: &str = if cfg!(target_os = "linux") {
    "It runs outside the sandbox, as you. It can't read or change Halter's own folder."
} else {
    // Homebrew's own sandbox keeps a package from writing there, and lets it read.
    "It runs outside the sandbox, as you. A package can read Halter's own folder, with the records of \
     your sessions, and can't change it."
};

/// What a yes covers.
const THIS_ONE: &str = "A yes is for this install alone. A rewind does not take it back.";

/// The question about the call `call_id` to the tool `name`, or none when it is about another tool.
/// `input` is what the model gives it, as JSON.
pub(crate) fn install_question(
    call_id: &str,
    name: &str,
    findings: &[Finding],
    input: &str,
) -> Option<GateQuestion> {
    if name != BREW_INSTALL {
        return None;
    }
    let BrewInput { formula } = serde_json::from_str(input).ok()?;
    let line = |text: &str| with_unseen_written_out(text).replace('\n', "\\n");
    let asked = line(&format!("brew install {formula}"));
    let plan = findings.iter().find_map(|finding| match finding {
        Finding::Installs { plan } => Some(plan),
        _ => None,
    });
    let rows = plan
        .into_iter()
        .flatten()
        .map(|row| format!("  {}", line(row)));
    let rows: Vec<String> = [asked.clone()].into_iter().chain(rows).collect();
    Some(GateQuestion {
        call_id: call_id.to_owned(),
        asking: Asking::Install,
        first_line: INSTALLS.to_owned(),
        short: asked,
        command: rows.join("\n"),
        hanging: 2,
        finding: OUTSIDE.to_owned(),
        reach: THIS_ONE.to_owned(),
        script_files: Vec::new(),
        files: Vec::new(),
        opens: None,
        command_top: 0,
        shown_at: None,
        seen_all: false,
        scrolls: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_shows_the_whole_plan_with_nothing_hidden() {
        let input = r#"{"formula": "ripgrep"}"#;
        let plan = ["Would install 1 formula:", "ripgrep\u{202e} 15.1.0"].map(str::to_owned);
        let findings = [Finding::Installs { plan: plan.into() }];
        let question = install_question("call_1", BREW_INSTALL, &findings, input).unwrap();
        assert_eq!(
            question.command,
            "brew install ripgrep\n  Would install 1 formula:\n  ripgrep\\u{202e} 15.1.0"
        );
        assert_eq!(question.answers(), ("install it", "don't install it"));
        assert_eq!(
            install_question("call_1", "made__up", &findings, input),
            None
        );
    }
}
