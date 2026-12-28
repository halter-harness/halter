//! Finding a tool call that the model wrote as text instead of making it.
//!
//! The shapes are the two that models were seen to write in public traces of other harnesses:
//! `{"name":"shell","args":{...}}`, alone or inside `<tool_call>`, and `<function=shell>` with its
//! parameters. The JSON often lacks a closing brace, so it is never parsed.

use crate::model::Block;

/// The names that models give the field of a call's input.
const INPUT_FIELDS: [&str; 4] = ["\"args\"", "\"arguments\"", "\"input\"", "\"parameters\""];

/// What a call with a bracket or a tag too few still ends with: its last bracket or tag, or the end
/// of a code block around it.
const LAST_CHARACTERS: [char; 4] = ['}', ']', '>', '`'];

/// Whether the text of a reply ends with a call to one of `tools`.
///
/// Only the end counts, and only a call that names a tool of the session. So an answer that
/// explains a call, or that shows other JSON, is an answer. A reply that also makes a call holds
/// none, since the work goes on after it.
pub(crate) fn holds_typed_call(blocks: &[Block], tools: &[&str]) -> bool {
    let mut text = String::new();
    for block in blocks {
        match block {
            Block::Text { text: more } => text.push_str(more),
            Block::ToolCall { .. } | Block::MalformedToolCall { .. } => return false,
        }
    }
    tools
        .iter()
        .any(|tool| ends_with_json_call(&text, tool) || ends_with_tagged_call(&text, tool))
}

/// Whether `text` ends with a JSON object that has the name of `tool` and an input right after it.
fn ends_with_json_call(text: &str, tool: &str) -> bool {
    let name = format!("\"{tool}\"");
    text.match_indices("\"name\"").any(|(at, field)| {
        let input = after_mark(&text[at + field.len()..], ":")
            .and_then(|rest| after_mark(rest, &name))
            .and_then(|rest| after_mark(rest, ","))
            .and_then(|rest| {
                INPUT_FIELDS
                    .iter()
                    .find_map(|field| after_mark(rest, field))
            })
            .and_then(|rest| after_mark(rest, ":"));
        input.is_some_and(|input| match after_object(input) {
            Some(rest) => only_closes(rest),
            None => input.trim_end().ends_with(LAST_CHARACTERS),
        })
    })
}

/// Whether `text` ends with a call to `tool` whose name and parameters are tags.
fn ends_with_tagged_call(text: &str, tool: &str) -> bool {
    let opening = format!("<function={tool}>");
    text.match_indices(&opening).any(|(at, _)| {
        let inside = text[at + opening.len()..].trim();
        match inside.rsplit_once("</function>") {
            Some((_, rest)) => only_closes(rest),
            None => inside.starts_with("<parameter=") && inside.ends_with(LAST_CHARACTERS),
        }
    })
}

/// What follows `mark` in `text`, when nothing but space comes before it.
fn after_mark<'a>(text: &'a str, mark: &str) -> Option<&'a str> {
    text.trim_start().strip_prefix(mark)
}

/// What follows the JSON object that `text` starts inside of, or none when it is never closed.
fn after_object(text: &str) -> Option<&str> {
    let mut open = 1;
    let mut in_string = false;
    let mut characters = text.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '"' => in_string = !in_string,
            '\\' => {
                characters.next();
            }
            '{' | '[' if !in_string => open += 1,
            '}' | ']' if !in_string => open -= 1,
            _ => {}
        }
        if open == 0 {
            return Some(&text[at + 1..]);
        }
    }
    None
}

/// Whether `text` holds nothing but closing brackets, closing tags and the end of a code block.
fn only_closes(text: &str) -> bool {
    let mut rest = text.trim();
    while !rest.is_empty() {
        let tag_name = rest.strip_prefix("</").and_then(|tag| tag.split_once('>'));
        let after = match tag_name {
            Some((name, after)) if !name.contains(char::is_whitespace) => Some(after),
            Some(_) | None => rest.strip_prefix(['}', ']', '`']),
        };
        let Some(after) = after else {
            return false;
        };
        rest = after.trim_start();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ends_with_a_call(text: &str) -> bool {
        let blocks = [Block::Text {
            text: text.to_owned(),
        }];
        holds_typed_call(&blocks, &["shell", "edit"])
    }

    #[test]
    fn a_call_in_each_shape_that_models_write_is_found() {
        for text in [
            r#"{"name":"shell","args":{"command":"ls"}}"#,
            // Words right before it, a call inside a call, and a brace too few.
            r#"Let me look.{"name":"shell","args":{"action":"run","args":{"command":"ls"}}"#,
            "<tool_call>\n{\"name\": \"edit\", \"arguments\": {\"path\": \"a.rs\"}}\n</tool_call>\n",
            "```json\n{ \"name\" : \"shell\" , \"parameters\" : {} }\n```",
            r#"[{"name": "shell", "input": {"command": "ls"}}]"#,
            "<tool_call>\n<function=shell>\n<parameter=command>\nls\n</parameter>\n</function>\n</tool_call>",
            // Without the tag that closes it.
            "<function=edit><parameter=path>a.rs</parameter>",
            // A brace inside a string closes nothing.
            r#"{"name":"shell","args":{"command":"echo \"}}\" }} > a"}}"#,
            // An object inside the input that closes before it.
            r#"{"name":"shell","args":{"env":{"A":"1"},"command":"ls"}}"#,
            // The first name belongs to something else.
            r#"{"name":"a"} {"type":"function","function":{"name":"shell","arguments":"{}"}}"#,
        ] {
            assert!(ends_with_a_call(text), "{text}");
        }
    }

    #[test]
    fn an_answer_that_shows_json_or_names_a_tool_is_no_call() {
        for text in [
            "",
            "Done. I ran the shell and the tests pass.",
            r#"The new config is {"name":"shell","version":"1.0"}"#,
            r#"The request to send is {"name":"deploy","args":{"to":"prod"}}"#,
            r#"The entry is now {"name":"shell","scripts":{"args":[]}}"#,
            "The parser takes <function=other>",
            // An example with an explanation after it is for the user.
            r#"A call looks like {"name":"shell","args":{"command":"ls"}} in the log."#,
            // A brace inside a string opens nothing.
            r#"I read {"name":"shell","args":{"command":"echo {"}} in `parse.rs`"#,
            "Models write <function=shell> there, so I handle it.",
            // So is one with something else at its end.
            "Models write `<function=shell>` there, so I handle it in `parse.rs`",
            "It reads <function=shell><parameter=command>ls</parameter></function> in `parse.rs`",
            "I handle {\"name\":\"shell\",\"args\":{\"command\":\"ls\"}} now:\n```rust\nfn parse() {}\n```",
            r#"{"name":"shell","args":{}} is read as {"tool":"shell"}"#,
            r#"{"name":"shell","args":{}} is a call, and so is </tool call>"#,
        ] {
            assert!(!ends_with_a_call(text), "{text}");
        }
    }

    #[test]
    fn a_call_split_over_two_blocks_is_found() {
        let blocks = [r#"{"name":"she"#, r#"ll","args":{}}"#].map(|text| Block::Text {
            text: text.to_owned(),
        });
        assert!(holds_typed_call(&blocks, &["shell"]));
        assert!(
            !holds_typed_call(&blocks, &[]),
            "without a tool there is no call"
        );
    }
}
