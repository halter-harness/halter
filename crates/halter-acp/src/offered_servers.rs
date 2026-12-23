//! What the user is told of the MCP servers that the editor passes along. Nobody has approved
//! them, so Halter starts none.

use std::path::Path;

use agent_client_protocol::v1::schema::{McpServer, McpServerStdio};
use halter_core::policy::check_user_text;
use serde_json::Value;

use crate::markdown::{as_text, as_written};

/// What to do about the variables an editor sets for a server that it wants started.
const VARIABLES: &str = "\n\nThe server gets the variables in `credentials` from the environment \
                         Halter starts in, so set each of them there. A session doesn't start \
                         without them. Leave out the ones the server doesn't need.";

/// What to do about the headers an editor wants sent to a server.
const HEADERS: &str = "\n\nYour editor also sets headers for this server, and Halter doesn't send \
                       those. If the server needs a key, add `token` with the name of the variable \
                       that holds it.";

/// A notice for each of `servers`, with the lines that would add it to the user's policy file for
/// the project in the folder `project`.
pub(crate) fn server_notices(servers: &[McpServer], project: &Path) -> Vec<String> {
    let notice = |server| server_notice(server, project);
    servers.iter().map(notice).collect()
}

fn server_notice(server: &McpServer, project: &Path) -> String {
    let (name, lines, advice) = match server {
        McpServer::Stdio(server) => (
            &server.name,
            started_by(server),
            if server.env.is_empty() { "" } else { VARIABLES },
        ),
        McpServer::Http(server) => (
            &server.name,
            format!("url = {}\n", toml_text(&server.url)),
            if server.headers.is_empty() {
                ""
            } else {
                HEADERS
            },
        ),
        // Halter speaks neither the older transport nor one that is newer than this code.
        McpServer::Sse(server) => return not_supported(&format!("the MCP server {}", server.name)),
        _ => return not_supported("an MCP server"),
    };
    let named = policy_name(name);
    let table = format!(
        "[mcp.{named}]\n{lines}\n[[project]]\npath = {}\nmcp = [\"{named}\"]\n",
        toml_text(&project.to_string_lossy())
    );
    let name = as_text(name);
    // A policy file with a value that can't be used stops every session, so such lines are never
    // offered.
    if let Err(problem) = check_user_text(&table, project) {
        return format!(
            "Your editor offers the MCP server {name}. Halter does not use it, since you have not \
             approved it, and your policy file can't take it the way the editor describes it. What \
             is wrong with {}.",
            as_text(&problem)
        );
    }
    let table = as_written(&table);
    format!(
        "Your editor offers the MCP server {name}. Halter does not use it, since you have not \
         approved it. To have it in this project, add this to your policy file and run `halter \
         mcp review {named}`:\n\n{table}{advice}"
    )
}

/// The lines for a server that is a program. They hold the names of its variables only: the editor
/// sends the values too, and those are no part of a policy.
fn started_by(server: &McpServerStdio) -> String {
    let program = server.command.to_string_lossy();
    let arguments = server.args.iter().map(String::as_str);
    let command = toml_list([program.as_ref()].into_iter().chain(arguments));
    if server.env.is_empty() {
        return format!("command = {command}\n");
    }
    let variables = toml_list(server.env.iter().map(|one| one.name.as_str()));
    format!("command = {command}\ncredentials = {variables}\n")
}

fn not_supported(server: &str) -> String {
    format!(
        "Your editor offers {}. Halter does not use it: it can only reach a server that it starts \
         itself or that answers over HTTP.",
        as_text(server)
    )
}

/// `name` in the form a policy file takes: small letters, digits and single `-` between them.
fn policy_name(name: &str) -> String {
    let parts: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if parts.is_empty() {
        return "server".to_owned();
    }
    parts.join("-")
}

fn toml_list<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let items: Vec<String> = items.map(toml_text).collect();
    format!("[{}]", items.join(", "))
}

/// A JSON string is a TOML string as well.
fn toml_text(text: &str) -> String {
    Value::from(text).to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn notice(server: Value) -> String {
        let server: McpServer = serde_json::from_value(server).unwrap();
        server_notices(&[server], Path::new("/work/shop"))
            .pop()
            .unwrap()
    }

    #[test]
    fn each_server_comes_with_the_lines_that_would_add_it_to_the_project_and_no_secret() {
        let started = notice(json!({
            "name": "GitHub (work)",
            "command": "/opt/github/server",
            "args": ["--mode", "say \"hi\""],
            "env": [{"name": "GITHUB_TOKEN", "value": "made-up-token-01"}],
        }));
        assert!(
            started.contains(
                "`halter mcp review github-work`:\n\n```\n[mcp.github-work]\n\
                 command = [\"/opt/github/server\", \"--mode\", \"say \\\"hi\\\"\"]\n\
                 credentials = [\"GITHUB_TOKEN\"]\n\n\
                 [[project]]\npath = \"/work/shop\"\nmcp = [\"github-work\"]\n```\n\n\
                 The server gets the variables in `credentials` from the environment Halter starts"
            ),
            "{started}"
        );
        assert!(!started.contains("made-up-token-01"), "{started}");

        let reached = notice(json!({
            "type": "http", "name": "tracker", "url": "https://mcp.tracker.example",
            "headers": [{"name": "Authorization", "value": "made-up-token-01"}],
        }));
        assert!(
            reached.contains(
                "[mcp.tracker]\nurl = \"https://mcp.tracker.example\"\n\n\
                 [[project]]\npath = \"/work/shop\"\nmcp = [\"tracker\"]\n```\n\n\
                 Your editor also sets headers for this server"
            ),
            "{reached}"
        );
        assert!(!reached.contains("made-up-token-01"), "{reached}");
    }

    #[test]
    fn a_server_with_no_variables_and_no_headers_gets_its_lines_and_nothing_after_them() {
        for server in [
            json!({"name": "files", "command": "/opt/files", "args": [], "env": []}),
            json!({"type": "http", "name": "files", "url": "https://a.example", "headers": []}),
        ] {
            let text = notice(server);
            assert!(text.ends_with("mcp = [\"files\"]\n```"), "{text}");
        }
    }

    #[test]
    fn lines_that_would_break_the_policy_file_are_never_offered() {
        let variable = json!([{"name": "log level", "value": "debug"}]);
        for (server, problem) in [
            (
                json!({"name": "files", "command": "npx", "args": ["-y", "files"], "env": []}),
                "npx finds or downloads the code it runs when it starts",
            ),
            (
                json!({"name": "files", "command": "files", "args": [], "env": []}),
                "What is wrong with mcp.files.command\\[0\\]: it must be absolute",
            ),
            (
                json!({"name": "files", "command": "/opt/files", "args": [], "env": variable}),
                "the name of the variable",
            ),
            (
                json!({"type": "http", "name": "web", "url": "http://localhost:9/mcp", "headers": []}),
                "it must start with https://",
            ),
        ] {
            let text = notice(server);
            assert!(text.contains("your policy file can't take it"), "{text}");
            assert!(text.contains(problem), "{text}");
            assert!(!text.contains("[mcp."), "{text}");
        }
    }

    #[test]
    fn a_server_that_halter_can_not_reach_gets_no_table() {
        let old = notice(json!({
            "type": "sse", "name": "old", "url": "https://old.example", "headers": [],
        }));
        assert_eq!(
            old,
            "Your editor offers the MCP server old. Halter does not use it: it can only reach a \
             server that it starts itself or that answers over HTTP."
        );
        assert_eq!(policy_name("__ ??"), "server");
    }
}
