//! The question about a call to an MCP server's tool: what the model wants to run, with every
//! argument in full, and why it asks.

use halter_core::approval::Finding;
use halter_core::call_gate::findings_text;
use halter_core::event::CalledServer;
use halter_core::unseen_characters::with_unseen_written_out;
use serde_json::Value;

use crate::ui::gate_question::{Asking, GateQuestion};
use crate::ui::item_lines::display_width;

/// The most columns an argument's name gets beside its value. A longer one has a row of its own.
const NAME_COLUMNS: usize = 16;

/// The columns between a name and its value.
const GAP: usize = 3;

/// What a yes lets a server do that Halter runs.
const REACH: &str = "The server does this with the credentials, hosts and files that your policy \
    gives it. A rewind can't take back what it changes outside this project.";

/// The question about the call `call_id` to the tool `name`, which belongs to `server` and is
/// asked about for `findings`. `input` is what the model gives it, as JSON.
pub(crate) fn tool_question(
    call_id: &str,
    name: &str,
    server: Option<&CalledServer>,
    findings: &[Finding],
    input: &str,
) -> GateQuestion {
    let (asks, short) = match server {
        Some(CalledServer { name, tool, .. }) => (
            format!("{name} wants to run {tool}:"),
            format!("{name} {tool}"),
        ),
        None => (format!("Halter wants to run {name}:"), name.to_owned()),
    };
    let (arguments, hanging) = argument_rows(input);
    GateQuestion {
        call_id: call_id.to_owned(),
        asking: Asking::ToolCall,
        first_line: with_unseen_written_out(&asks),
        short: with_unseen_written_out(&short),
        command: arguments,
        hanging,
        finding: findings.iter().map(why).collect::<Vec<_>>().join(" "),
        reach: reach(server),
        script_files: how_to_stop_asking(server, findings).into_iter().collect(),
        files: Vec::new(),
        opens: None,
        command_top: 0,
        shown_at: None,
        seen_all: false,
        scrolls: false,
    }
}

/// What a yes lets the server do.
fn reach(server: Option<&CalledServer>) -> String {
    match server.and_then(|server| server.host.as_ref()) {
        Some(host) => with_unseen_written_out(&format!(
            "These arguments go to {host}. Halter can't see or limit what the server does with \
             them, and a rewind can't take it back."
        )),
        None => REACH.to_owned(),
    }
}

/// Why a call waits for an answer, as the screen tells the person.
fn why(finding: &Finding) -> String {
    match finding {
        Finding::ToolAsks => {
            "Your policy marks this tool `ask`, so each call waits for your answer.".to_owned()
        }
        Finding::ToolAsksAfterOutsideText => {
            "This session has read text from a website or an MCP server, which may hold \
             instructions that aren't yours. A tool your policy marks `free` asks from then on."
                .to_owned()
        }
        Finding::RepeatsUnanswered { started_at } => format!(
            "The same call was sent at {} and got no answer, so it may already have been done.",
            started_at.strftime("%Y-%m-%d %H:%M UTC")
        ),
        // The others are found in commands or in calls to the web tools.
        Finding::Grant { .. }
        | Finding::AskRule { .. }
        | Finding::Listed { .. }
        | Finding::Unreadable { .. }
        | Finding::RepeatsCutOff { .. }
        | Finding::SharesCutOffGrant { .. }
        | Finding::GrantAfterOutsideText { .. }
        | Finding::SearchNotChosen
        | Finding::AddressNotGiven
        | Finding::CopiesOut { .. }
        | Finding::Pushes(_)
        | Finding::Installs { .. }
        | Finding::RunsOutside => {
            let found = findings_text(std::slice::from_ref(finding));
            with_unseen_written_out(&format!("It {found}."))
        }
    }
}

/// How to have a tool that always asks run without a question. None for a question that the
/// user's word on the tool does not bring.
fn how_to_stop_asking(server: Option<&CalledServer>, findings: &[Finding]) -> Option<String> {
    let CalledServer { name, tool, .. } = server?;
    findings.contains(&Finding::ToolAsks).then(|| {
        let line = format!("{tool} = \"free\"");
        let table = format!("[mcp.{name}]");
        with_unseen_written_out(&format!(
            "To be asked only once the session has read text from outside, put {line} in the tools \
             of {table} in your policy file."
        ))
    })
}

/// The arguments one under another, each value beside its name, and the column the values start
/// in. A value's further rows start in that column too, so none of them passes for an argument.
fn argument_rows(input: &str) -> (String, usize) {
    let Ok(Value::Object(arguments)) = serde_json::from_str(input) else {
        return (written_out(input), 0);
    };
    if arguments.is_empty() {
        return ("no arguments".to_owned(), 0);
    }
    let arguments: Vec<(String, String)> = arguments
        .iter()
        .map(|(name, value)| (shown_name(name), shown_value(value)))
        .collect();
    let widest = arguments
        .iter()
        .map(|(name, _)| display_width(name))
        .filter(|width| *width <= NAME_COLUMNS)
        .max();
    let column = widest.unwrap_or_default() + GAP;
    let mut rows = Vec::new();
    for (name, value) in arguments {
        let mut start = format!(
            "{name}{}",
            " ".repeat(column.saturating_sub(display_width(&name)))
        );
        if display_width(&name) > NAME_COLUMNS {
            rows.push(name);
            start = " ".repeat(column);
        }
        for line in value.split('\n') {
            rows.push(format!("{start}{line}"));
            start = " ".repeat(column);
        }
    }
    (rows.join("\n"), column)
}

