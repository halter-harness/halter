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
