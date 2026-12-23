//! Writes the session's events to standard output, as JSON lines or as the plain log.

use std::io;

use clap::ValueEnum;
use halter_core::event::Line;
use halter_core::meter::meter_rows;
use halter_core::session::Event;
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
    // The session's lines so far, which the plain log's meter line is worked out from.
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
            (OutputForm::Json, Event::Recorded(line)) => json_line(line)?,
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
                let text = text_log::render(line).unwrap_or_default() + &self.meter_line(line);
                if text.is_empty() {
                    return Ok(());
                }
                text.into_bytes()
            }
            // The plain log shows a reply's text once it is whole, since a failed attempt's
            // text belongs to no reply. Live output is for watching: a command's output is in
            // its result line, which both forms print. What snapshots do is for watching too.
            // A run takes no rewind.
            (OutputForm::Text, Event::MessageDelta { .. })
            | (
                OutputForm::Json | OutputForm::Text,
                Event::ToolOutput { .. }
                | Event::CheckpointProgress(_)
                | Event::CheckpointStore(_)
                | Event::RewindPreview { .. }
                | Event::RewindDifferences { .. }
                | Event::Changes(_)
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

/// A recorded line as the record holds it, newline included.
fn json_line(line: &Line) -> io::Result<Vec<u8>> {
    // The record writes each line with this same call, so the bytes match.
    let mut bytes = serde_json::to_vec(line)?;
    bytes.push(b'\n');
    Ok(bytes)
}
