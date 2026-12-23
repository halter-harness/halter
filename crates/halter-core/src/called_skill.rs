//! A skill that the user calls by name, sent with the words of that prompt.

use crate::attached_files::tag_not_closed_in;
use crate::skills::SKILLS_VARIABLE;

/// The name of the tag around the skill's text, which is not the user's own words.
const TAG: &str = "called_skill";

/// The start of the line above the skill's text, which goes on with where its folder is.
pub(crate) const CALLED_LINE: &str =
    "The user asks you to follow this skill. The paths in it are relative to its folder,";

/// The text of a prompt in which the user called the skill `name`: their `words`, then the
/// skill's `instructions`, which are its whole `SKILL.md`. A model that is only told of a skill
/// skips it in a fair share of tasks, so its text comes with the words.
///
/// Nothing of the skill comes before the opening tag except the name in it, so `own_words` finds
/// the user's words whatever the skill says. A skill that holds a closing tag ends nothing early:
/// the tag then gets a number that the skill does not hold.
#[must_use]
pub fn with_skill(words: &str, name: &str, instructions: &str) -> String {
    let tag = tag_not_closed_in(TAG, instructions);
    let instructions = instructions.trim_end();
    format!(
        "{words}\n\n<{tag} name=\"{name}\">\n{CALLED_LINE} ${SKILLS_VARIABLE}/{name}.\n\n\
         {instructions}\n</{tag}>"
    )
}

/// The words the user typed when they called a skill in the prompt `text`, or none when it has
/// nothing of the form `with_skill` writes.
pub(crate) fn words_of_a_call(text: &str) -> Option<&str> {
    let opening = format!("\n\n<{TAG}");
    text.match_indices(&opening).find_map(|(start, _)| {
        let numbered = &text[start + opening.len()..];
        let rest = numbered.trim_start_matches(|c: char| c == '_' || c.is_ascii_digit());
        // The name ends at the next quote. A search for the whole end of the tag would go to the
        // end of the text for each tag that was never closed, and would take one in the user's
        // words for the real one further down.
        let (_, after_the_name) = rest.strip_prefix(" name=\"")?.split_once('"')?;
        let inside = after_the_name.strip_prefix(">\n")?;
        inside.starts_with(CALLED_LINE).then(|| &text[..start])
    })
}
