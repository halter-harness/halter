//! Finding a tool call that the model wrote as text instead of making it.
//!
//! The shapes are the two that models were seen to write in public traces of other harnesses:
//! `{"name":"shell","args":{...}}`, alone or inside `<tool_call>`, and `<function=shell>`. The JSON
//! often lacks a closing brace, so it is never parsed.

use crate::model::Block;

/// The names that models give the field of a call's input.
const INPUT_FIELDS: [&str; 4] = ["\"args\"", "\"arguments\"", "\"input\"", "\"parameters\""];

/// How a typed call ends: with its last bracket or tag, or with the end of a code block around it.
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
    text.trim_end().ends_with(LAST_CHARACTERS)
        && tools
            .iter()
            .any(|tool| text.contains(&format!("<function={tool}>")) || has_json_call(&text, tool))
}

/// Whether `text` has a JSON object with the name of `tool` and an input right after it.
fn has_json_call(text: &str, tool: &str) -> bool {
    let name = format!("\"{tool}\"");
    text.split("\"name\"").skip(1).any(|after| {
        let input = after_mark(after, ":")
            .and_then(|rest| after_mark(rest, &name))
            .and_then(|rest| after_mark(rest, ","));
        input.is_some_and(|rest| {
            INPUT_FIELDS.iter().any(|field| {
                after_mark(rest, field).is_some_and(|rest| after_mark(rest, ":").is_some())
            })
        })
    })
}

/// What follows `mark` in `text`, when nothing but space comes before it.
fn after_mark<'a>(text: &'a str, mark: &str) -> Option<&'a str> {
    text.trim_start().strip_prefix(mark)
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
            "Models write <function=shell> there, so I handle it.",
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
