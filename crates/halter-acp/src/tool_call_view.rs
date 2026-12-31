//! How a tool call looks in the editor: its title, its kind, the change it makes and its output.

use std::path::Path;

use agent_client_protocol::v1::schema::{
    Diff, ToolCall, ToolCallContent, ToolCallLocation, ToolCallStatus, ToolCallUpdate,
    ToolCallUpdateFields, ToolKind,
};
use halter_core::event::ToolStatus;
use halter_core::job_input::{self, JOB};
use halter_core::run_outside::RUN_OUTSIDE;
use halter_core::tool::edit::EditInput;
use halter_core::view_tool::{self, VIEW};
use halter_core::web_tools::WebTool;
use serde_json::Value;

use crate::markdown::as_written;

/// The call `id` as the model asked for it, before anything runs. An edit shows the change it
/// would make to its file in `workspace`.
pub(crate) fn asked(id: &str, name: &str, input: &Value, workspace: &Path) -> ToolCall {
    let call = |title: String, kind| {
        ToolCall::new(id.to_owned(), title)
            .name(name.to_owned())
            .kind(kind)
            .status(ToolCallStatus::Pending)
            .raw_input(input.clone())
    };
    if name == "shell"
        && let Some(command) = input["command"].as_str()
    {
        return call(command.to_owned(), ToolKind::Execute);
    }
    if name == RUN_OUTSIDE
        && let Some(command) = input["command"].as_str()
    {
        let title = format!("{command} (outside the sandbox)");
        return call(title, ToolKind::Execute);
    }
    if name == "edit"
        && let Ok(edit) = serde_json::from_value::<EditInput>(input.clone())
    {
        let path = workspace.join(&edit.path);
        let old_text = (!edit.old_text.is_empty()).then_some(edit.old_text);
        let diff = Diff::new(path.clone(), edit.new_text).old_text(old_text);
        return call(format!("Edit {}", edit.path), ToolKind::Edit)
            .content(vec![ToolCallContent::Diff(diff)])
            .locations(vec![ToolCallLocation::new(path)]);
    }
    if name == VIEW {
        let shown = call(
            format!("View {}", view_tool::asked_for(input)),
            ToolKind::Read,
        );
        // The model's commands know these two forms, and no editor does.
        return match input["path"].as_str() {
            Some(path) if !path.starts_with(['~', '$']) => {
                shown.locations(vec![ToolCallLocation::new(workspace.join(path))])
            }
            _ => shown,
        };
    }
    if name == JOB
        && let Some(title) = job_input::asked_for(input)
    {
        return call(title, ToolKind::Execute);
    }
    if WebTool::named(name) == Some(WebTool::Search)
        && let Some(query) = input["query"].as_str()
    {
        return call(format!("Search the web for {query}"), ToolKind::Search);
    }
    if WebTool::named(name) == Some(WebTool::Fetch)
        && let Some(address) = input["address"].as_str()
    {
        return call(format!("Read {address}"), ToolKind::Fetch);
    }
    call(name.to_owned(), ToolKind::Other)
}

/// The call `id` has started.
pub(crate) fn started(id: &str) -> ToolCallUpdate {
    let fields = ToolCallUpdateFields::new().status(ToolCallStatus::InProgress);
    ToolCallUpdate::new(id.to_owned(), fields)
}

/// The running call `id` with the newest part of its output.
pub(crate) fn output_so_far(id: &str, output: &str) -> ToolCallUpdate {
    let fields = ToolCallUpdateFields::new().content(vec![as_written(output).into()]);
    ToolCallUpdate::new(id.to_owned(), fields)
}

