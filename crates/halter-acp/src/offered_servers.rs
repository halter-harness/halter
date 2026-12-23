//! What the user is told of the MCP servers that the editor passes along. Nobody has approved
//! them, so Halter starts none.

use agent_client_protocol::v1::schema::McpServer;
use serde_json::Value;

use crate::markdown::{as_text, as_written};

/// A notice for each of `servers`, with the table that would add it to the user's policy file.
pub(crate) fn server_notices(servers: &[McpServer]) -> Vec<String> {
    servers.iter().map(server_notice).collect()
}

fn server_notice(server: &McpServer) -> String {
    let (name, reached_by, variables) = match server {
        McpServer::Stdio(server) => {
            let program = server.command.to_string_lossy();
            let words = [program.as_ref()].into_iter();
            let words = words.chain(server.args.iter().map(String::as_str));
            let variables: Vec<&str> = server.env.iter().map(|one| one.name.as_str()).collect();
            (
                &server.name,
                format!("command = {}", toml_list(words)),
                variables,
            )
        }
        McpServer::Http(server) => (
            &server.name,
            format!("url = {}", toml_text(&server.url)),
            Vec::new(),
        ),
        // Halter speaks neither the older transport nor one that is newer than this code.
        McpServer::Sse(server) => return not_supported(&format!("the MCP server {}", server.name)),
        _ => return not_supported("an MCP server"),
    };
    let named = policy_name(name);
    // The names of variables only. The editor sends the values too, and they are no part of a policy.
    let credentials = if variables.is_empty() {
        String::new()
    } else {
        format!("credentials = {}\n", toml_list(variables.into_iter()))
    };
    let table = format!("[mcp.{named}]\n{reached_by}\n{credentials}");
    format!(
        "Your editor offers the MCP server {}. Halter does not use it, since you have not approved \
         it. To have it in every Halter session, add this to your policy file and run `halter mcp \
         review {named}`:\n\n{}",
        as_text(name),
        as_written(&table)
    )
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
        server_notices(&[server]).pop().unwrap()
    }

    #[test]
    fn each_server_comes_with_the_table_that_would_add_it_and_no_secret() {
        let started = notice(json!({
            "name": "GitHub (work)",
            "command": "/opt/github/server",
            "args": ["--mode", "say \"hi\""],
            "env": [{"name": "GITHUB_TOKEN", "value": "made-up-token-01"}],
        }));
        assert!(
            started.ends_with(
                "`halter mcp review github-work`:\n\n```\n[mcp.github-work]\n\
                 command = [\"/opt/github/server\", \"--mode\", \"say \\\"hi\\\"\"]\n\
                 credentials = [\"GITHUB_TOKEN\"]\n```"
            ),
            "{started}"
        );
        assert!(!started.contains("made-up-token-01"), "{started}");

        let reached = notice(json!({
            "type": "http", "name": "tracker", "url": "https://mcp.tracker.example",
            "headers": [{"name": "Authorization", "value": "made-up-token-01"}],
        }));
        assert!(
            reached.contains("[mcp.tracker]\nurl = \"https://mcp.tracker.example\"\n```"),
            "{reached}"
        );
        assert!(!reached.contains("made-up-token-01"), "{reached}");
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
