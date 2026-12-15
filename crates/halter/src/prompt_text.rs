//! The prompt a command was given, read from standard input when it is "-".

use std::io::Read;

use crate::exit::Outcome;

/// The prompt as given, or standard input when it is "-". An empty prompt is refused before it
/// costs a model call.
pub(crate) fn read_prompt(given: &str) -> Result<String, Outcome> {
    let mut prompt = given.to_owned();
    if given == "-" {
        prompt.clear();
        std::io::stdin()
            .read_to_string(&mut prompt)
            .map_err(|error| Outcome::CannotRun(format!("cannot read the prompt: {error}")))?;
    }
    if prompt.trim().is_empty() {
        return Err(Outcome::CannotRun("the prompt is empty".to_owned()));
    }
    Ok(prompt)
}