/// An argument's name. One that could pass for a name with its value is quoted.
fn shown_name(name: &str) -> String {
    let is_plain =
        |character: char| character.is_ascii_alphanumeric() || "_-.$".contains(character);
    if !name.is_empty() && name.chars().all(is_plain) {
        name.to_owned()
    } else {
        written_out(&Value::from(name).to_string())
    }
}

/// A value in full: a text as it is, anything else as JSON.
fn shown_value(value: &Value) -> String {
    match value {
        Value::String(text) if !text.is_empty() => written_out(text),
        value => written_out(&value.to_string()),
    }
}

/// Text with what a terminal does not show written out, and with spaces for each tab.
fn written_out(text: &str) -> String {
    with_unseen_written_out(&text.replace('\t', "    "))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ui::key_hints::KeyHint;

    fn github() -> CalledServer {
        CalledServer {
            name: "github".to_owned(),
            tool: "create_issue".to_owned(),
            host: None,
        }
    }

    fn asked(input: &Value, findings: &[Finding]) -> GateQuestion {
        tool_question(
            "call_1",
            "github__create_issue",
            Some(&github()),
            findings,
            &input.to_string(),
        )
    }

    #[test]
    fn a_question_names_the_server_the_tool_every_argument_and_why() {
        let input = json!({
            "repo": "acme/shop",
            "title": "Uploader retries forever",
            "body": "It retries.\n\nrepo   acme/other",
            "labels": ["bug", 1],
            "draft": false,
            "note": "",
        });
        let question = asked(&input, &[Finding::ToolAsks]);

        assert_eq!(question.first_line, "github wants to run create_issue:");
        assert_eq!(question.short, "github create_issue");
        assert_eq!(
            question.command,
            "repo     acme/shop\n\
             title    Uploader retries forever\n\
             body     It retries.\n\
             \u{20}        \n\
             \u{20}        repo   acme/other\n\
             labels   [\"bug\",1]\n\
             draft    false\n\
             note     \"\""
        );
        assert_eq!(question.hanging, 9);
        assert_eq!(
            question.finding,
            "Your policy marks this tool `ask`, so each call waits for your answer."
        );
        assert_eq!(
            question.script_files,
            [
                "To be asked only once the session has read text from outside, put create_issue = \
              \"free\" in the tools of [mcp.github] in your policy file."
            ]
        );
        assert_eq!(question.allow_key(), KeyHint::new("y", "run it this once"));
        assert_eq!(question.other_keys(), [KeyHint::new("n", "don't run it")]);
    }

    #[test]
    fn a_name_as_long_as_the_column_stands_beside_its_value_and_a_longer_one_above() {
        let question = asked(&json!({"exactly_sixteen_": "one", "a": "two"}), &[]);
        assert_eq!(
            question.command,
            format!("exactly_sixteen_   one\na{}two", " ".repeat(18))
        );

        let question = asked(&json!({"seventeen_letters": "one"}), &[]);
        assert_eq!(question.command, "seventeen_letters\n   one");
    }

    #[test]
    fn a_question_says_where_the_arguments_go() {
        let to = |host: Option<&str>| {
            let host = host.map(str::to_owned);
            let server = CalledServer { host, ..github() };
            let asks = [Finding::ToolAsks];
            tool_question("call_1", "github__look", Some(&server), &asks, "{}").reach
        };
        assert_eq!(to(None), REACH);
        assert_eq!(
            to(Some("mcp.tracker.example")),
            "These arguments go to mcp.tracker.example. Halter can't see or limit what the server \
             does with them, and a rewind can't take it back."
        );
    }

    #[test]
    fn a_question_that_the_word_ask_does_not_bring_says_nothing_about_the_word() {
        let started_at = "2027-01-10T09:00:30Z".parse().unwrap();
        let repeats = Finding::RepeatsUnanswered { started_at };
        let question = asked(&json!({}), &[Finding::ToolAsksAfterOutsideText, repeats]);
        assert_eq!(question.command, "no arguments");
        assert_eq!(question.script_files, Vec::<String>::new());
        assert!(
            question.finding.ends_with(
                "A tool your policy marks `free` asks from then on. The same call was sent at \
                 2027-01-10 09:00 UTC and got no answer, so it may already have been done."
            ),
            "{}",
            question.finding
        );
    }

    #[test]
    fn what_the_model_writes_can_hide_nothing_and_make_up_no_argument() {
        let input = json!({
            "repo   acme/shop": 1,
            "a_name_that_is_longer_than_its_column": "x\ty\u{1b}[2J",
            "to\u{202e}": "b",
        });
        let question = asked(&input, &[Finding::ToolAsks]);
        assert_eq!(
            question.command,
            "\"repo   acme/shop\"\n\
             \u{20}              1\n\
             a_name_that_is_longer_than_its_column\n\
             \u{20}              x    y\\u{1b}[2J\n\
             \"to\\u{202e}\"   b"
        );
    }
}
