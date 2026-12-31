//! Writes the session's events to standard output, as JSON lines or as the plain log.

use std::io;

use clap::ValueEnum;
use halter_core::event::Line;
use halter_core::meter::meter_rows;
use halter_core::session::Event;
use halter_core::web_tools::{WHAT_IS_SENT, is_first_web_call};
use serde::Serialize;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::meter_line::meter_line;
use crate::text_log;

/// How events are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum OutputForm {
    /// A plain log for a person reading along.
    Text,
    /// One JSON object per event. A recorded line is the same bytes as in the record.
    Json,
}

/// A text delta as a JSON line. It has no `seq`, which tells a client it is not in the record.
#[derive(Serialize)]
struct MessageDelta<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    turn: u32,
    attempt: u32,
    text: &'a str,
}

/// Writes events one at a time, each flushed before the next is read.
pub(crate) struct Printer<W> {
    form: OutputForm,
    out: W,
    // The session's lines so far, which the meter line and the first web call are told by.
    lines: Vec<Line>,
}

impl<W: AsyncWrite + Unpin> Printer<W> {
    /// A printer for a session whose record already holds `earlier`, which is empty for a new
    /// session and every line before this process for a resumed one.
    pub(crate) fn new(form: OutputForm, out: W, earlier: Vec<Line>) -> Self {
        Self {
            form,
            out,
            lines: earlier,
        }
    }

    /// Writes one event and flushes it. An error means the reader has gone or the output
    /// cannot take more, such as a closed pipe.
    pub(crate) async fn print(&mut self, event: &Event) -> io::Result<()> {
        let bytes = match (self.form, event) {
            (OutputForm::Json, Event::Recorded(line)) => {
                self.lines.push(line.clone());
                if is_first_web_call(&self.lines, line) {
                    // Standard output holds nothing but JSON.
                    say_what_is_sent();
                }
                json_line(line)?
            }
            (
                OutputForm::Json,
                Event::MessageDelta {
                    turn,
                    attempt,
                    text,
                },
            ) => {
                let delta = MessageDelta {
                    kind: "message_delta",
                    turn: *turn,
                    attempt: *attempt,
                    text,
                };
                let mut bytes = serde_json::to_vec(&delta)?;
                bytes.push(b'\n');
                bytes
            }
            (OutputForm::Text, Event::Recorded(line)) => {
                self.lines.push(line.clone());
                let text = text_log::asked_call(&self.lines, line).unwrap_or_default()
                    + &text_log::ended_early(&self.lines, line).unwrap_or_default()
                    + &text_log::render(&self.lines, line).unwrap_or_default()
                    + &self.meter_line(line);
                let text = if is_first_web_call(&self.lines, line) {
                    format!("{WHAT_IS_SENT}\n{text}")
                } else {
                    text
                };
                if text.is_empty() {
                    return Ok(());
                }
                text.into_bytes()
            }
            // The plain log shows a reply's text once it is whole, since a failed attempt's
            // text belongs to no reply. Live output is for watching: a command's output is in
            // its result line, which both forms print. What snapshots do and how far a
            // model is are for watching too.
            // A run takes no rewind.
            (OutputForm::Text, Event::MessageDelta { .. })
            | (
                OutputForm::Json | OutputForm::Text,
                Event::ToolOutput { .. }
                | Event::ModelProgress(_)
                | Event::CheckpointProgress(_)
                | Event::CheckpointStore(_)
                | Event::WorkspaceCopy(_)
                | Event::RewindPreview { .. }
                | Event::RewindDifferences { .. }
                | Event::Changes(_)
                | Event::NotesDone
                | Event::HelperProgress { .. }
                | Event::InspectionDone(_)
                | Event::RewindRefused { .. },
            ) => return Ok(()),
        };
        self.out.write_all(&bytes).await?;
        self.out.flush().await
    }
}

impl<W> Printer<W> {
    /// The meter's line for `line` when it ends a model call, or nothing.
    fn meter_line(&self, line: &Line) -> String {
        match meter_rows(&self.lines).last() {
            Some(row) if row.seq == line.seq => meter_line(row),
            _ => String::new(),
        }
    }
}

#[expect(
    clippy::print_stderr,
    reason = "standard output holds the session's events, so a sentence for the user goes here"
)]
fn say_what_is_sent() {
    eprintln!("halter: {WHAT_IS_SENT}");
}

/// A recorded line as the record holds it, newline included.
fn json_line(line: &Line) -> io::Result<Vec<u8>> {
    // The record writes each line with this same call, so the bytes match.
    let mut bytes = serde_json::to_vec(line)?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::ui::sample::{line, reply_with_calls, search_started};

    #[tokio::test]
    async fn the_plain_log_shows_the_call_that_a_question_is_about() {
        let call = |shop: &str| {
            let input = json!({"repo": shop, "title": "A\u{1b}\u{202e}\u{e0041}"});
            ("call_0", "github__create_issue", input)
        };
        let question = json!({
            "call_id": "call_0",
            "input_sha256": "00",
            "question": {
                "kind": "tool_call",
                "name": "github__create_issue",
                "server": {"name": "github", "tool": "create_issue"},
                "findings": [{"finding": "tool_asks"}]
            }
        });
        let finished = json!({
            "call_id": "call_0", "status": "completed", "output": "Made.", "exit_code": null,
            "duration_ms": 5, "bytes_left_out": 0
        });
        let mut log = Printer::new(OutputForm::Text, Vec::new(), Vec::new());
        // The provider gave both calls one id.
        let calls = [call("acme/shop"), call("acme/other")];
        let asked = |seq| line(seq, "00:02.000", "approval_requested", question.clone());
        for event in [
            reply_with_calls(3, "00:01.000", "", &calls),
            asked(4),
            line(5, "00:03.000", "tool_call_finished", finished),
            asked(6),
        ] {
            log.print(&event).await.unwrap();
        }

        let printed = String::from_utf8(log.out).unwrap();
        for shop in ["acme/shop", "acme/other"] {
            let asks = format!(
                "github__create_issue {{\"repo\":\"{shop}\",\"title\":\"A\\u001b\\u{{202e}}\\u{{e0041}}\"}}\n  \
                 github create_issue needs a decision: the policy marks it ask\n"
            );
            assert_eq!(printed.matches(&asks).count(), 1, "{printed}");
        }
    }

    #[tokio::test]
    async fn the_plain_log_says_where_searches_go_the_first_time_only() {
        let mut printer = Printer::new(OutputForm::Text, Vec::new(), Vec::new());
        for seq in [3, 5] {
            let event = search_started(seq, "00:01.000", "call-1", "rust release");
            printer.print(&event).await.unwrap();
        }

        let search = "web_search {\"query\":\"rust release\"}\n";
        assert_eq!(
            String::from_utf8(printer.out).unwrap(),
            format!("{WHAT_IS_SENT}\n{search}{search}")
        );
    }
}
