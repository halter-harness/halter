//! The system prompt, compiled into the binary so every session a build starts gets the same text.

use crate::manifest::PromptCopy;
use crate::sha256::sha256_hex;

/// The prompt's text. It names no folder, date or machine, so it is the same for every session.
const TEXT: &str = include_str!("prompt/system.md");

/// Raised with every change to the text. A test pins the hash of each version, so the text cannot
/// change without it.
const VERSION: u32 = 1;

/// The system prompt with its version and hash, as line 0 stores it.
pub(crate) fn system_prompt() -> PromptCopy {
    PromptCopy {
        version: VERSION,
        sha256: sha256_hex(TEXT.as_bytes()),
        text: TEXT.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CLEARED_LINE;
    use crate::project_instructions::{
        INSTRUCTIONS_CLOSE, INSTRUCTIONS_CUT_NOTE, INSTRUCTIONS_OPEN,
    };
    use crate::tool::shell::{
        DISK_NEARLY_FULL_REASON, DISK_TOO_SLOW_REASON, LEFT_OUT_NOT_SAVED_LINE,
        LEFT_OUT_PART_SAVED_LINE, LEFT_OUT_SAVED_LINE, SESSION_LIMIT_REASON,
    };
    use crate::tool::tool_specs;

    /// The changelog of the prompt, the tool specs and the left-out lines, newest entry first.
    const CHANGELOG: &str = include_str!("prompt/CHANGELOG.md");

    /// The fixed texts the changelog tracks, by the name it gives each, as bytes.
    fn fixed_texts() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("System prompt", TEXT.as_bytes().to_vec()),
            (
                "Tool specs",
                serde_json::to_vec(&tool_specs()).expect("the specs convert to JSON"),
            ),
            (
                "Line for output saved whole",
                LEFT_OUT_SAVED_LINE.as_bytes().to_vec(),
            ),
            (
                "Line for output saved in part",
                LEFT_OUT_PART_SAVED_LINE.as_bytes().to_vec(),
            ),
            (
                "Line for output not saved",
                LEFT_OUT_NOT_SAVED_LINE.as_bytes().to_vec(),
            ),
            (
                "Reason for a full outputs folder",
                SESSION_LIMIT_REASON.as_bytes().to_vec(),
            ),
            (
                "Reason for a nearly full disk",
                DISK_NEARLY_FULL_REASON.as_bytes().to_vec(),
            ),
            (
                "Reason for a slow disk",
                DISK_TOO_SLOW_REASON.as_bytes().to_vec(),
            ),
            (
                "Opening line of the project instructions",
                INSTRUCTIONS_OPEN.as_bytes().to_vec(),
            ),
            (
                "Closing line of the project instructions",
                INSTRUCTIONS_CLOSE.as_bytes().to_vec(),
            ),
            (
                "Note for cut project instructions",
                INSTRUCTIONS_CUT_NOTE.as_bytes().to_vec(),
            ),
            ("Line for cleared output", CLEARED_LINE.as_bytes().to_vec()),
        ]
    }

    /// The top entry's heading and its table rows as name, bytes and hash. The tokens column
    /// depends on the model and is filled in by hand, so it is not checked.
    fn top_entry() -> (String, Vec<(String, String, String)>) {
        let mut lines = CHANGELOG
            .lines()
            .skip_while(|line| !line.starts_with("## "));
        let heading = lines.next().expect("the changelog has an entry").to_owned();
        let rows = lines
            .take_while(|line| !line.starts_with("## "))
            .filter(|line| line.starts_with("| ") && !line.starts_with("| Text "))
            .map(|line| {
                let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
                assert_eq!(cells.len(), 4, "a row has four cells: {line}");
                (
                    cells[0].to_owned(),
                    cells[1].to_owned(),
                    cells[3].to_owned(),
                )
            })
            .collect();
        (heading, rows)
    }

    // A change to a tracked text that the changelog does not record would make experiments
    // compare prompts nobody can tell apart, so the top entry has to match the code.
    #[test]
    fn the_changelog_top_entry_matches_the_tracked_texts() {
        let (heading, rows) = top_entry();
        assert!(
            heading.ends_with(&format!("system prompt version {VERSION}")),
            "the top entry names the prompt's version: {heading}"
        );
        let expected: Vec<(String, String, String)> = fixed_texts()
            .into_iter()
            .map(|(name, bytes)| (name.to_owned(), bytes.len().to_string(), sha256_hex(&bytes)))
            .collect();
        assert_eq!(rows, expected);
    }

    // The budget for the fixed part of every request. Raising a limit is a decision, made here.
    #[test]
    fn the_system_prompt_and_the_tool_specs_stay_within_their_limits() {
        let texts = fixed_texts();
        assert!(
            texts[0].1.len() <= 2 * 1024,
            "system prompt is {} bytes",
            texts[0].1.len()
        );
        assert!(
            texts[1].1.len() <= 4 * 1024,
            "tool specs are {} bytes",
            texts[1].1.len()
        );
    }

    // A changed prompt changes what the model does, and experiments compare prompts by version.
    // When the text changes, raise VERSION and put the new hash here.
    #[test]
    fn the_text_of_each_version_is_pinned() {
        let prompt = system_prompt();
        assert_eq!(prompt.version, 1);
        assert_eq!(
            prompt.sha256,
            "f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c"
        );
    }
}
