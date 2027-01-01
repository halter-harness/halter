//! Names where the first text from outside came from that a session read.

use std::path::Path;

use halter_core::event::{CalledServer, Entry, Line};
use halter_core::message_file::MessageFile;
use halter_core::tool_findings::has_outside_text;
use halter_core::view_tool::VIEW;
use halter_core::web_tools::WebTool;
use serde_json::Value;
use url::Url;

/// Where the first text from outside came from that the session of `lines` read, as it stands after
/// "has read", or none when it read none.
pub(crate) fn outside_source(lines: &[Line]) -> Option<String> {
    // Calls run one at a time, so a result is that of the call started last.
    let mut started = None;
    for line in lines {
        if let Entry::ToolCallStarted {
            name,
            input,
            server,
            ..
        } = &line.entry
        {
            started = Some((name.as_str(), &**input, server.as_ref()));
        }
        if !has_outside_text(std::slice::from_ref(line)) {
            continue;
        }
        let source = match &line.entry {
            Entry::ToolCallFinished { .. } => {
                started.and_then(|(name, input, server)| source_of_call(name, input, server))
            }
            Entry::HelperEnded { .. } => Some("what a helper found outside".to_owned()),
            Entry::PromptStarted { attached, .. } | Entry::UserMessage { attached, .. } => attached
                .first()
                .map(|MessageFile { path, .. }| file_name(path)),
            _ => None,
        };
        return Some(source.unwrap_or_else(|| "text from outside".to_owned()));
    }
    None
}

fn source_of_call(name: &str, input: &Value, server: Option<&CalledServer>) -> Option<String> {
    if let Some(server) = server {
        return Some(format!("what the server {} sent", server.name));
    }
    match WebTool::named(name) {
        Some(WebTool::Search) => Some("the results of a web search".to_owned()),
        Some(WebTool::Fetch) => {
            let address = Url::parse(input["address"].as_str()?).ok()?;
            address.host_str().map(ToOwned::to_owned)
        }
        None if name == VIEW => input["path"].as_str().map(file_name),
        None => None,
    }
}

fn file_name(path: &str) -> String {
    let name = Path::new(path).file_name();
    name.map_or_else(
        || path.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A session that ran these calls and read text from outside in the last of them.
    fn after(calls: &[(&str, Value, Option<&str>)]) -> Option<String> {
        let mut lines = Vec::new();
        for (at, (name, input, server)) in calls.iter().enumerate() {
            let server = server.map(|name| json!({"name": name, "tool": "look"}));
            let mut started = json!({
                "type": "tool_call_started", "call_id": "c", "name": name, "input": input,
                "before_sha256": null, "after_sha256": null
            });
            if let Some(server) = server {
                started["server"] = server;
            }
            let ended = json!({
                "type": "tool_call_finished", "call_id": "c", "status": "completed",
                "output": "words", "exit_code": null, "duration_ms": 5, "bytes_left_out": 0,
                "outside_text": at + 1 == calls.len()
            });
            lines.extend([started, ended].map(read));
        }
        // What is read after it is not the first.
        lines.push(read(json!({
            "type": "helper_ended", "helper": 1, "outcome": "ended", "reason": "completed",
            "outside_text": true,
            "used": {"turns": 1, "usage": {"input_tokens": 1, "cache_read_tokens": 0,
                "cache_write_tokens": 0, "output_tokens": 1}, "cost_usd": null}
        })));
        outside_source(&lines)
    }

    fn read(mut line: Value) -> Line {
        line["seq"] = json!(1);
        line["ts"] = json!("2027-01-10T09:00:00Z");
        serde_json::from_value(line).expect("the line has the shape of a record's")
    }

    #[test]
    fn the_first_text_from_outside_is_named_by_where_it_came_from() {
        let fetch = json!({"address": "https://docs.example.com/retries?a=b"});
        let look = json!({"path": "scans/bill.pdf"});
        let quiet = ("shell", json!({"command": "ls"}), None);
        for (call, source) in [
            (("web_fetch", fetch, None), "docs.example.com"),
            (
                ("web_search", json!({}), None),
                "the results of a web search",
            ),
            (("view", look, None), "bill.pdf"),
            (
                ("mcp__notes__look", json!({}), Some("notes")),
                "what the server notes sent",
            ),
            (("web_fetch", json!({}), None), "text from outside"),
            (("edit", json!({"path": "a.md"}), None), "text from outside"),
        ] {
            let found = after(&[quiet.clone(), call]);
            assert_eq!(found.as_deref(), Some(source));
        }
    }

    #[test]
    fn a_file_that_came_with_a_prompt_is_named_without_its_folder() {
        let bill = json!({"path": "scans/bill.pdf", "bytes": 1, "sha256": "0".repeat(64), "kind": "pdf", "pages": 1});
        let prompt =
            json!({"type": "prompt_started", "prompt": 1, "text": "Look.", "attached": [bill]});
        let source = outside_source(&[read(prompt)]);
        assert_eq!(source.as_deref(), Some("bill.pdf"));
    }

    #[test]
    fn a_session_that_read_none_has_no_source_and_a_helper_counts() {
        assert_eq!(outside_source(&[]), None);
        assert_eq!(after(&[]).as_deref(), Some("what a helper found outside"));
    }
}
