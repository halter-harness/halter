//! The check that every tool call in a reply can be answered on its own.

use std::collections::HashSet;

use halter_core::model::{Block, ModelFailure};

/// Refuses a reply whose calls could not be told apart: one with no id or no tool name, or two
/// that share an id. Each result goes back under its call's id, and resuming a session pairs
/// results with calls by id, so neither can be guessed. Halter never makes up an id, since the
/// server would not know it.
pub(crate) fn check_tool_calls(blocks: &[Block]) -> Result<(), ModelFailure> {
    let mut seen = HashSet::new();
    let calls = blocks.iter().filter_map(|block| match block {
        Block::ToolCall { id, name, .. } | Block::MalformedToolCall { id, name, .. } => {
            Some((id, name))
        }
        Block::Text { .. } => None,
    });
    for (position, (id, name)) in (1..).zip(calls) {
        let problem = if id.is_empty() {
            format!("tool call {position} has no id")
        } else if name.is_empty() {
            format!("tool call {id:?} names no tool")
        } else if !seen.insert(id.as_str()) {
            format!("two tool calls share the id {id:?}")
        } else {
            continue;
        };
        return Err(ModelFailure::BadReply { message: problem });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, name: &str) -> Block {
        Block::ToolCall {
            id: id.to_owned(),
            name: name.to_owned(),
            input: json!({}),
        }
    }

    fn malformed(id: &str) -> Block {
        Block::MalformedToolCall {
            id: id.to_owned(),
            name: "shell".to_owned(),
            arguments: "{".to_owned(),
            error: "EOF".to_owned(),
        }
    }

    fn refused(message: &str) -> Result<(), ModelFailure> {
        Err(ModelFailure::BadReply {
            message: message.to_owned(),
        })
    }

    #[test]
    fn calls_with_their_own_ids_and_names_pass() {
        let text = Block::Text {
            text: "x".to_owned(),
        };
        assert_eq!(
            check_tool_calls(&[text, call("a", "shell"), malformed("b")]),
            Ok(())
        );
    }

    #[test]
    fn a_call_with_no_id_or_no_name_is_refused() {
        assert_eq!(
            check_tool_calls(&[call("", "shell")]),
            refused("tool call 1 has no id")
        );
        assert_eq!(
            check_tool_calls(&[call("a", "shell"), malformed("")]),
            refused("tool call 2 has no id")
        );
        assert_eq!(
            check_tool_calls(&[call("a", "")]),
            refused("tool call \"a\" names no tool")
        );
    }

    #[test]
    fn two_calls_with_one_id_are_refused_whatever_their_kind() {
        assert_eq!(
            check_tool_calls(&[call("a", "shell"), malformed("a")]),
            refused("two tool calls share the id \"a\"")
        );
    }
}