/// The call `id` of the tool `name` has ended with `output`. An edit that landed keeps showing its
/// change.
pub(crate) fn finished(id: &str, status: ToolStatus, output: &str, name: &str) -> ToolCallUpdate {
    let shown = match status {
        ToolStatus::Completed => ToolCallStatus::Completed,
        ToolStatus::Failed
        | ToolStatus::TimedOut
        | ToolStatus::Cancelled
        | ToolStatus::NotRun
        | ToolStatus::Rejected
        | ToolStatus::Unknown
        | ToolStatus::RefusedByBoundary => ToolCallStatus::Failed,
    };
    let fields = ToolCallUpdateFields::new().status(shown);
    let fields = if name == "edit" && status == ToolStatus::Completed {
        fields
    } else if name == VIEW {
        let words = view_tool::shown_to_a_person(output);
        fields.content(vec![as_written(&words).into()])
    } else {
        fields.content(vec![as_written(output).into()])
    };
    ToolCallUpdate::new(id.to_owned(), fields)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// What the editor is sent for `value`.
    macro_rules! json_of {
        ($value:expr) => {
            serde_json::to_value($value).unwrap()
        };
    }

    #[test]
    fn a_command_is_titled_with_itself_and_an_edit_shows_its_change() {
        let work = Path::new("/work/shop");
        let command = asked("call_1", "shell", &json!({"command": "cargo test"}), work);
        assert_eq!(
            json_of!(command),
            json!({
                "toolCallId": "call_1", "title": "cargo test", "name": "shell",
                "kind": "execute", "rawInput": {"command": "cargo test"},
            })
        );
        let input = json!({"path": "src/tax.py", "old_text": "a", "new_text": "b"});
        let edit = json_of!(asked("call_2", "edit", &input, work));
        assert_eq!(edit["title"], "Edit src/tax.py");
        assert_eq!(edit["kind"], "edit");
        assert_eq!(
            edit["content"],
            json!([{"type": "diff", "path": "/work/shop/src/tax.py", "oldText": "a", "newText": "b"}])
        );
        assert_eq!(
            edit["locations"],
            json!([{"path": "/work/shop/src/tax.py"}])
        );
        let new = json!({"path": "/work/shop/new.py", "old_text": "", "new_text": "b"});
        let new = json_of!(asked("call_3", "edit", &new, work));
        assert_eq!(
            new["content"],
            json!([{"type": "diff", "path": "/work/shop/new.py", "newText": "b"}])
        );
    }

    #[test]
    fn a_call_to_the_web_or_outside_the_sandbox_is_titled_with_what_it_asks_for() {
        for (name, input, title, kind) in [
            (
                "web_search",
                json!({"query": "rust release"}),
                "Search the web for rust release",
                "search",
            ),
            (
                "web_fetch",
                json!({"address": "https://docs.example/"}),
                "Read https://docs.example/",
                "fetch",
            ),
            (
                "run_outside",
                json!({"command": "./deploy.sh"}),
                "./deploy.sh (outside the sandbox)",
                "execute",
            ),
        ] {
            let call = json_of!(asked("call_1", name, &input, Path::new("/work")));
            assert_eq!(
                (&call["title"], &call["kind"]),
                (&json!(title), &json!(kind))
            );
        }
    }

    #[test]
    fn a_call_about_a_background_job_is_titled_with_what_it_asks_for() {
        for (input, title) in [
            (
                json!({"action": "start", "command": "npm run dev"}),
                "Start job: npm run dev",
            ),
            (json!({"action": "wait", "job": 2}), "Wait for job 2"),
            (json!({"action": "stop", "job": 2}), "Stop job 2"),
        ] {
            let call = json_of!(asked("call_1", "job", &input, Path::new("/work")));
            assert_eq!(
                (&call["title"], &call["kind"]),
                (&json!(title), &json!("execute"))
            );
        }
    }

    #[test]
    fn a_look_at_a_file_is_titled_with_what_it_shows_and_leads_to_the_file() {
        let work = Path::new("/work/shop");
        let input = json!({"path": "docs/scan.pdf", "page": 3});
        let look = json_of!(asked("call_1", "view", &input, work));
        assert_eq!(look["title"], "View docs/scan.pdf, page 3");
        assert_eq!(look["kind"], "read");
        assert_eq!(
            look["locations"],
            json!([{"path": "/work/shop/docs/scan.pdf"}])
        );
        for path in ["~/scan.pdf", "$HALTER_OUTPUTS/4-1.png"] {
            let look = json_of!(asked("call_1", "view", &json!({"path": path}), work));
            assert_eq!(look["title"], format!("View {path}"));
            assert_eq!(look["locations"], Value::Null);
        }
    }

    #[test]
    fn a_call_halter_can_not_read_is_titled_with_its_tool() {
        for (name, input) in [
            ("edit", json!({"path": 3})),
            ("shell", json!("x")),
            ("web_search", json!({})),
            ("web_fetch", json!({"address": 3})),
            ("job", json!({"action": "stop"})),
            ("tracker__look", json!({})),
        ] {
            let call = json_of!(asked("call_1", name, &input, Path::new("/work")));
            assert_eq!(
                (&call["title"], &call["kind"]),
                (&json!(name), &Value::Null)
            );
        }
    }

    #[test]
    fn output_can_not_end_its_own_code_block() {
        let shown = json_of!(output_so_far("call_1", "a\n````\nb\n"));
        assert_eq!(
            shown["content"][0]["content"]["text"],
            "`````\na\n````\nb\n`````"
        );
        let plain = json_of!(output_so_far("call_1", "ok"));
        assert_eq!(plain["content"][0]["content"]["text"], "```\nok\n```");
    }

    #[test]
    fn only_an_edit_that_landed_keeps_its_change_in_view() {
        let landed = json_of!(finished("call_1", ToolStatus::Completed, "edited", "edit"));
        assert_eq!(
            landed,
            json!({"toolCallId": "call_1", "status": "completed"})
        );
        for (status, name, shown) in [
            (ToolStatus::Failed, "edit", "failed"),
            (ToolStatus::Completed, "shell", "completed"),
            (ToolStatus::RefusedByBoundary, "shell", "failed"),
        ] {
            let ended = json_of!(finished("call_1", status, "why", name));
            assert_eq!(ended["status"], shown);
            assert_eq!(ended["content"][0]["content"]["text"], "```\nwhy\n```");
        }
    }
}
